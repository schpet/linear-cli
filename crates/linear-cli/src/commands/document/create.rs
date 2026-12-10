//! `document create`: fields from flags, stdin, an editor or prompts, then
//! one mutation.
use std::path::Path;

use crate::cli::document::DocumentCreate;
use crate::cli::values::IssueRef;
use crate::commands::team_key::configured_team_key;
use crate::commands::text_input;
use crate::commands::{confirm, draft, lookup_prompt, outcome};
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::document::*;
use crate::hook::Op;
use crate::platform::editor;
use crate::platform::prompt::{Choice, Prompter, Text};

use super::common::{read_file, read_source, set_target};
use super::target::{self, Kind, TargetOptions};

pub fn run(ctx: &Ctx, args: &DocumentCreate) -> Result<()> {
    create(ctx, args).context("Failed to create document")
}

fn create(ctx: &Ctx, args: &DocumentCreate) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::DocumentCreate], &[])?;
    let optional = ctx.optional_prompts(args.interactive)?;
    let mut fields = Fields {
        title: args.title.clone(),
        content: match (&args.content, &args.content_file) {
            (Some(content), _) => Some(content.clone()),
            (None, Some(source)) => read_source(source)?,
            (None, None) => None,
        },
        icon: args.icon.clone(),
        content_typed: false,
    };
    let flags = Attachment {
        project: args.project.clone(),
        issue: args.issue.clone(),
        initiative: args.initiative.clone(),
        team: args.team.clone(),
        cycle: args.cycle.clone(),
        release: args.release.clone(),
    };
    // An empty content file counts as content given: none is asked for.
    let given_content = args.content.is_some() || args.content_file.is_some();
    // Fields typed at prompts or in the editor are confirmed before sending.
    let mut typed = false;
    if ctx.interactive() {
        typed = fields.title.is_none() || optional || !flags.options().any();
        prompt(ctx, &ctx.prompter()?, &mut fields, optional, !given_content)?;
    }
    let title = fields
        .title
        .clone()
        .ok_or_else(|| ctx.missing_value("Title is required", "--title"))?;
    // The attachment is found before any content is written for it.
    let (kind, target_id) = if flags.options().any() {
        let target = target::prepare(ctx, flags.options())?.expect("a target flag is set");
        ctx.spin(true, target::resolve(&target, ctx.client()?))?
    } else if ctx.interactive() {
        let default_team = configured_team_key(ctx.options());
        ask_attachment(ctx, &ctx.prompter()?, default_team.as_deref())?
    } else {
        return Err(
            Error::invalid("A document attachment target is required").with_hint(
                "Pass one of --project, --issue, --initiative, --team, --cycle, or --release.",
            ),
        );
    };
    if !given_content && !optional {
        fields.content = if !ctx.stdin_tty() {
            text_input::read_stdin(std::io::stdin().lock())?
        } else if ctx.interactive() {
            ctx.eprint("Opening editor for document content...\n")?;
            typed = true;
            let content = optional_editor(ctx)?;
            fields.content_typed = content.is_some();
            if content.is_none() {
                ctx.eprint("No content entered. Creating document without content.\n")?;
            }
            content
        } else {
            None
        };
    }
    if typed
        && !args.hook.dry_run
        && !confirm::proceed(
            ctx,
            args.confirm.yes,
            &format!("Create document \"{title}\"?"),
        )?
    {
        return Ok(());
    }
    let client = ctx.client()?;
    // Content typed in the editor or at a prompt, saved if the hooks stop
    // the write, as it was before any rewrite.
    let typed_content = fields.content.clone().filter(|_| fields.content_typed);
    let mut input = DocumentUpdateInput {
        content: fields.content,
        icon: fields.icon,
        ..Default::default()
    };
    set_target(&mut input, kind, target_id);
    let variables = CreateDocumentVariables {
        input: DocumentCreateInput {
            title,
            content: input.content,
            icon: input.icon,
            project_id: input.project_id,
            issue_id: input.issue_id,
            initiative_id: input.initiative_id,
            team_id: input.team_id,
            cycle_id: input.cycle_id,
            release_id: input.release_id,
        },
    };
    let prepared =
        crate::hook::prepare::<CreateDocument>(ctx, &args.hook, variables).map_err(|error| {
            match &typed_content {
                Some(text) => draft::rescue(error, text, draft::Kind::Document),
                None => error,
            }
        });
    let Some(write) = prepared? else {
        return Ok(());
    };
    let created = ctx.spin(true, async {
        let data: CreateDocument = client
            .mutate(write)
            .await
            .map_err(|failure| failure.into_create_error("document"))?;
        if !data.document_create.success {
            return Err(Error::new("Linear did not create the document"));
        }
        Ok(data.document_create.document)
    })?;
    ctx.print(outcome::done(
        "Created",
        "document",
        &created.title,
        Some(&created.url),
    ))
}

/// Opens an empty editor; `None` when nothing was written.
fn optional_editor(ctx: &Ctx) -> Result<Option<String>> {
    Ok(text_input::edited_markdown(&ctx.edit_text("")?))
}

/// A new document's fields, from flags or prompts.
struct Fields {
    title: Option<String>,
    content: Option<String>,
    icon: Option<String>,
    /// Whether `content` was typed, in the editor or at a prompt, rather
    /// than given by a flag, a file or stdin.
    content_typed: bool,
}

/// What to attach the document to, as flags or answers name it.
#[derive(Default)]
struct Attachment {
    project: Option<String>,
    issue: Option<IssueRef>,
    initiative: Option<String>,
    team: Option<String>,
    cycle: Option<String>,
    release: Option<String>,
}

impl Attachment {
    fn options(&self) -> TargetOptions<'_> {
        TargetOptions {
            project: self.project.as_deref(),
            issue: self.issue.as_ref(),
            initiative: self.initiative.as_deref(),
            team: self.team.as_deref(),
            cycle: self.cycle.as_deref(),
            release: self.release.as_deref(),
        }
    }
}

/// Asks for the title when it is missing, and with `optional` for the icon
/// and, with `ask_content` too, the content. The content can come from the
/// configured editor.
fn prompt(
    ctx: &Ctx,
    prompter: &Prompter<'_>,
    fields: &mut Fields,
    optional: bool,
    ask_content: bool,
) -> Result<()> {
    if fields.title.is_none() {
        fields.title = Some(prompter.text(Text::new("Title:").required())?);
    }
    if optional {
        if ask_content {
            let editor = editor::configured_name(&ctx.config().child_env);
            let (content, typed) = prompt_content(ctx, prompter, editor.as_deref())?;
            fields.content = content;
            fields.content_typed = typed && fields.content.is_some();
        }
        if fields.icon.is_none() {
            fields.icon =
                text_input::edited_body(&prompter.text(Text::new("Icon (emoji, optional):"))?);
        }
    }
    Ok(())
}

/// Asks what to attach the document to until the answer names something
/// that exists.
fn ask_attachment(
    ctx: &Ctx,
    prompter: &Prompter<'_>,
    default_team: Option<&str>,
) -> Result<(Kind, String)> {
    let client = ctx.client()?;
    let found = lookup_prompt::ask_until_found(
        ctx,
        || attachment(prompter, default_team).map(Some),
        |answer| {
            // Reads an `@git` or `@jj` answer before the spinner starts.
            let target = target::prepare(ctx, answer.options());
            async move {
                let target = target?.expect("an answer names a target");
                target::resolve(&target, client).await
            }
        },
    )?;
    Ok(found.expect("an attachment is never left blank"))
}

/// One round of attachment questions: the kind, then what names it.
fn attachment(prompter: &Prompter<'_>, default_team: Option<&str>) -> Result<Attachment> {
    let targets = vec![
        Choice::new("Project", Kind::Project),
        Choice::new("Issue", Kind::Issue),
        Choice::new("Team", Kind::Team),
        Choice::new("Initiative", Kind::Initiative),
        Choice::new("Cycle", Kind::Cycle),
        Choice::new("Release", Kind::Release),
    ];
    let team = |message| {
        let text = Text::new(message).required();
        prompter.text(match default_team {
            Some(team) => text.with_default(team),
            None => text,
        })
    };
    let required = |message| prompter.text(Text::new(message).required());
    let mut answer = Attachment::default();
    match prompter.select("Attach to:", targets)? {
        Kind::Project => answer.project = Some(required("Project (ID, slug, or name):")?),
        Kind::Issue => {
            let check = |raw: &str| raw.parse::<IssueRef>().map(drop);
            let issue = prompter.text(
                Text::new("Issue (like ENG-123, @git or @jj):")
                    .required()
                    .with_check(&check),
            )?;
            answer.issue = Some(
                issue
                    .parse()
                    .expect("the prompt only accepts answers that parse"),
            );
        }
        Kind::Team => answer.team = Some(team("Team (key, like ENG):")?),
        Kind::Initiative => {
            answer.initiative = Some(required("Initiative (ID, slug, or name):")?);
        }
        Kind::Cycle => {
            answer.team = Some(team("Cycle team (key, like ENG):")?);
            answer.cycle = Some(required(
                "Cycle (name, number, active, next, or previous):",
            )?);
        }
        Kind::Release => answer.release = Some(required("Release (ID, name, or version):")?),
    }
    Ok(answer)
}

/// Asks where the content comes from, then for the content, and whether it
/// was typed (inline or in the editor). The editor named `editor` is
/// offered when one is configured.
fn prompt_content(
    ctx: &Ctx,
    prompter: &Prompter<'_>,
    editor: Option<&str>,
) -> Result<(Option<String>, bool)> {
    let mut methods = vec![
        Choice::new("Skip (no content)", Content::Skip),
        Choice::new("Enter inline", Content::Inline),
    ];
    if let Some(label) = editor {
        methods.push(Choice::new(format!("Open {label}"), Content::Editor));
    }
    methods.push(Choice::new("Read from file", Content::File));
    Ok(match prompter.select("Content:", methods)? {
        Content::Skip => (None, false),
        Content::Inline => (
            text_input::edited_body(&prompter.text(Text::new("Content (markdown):"))?),
            true,
        ),
        Content::File => {
            let path = prompter.text(Text::new("File path:").required())?;
            (read_file(Path::new(&path))?, false)
        }
        Content::Editor => {
            let label = editor.expect("the editor option is offered only with an editor");
            ctx.eprint(format!("Opening {label}...\n"))?;
            let content = optional_editor(ctx)?;
            if let Some(content) = &content {
                ctx.eprint(format!(
                    "Content entered ({} characters)\n",
                    content.chars().count()
                ))?;
            }
            (content, true)
        }
    })
}

/// Where prompted content comes from.
enum Content {
    Skip,
    Inline,
    Editor,
    File,
}
