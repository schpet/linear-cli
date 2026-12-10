use chrono::NaiveDate;

use super::write::{self as shared, Backend, CreateSettings, Parent, Ui};
use super::write_network::NetworkBackend;
use crate::{
    cli::{
        HookArgs,
        issue::IssueCreate,
        values::{Priority, UserRef},
    },
    commands::{confirm, draft, outcome, team_key::configured_team_key},
    config::AssignSelf,
    ctx::Ctx,
    error::{Error, Result, ResultExt},
    graphql::{edit::Edit, operations::issue::CreateIssueVariables, scalars::TimelessDate},
    hook::Op,
    platform::{
        editor,
        prompt::{Choice, Prompter, Text},
        spinner::Spinner,
    },
    refs,
};

pub fn run(ctx: &Ctx, args: &IssueCreate) -> Result<()> {
    create(ctx, args).context("Failed to create issue")
}

fn create(ctx: &Ctx, args: &IssueCreate) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::IssueCreate], &[])?;
    // `--interactive` asks for every field; clap keeps it apart from the
    // field flags, so it never overrides a given value.
    let interactive = ctx.optional_prompts(args.interactive)?;
    let parent = super::reference::parent(ctx, args.parent.as_ref())?;
    let mut fields = Fields::new(args, parent);
    let description = fields.local()?;
    // A title typed at the prompt is confirmed before the issue is created.
    let typed = !interactive && fields.needs_title();
    if typed {
        if !ctx.interactive() {
            return Err(ctx.missing_value(
                "Title is required",
                "--title (or a --template that sets one)",
            ));
        }
        // Settle the team first, so a missing one does not throw away the
        // title once it is typed.
        if fields.team.is_none() && configured_team_key(ctx.options()).is_none() {
            fields.team = Some(pick_team(ctx)?);
        }
        fields.title = Some(ctx.prompter()?.text(Text::new("Title:").required())?);
    }
    // A dry run sends nothing, so it asks for no confirmation.
    let confirm = Confirm {
        typed,
        yes: args.confirm.yes || args.hook.dry_run,
    };
    let mut ui = Prompts::new(ctx);
    create_with(
        ctx,
        &mut ui,
        &fields,
        description,
        interactive,
        confirm,
        &args.hook,
    )
}

/// Whether to ask before creating: after the `--interactive` wizard, or when
/// the title was `typed` at a prompt, unless `yes` (`--yes` or `--dry-run`)
/// was given.
#[derive(Clone, Copy)]
struct Confirm {
    typed: bool,
    yes: bool,
}

/// Asks which team a new issue goes to when none is given or configured.
fn pick_team(ctx: &Ctx) -> Result<String> {
    let teams = ctx.spin(true, refs::team::fetch_all(ctx.client()?))?;
    if teams.is_empty() {
        return Err(refs::team::none_accessible());
    }
    let choices = teams
        .into_iter()
        .map(|team| Choice::new(format!("{} ({})", team.name, team.key), team.key))
        .collect();
    ctx.prompter()?.select("Team:", choices)
}

/// Creates the issue, unless the user declines to.
fn create_with(
    ctx: &Ctx,
    ui: &mut Prompts<'_>,
    fields: &Fields,
    description: Option<String>,
    interactive: bool,
    confirm: Confirm,
    hook: &HookArgs,
) -> Result<()> {
    let backend = backend(ctx)?;
    let settings = settings(ctx);
    // A description typed in the wizard, saved if the hooks stop the write.
    let (input, typed) = if interactive {
        let prompted = ctx.block_on(super::create_prompt::prompt(
            &backend, ui, &settings, fields,
        ))?;
        ui.pause();
        let question = format!(
            "Create issue \"{}\" in {}?",
            prompted.title, prompted.team_key
        );
        if !confirm::proceed(ctx, confirm.yes, &question)? {
            return Ok(());
        }
        ui.note(&header(&prompted.team_key))?;
        let typed = match &prompted.input.description {
            Edit::Set(text) => Some(text.clone()),
            Edit::Unchanged | Edit::Clear => None,
        };
        (prompted.input, typed)
    } else {
        let fallback = ctx.interactive();
        let assembled = ctx.block_on(flag_input(
            &backend,
            ui,
            &settings,
            fields,
            description,
            fallback,
        ))?;
        ui.pause();
        if confirm.typed {
            let title = fields.title.as_deref().unwrap_or_default();
            let question = format!("Create issue \"{title}\" in {}?", assembled.team_display);
            if !confirm::proceed(ctx, confirm.yes, &question)? {
                return Ok(());
            }
        }
        ui.note(&header(&assembled.team_display))?;
        (assembled.input, None)
    };
    let variables = CreateIssueVariables { input };
    let prepared = crate::hook::prepare::<crate::graphql::operations::issue::CreateIssue>(
        ctx, hook, variables,
    )
    .map_err(|error| match &typed {
        Some(text) => draft::rescue(error, text, draft::Kind::WizardDescription),
        None => error,
    });
    let Some(write) = prepared? else {
        return Ok(());
    };
    let issue = ctx.spin(true, backend.create(write))?;
    ctx.print(output(&issue))
}

/// The API backend issue creation and updates resolve names through.
pub(super) fn backend(ctx: &Ctx) -> Result<NetworkBackend> {
    Ok(NetworkBackend {
        client: ctx.client()?.clone(),
        options: ctx.options().clone(),
        workspace: ctx.scope()?.workspace.map(str::to_owned),
    })
}

fn settings(ctx: &Ctx) -> CreateSettings {
    let options = ctx.options();
    CreateSettings {
        default_team: configured_team_key(options),
        assign_self: options.issue_create_assign_self(),
        ask_project: options.issue_create_ask_project(),
    }
}

/// Terminal prompts for issue creation. A spinner runs while issue creation
/// looks things up, pausing for each question and line of output.
struct Prompts<'a> {
    ctx: &'a Ctx,
    spinner: Option<Spinner>,
}

impl<'a> Prompts<'a> {
    fn new(ctx: &'a Ctx) -> Self {
        let mut prompts = Self { ctx, spinner: None };
        prompts.resume();
        prompts
    }

    fn pause(&mut self) {
        self.spinner = None;
    }

    fn resume(&mut self) {
        if self.spinner.is_none() {
            self.spinner = Some(self.ctx.spinner(true, ""));
        }
    }

    fn ask<T>(&mut self, question: impl FnOnce(&Prompter<'_>) -> Result<T>) -> Result<T> {
        self.pause();
        let answer = question(&self.ctx.prompter()?);
        self.resume();
        answer
    }
}

impl Ui for Prompts<'_> {
    fn text(&mut self, text: Text<'_>) -> Result<String> {
        self.ask(|prompter| prompter.text(text))
    }

    fn parsed<T>(
        &mut self,
        text: Text<'_>,
        parse: &dyn Fn(&str) -> std::result::Result<T, String>,
    ) -> Result<Option<T>> {
        self.ask(|prompter| prompter.parsed(text, parse))
    }

    fn choose<T>(&mut self, message: &str, choices: Vec<Choice<T>>, default: usize) -> Result<T> {
        self.ask(|prompter| prompter.select_from(message, choices, default))
    }

    fn checkbox<T>(&mut self, message: &str, choices: Vec<Choice<T>>) -> Result<Vec<T>> {
        self.ask(|prompter| prompter.multi_select(message, choices))
    }

    fn confirm(&mut self, message: &str, default: bool) -> Result<bool> {
        self.ask(|prompter| prompter.confirm(message, default))
    }

    fn note(&mut self, text: &str) -> Result<()> {
        let spinning = self.spinner.is_some();
        self.pause();
        self.ctx.eprint(text)?;
        if spinning {
            self.resume();
        }
        Ok(())
    }

    fn discover_editor(&mut self) -> Result<Option<String>> {
        Ok(editor::configured_name(&self.ctx.config().child_env))
    }

    fn optional_editor(&mut self) -> Result<Option<String>> {
        self.pause();
        let edited = self.ctx.edit_text("");
        self.resume();
        Ok(crate::commands::text_input::edited_body(&edited?))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Fields {
    pub title: Option<String>,
    pub start: bool,
    pub assignee: Option<UserRef>,
    pub delegate: Option<UserRef>,
    pub due_date: Option<NaiveDate>,
    pub parent: Option<String>,
    pub priority: Option<Priority>,
    pub estimate: Option<i32>,
    pub description: Option<String>,
    pub description_file: Option<crate::cli::values::TextSource>,
    pub labels: Vec<String>,
    pub team: Option<String>,
    pub project: Option<String>,
    pub state: Option<String>,
    pub milestone: Option<String>,
    pub cycle: Option<String>,
    pub template: Option<String>,
    pub use_default_template: bool,
}
pub type Input = crate::graphql::operations::issue::IssueCreateInput;
impl Fields {
    pub fn local(&self) -> Result<Option<String>, Error> {
        shared::description(self.description.as_deref(), self.description_file.as_ref())
    }
    /// Neither `--title` nor a template provides the title.
    fn needs_title(&self) -> bool {
        self.title.as_deref().is_none_or(str::is_empty) && self.template.is_none()
    }
}
// Template resolution intentionally separate from project templates: type ISSUE,
// team availability and all selected fields checked; never parse templateData.
pub trait Templates {
    fn issue_template(
        &self,
        reference: String,
        team_id: String,
    ) -> impl std::future::Future<Output = Result<String, Error>> + Send;
}
pub async fn parent<B: Backend>(
    backend: &B,
    reference: Option<&str>,
) -> Result<(Option<String>, Option<Parent>), Error> {
    match reference.filter(|reference| !reference.is_empty()) {
        None => Ok((None, None)),
        Some(reference) => {
            let id = backend.parent_id(reference.to_owned()).await?;
            let data = backend.parent_metadata(id.clone()).await?;
            Ok((Some(id), data))
        }
    }
}
pub async fn project<B: Backend, U: Ui>(
    backend: &B,
    ui: &mut U,
    value: &str,
    interactive: bool,
) -> Result<String, Error> {
    if let Some(id) = backend.project(value.to_owned()).await? {
        return Ok(id);
    }
    if interactive {
        let options = backend.project_options(value.to_owned()).await?;
        if !options.is_empty()
            && let Some(id) = select_option(ui, "Project", value, &options)?
        {
            return Ok(id);
        }
    }
    Err(Error::not_found("Project", value))
}
/// The ID of the status a started issue of the team is created in: its first
/// started status, the one `issue start` moves issues to.
pub(super) fn first_started(states: &[shared::State], team: &str) -> Result<String, Error> {
    shared::lowest_of_kind(states, "started")
        .map(|state| state.id.clone())
        .ok_or_else(|| {
            Error::new(format!("Team {team} has no started status")).with_hint(format!(
                "Run `linear team states {team}` to see its statuses, or create the issue without starting it."
            ))
        })
}
pub struct FlagInput {
    pub input: Input,
    pub team_display: String,
}
pub async fn flag_input<B: Backend + Templates, U: Ui>(
    backend: &B,
    ui: &mut U,
    settings: &CreateSettings,
    fields: &Fields,
    description: Option<String>,
    interactive_fallback: bool,
) -> Result<FlagInput, Error> {
    // `--start` assigns the issue to its creator, so it cannot also go to
    // someone else, and it picks the status itself.
    if fields.start
        && fields
            .assignee
            .as_ref()
            .is_some_and(|user| *user != UserRef::Me)
    {
        return Err(
            Error::invalid("Cannot use --start with an --assignee other than @me").with_hint(
                "Omit --start and pass `--state started` to create a started issue for someone else.",
            ),
        );
    }
    if fields.start && fields.state.is_some() {
        return Err(Error::invalid("Cannot use --start with --state")
            .with_hint("--start uses the team's first started status; omit one of the two."));
    }
    let (team_id, team_reference) = match &fields.team {
        Some(value) => {
            let team = backend.team(value.clone()).await?;
            (team.id, team.key)
        }
        None => {
            let reference = settings
                .default_team
                .clone()
                .filter(|v| !v.is_empty())
                .ok_or_else(crate::commands::team_key::no_team)?;
            match backend.find_team(reference.clone()).await? {
                Some(team) => (team.id, reference),
                None => {
                    let id = if interactive_fallback {
                        let options = backend.team_options(reference.clone()).await?;
                        if options.is_empty() {
                            None
                        } else {
                            select_option(ui, "Team", &reference, &options)?
                        }
                    } else {
                        None
                    };
                    (
                        id.ok_or_else(|| Error::not_found("Team", &reference))?,
                        reference,
                    )
                }
            }
        }
    };
    let template = match &fields.template {
        Some(value) => Some(
            backend
                .issue_template(value.clone(), team_id.clone())
                .await?,
        ),
        None => None,
    };
    let assignee = if fields.start {
        Some(UserRef::Me)
    } else {
        fields.assignee.clone()
    };
    // State BEFORE always-self Viewer, even when explicit assignee later overrides.
    let state = match &fields.state {
        Some(value) => Some(backend.state(team_reference.clone(), value.clone()).await?),
        None if fields.start => {
            let states = backend.states(team_reference.clone()).await?;
            Some(first_started(&states, &team_reference)?)
        }
        None => None,
    };
    let mut assignee_id = if settings.assign_self == AssignSelf::Always {
        Some(backend.viewer().await?)
    } else {
        None
    };
    if let Some(user) = assignee {
        assignee_id = Some(backend.user(user).await?)
    }
    let delegate_id = match &fields.delegate {
        Some(agent) => Some(backend.agent(agent.clone()).await?),
        None => None,
    };
    let mut label_ids = Vec::new();
    for value in &fields.labels {
        let mut id = backend.label(team_reference.clone(), value.clone()).await?;
        if id.as_deref().is_none_or(str::is_empty) && interactive_fallback {
            let options = backend
                .label_options(team_reference.clone(), value.clone())
                .await?;
            if !options.is_empty() {
                id = select_option(ui, "Issue label", value, &options)?
            }
        }
        label_ids.push(
            id.filter(|id| !id.is_empty())
                .ok_or_else(|| Error::not_found("Issue label", value))?,
        );
    }
    let project = match &fields.project {
        Some(value) => Some(project(backend, ui, value, interactive_fallback).await?),
        None => None,
    };
    let milestone = match &fields.milestone {
        Some(value) if crate::refs::is_linear_uuid(value) => Some(value.clone()),
        Some(value) => {
            let project=project.clone().ok_or_else(||Error::new("--milestone requires --project to be set")
                .with_hint("Use --project to specify which project the milestone belongs to, or pass a milestone UUID directly."))?;
            Some(backend.milestone(project, value.clone()).await?)
        }
        None => None,
    };
    let cycle = match &fields.cycle {
        Some(value) => Some(backend.cycle(team_id.clone(), value.clone()).await?),
        None => None,
    };
    let (parent_id, parent_data) = parent(backend, fields.parent.as_deref()).await?;
    let project = match project.filter(|v| !v.is_empty()) {
        Some(project) => Edit::Set(project),
        None => match parent_data {
            Some(parent) => Edit::set_or_clear(parent.project_id),
            None => Edit::Unchanged,
        },
    };
    Ok(FlagInput {
        team_display: team_reference,
        input: Input {
            title: Edit::set_or_unchanged(fields.title.clone()),
            assignee_id: Edit::set_or_unchanged(assignee_id),
            delegate_id: Edit::set_or_unchanged(delegate_id),
            due_date: Edit::set_or_unchanged(fields.due_date.map(TimelessDate::from)),
            parent_id: Edit::set_or_unchanged(parent_id),
            priority: Edit::set_or_unchanged(fields.priority.map(Priority::number)),
            estimate: Edit::set_or_unchanged(fields.estimate),
            label_ids: Some(label_ids),
            team_id,
            project_id: project,
            project_milestone_id: Edit::set_or_unchanged(milestone),
            cycle_id: Edit::set_or_unchanged(cycle),
            state_id: Edit::set_or_unchanged(state),
            template_id: Edit::set_or_unchanged(template),
            use_default_template: if fields.template.is_none() {
                Edit::Set(fields.use_default_template)
            } else {
                Edit::Unchanged
            },
            description: Edit::set_or_unchanged(description),
        },
    })
}
fn header(team: &str) -> String {
    format!("Creating issue in {team}\n")
}
fn output(issue: &shared::Created) -> String {
    outcome::done(
        "Created",
        "issue",
        &format!("{}: {}", issue.identifier, issue.title),
        Some(&issue.url),
    )
}

/// Offers the near matches for a reference that did not resolve. `None` when
/// there are none or the user declines them all.
pub fn select_option<U: Ui>(
    ui: &mut U,
    kind: &str,
    original: &str,
    options: &[shared::Named],
) -> Result<Option<String>, Error> {
    let mut seen = std::collections::HashSet::new();
    let candidates: Vec<&shared::Named> = options
        .iter()
        .filter(|option| seen.insert(option.id.as_str()))
        .collect();
    let Some(suggestions) = shared::suggestions(kind, original, &candidates) else {
        return Ok(None);
    };
    ui.note(&suggestions.note)?;
    ui.choose(&suggestions.question, suggestions.choices, 0)
}

impl Fields {
    /// The fields `action` asks for, with `--parent` as
    /// [`super::reference::parent`] read it.
    fn new(action: &crate::cli::issue::IssueCreate, parent: Option<String>) -> Self {
        Self {
            title: action.title.clone(),
            start: action.start,
            assignee: action.assignee.clone(),
            delegate: action.delegate.clone(),
            due_date: action.due_date,
            parent,
            priority: action.priority,
            estimate: action.estimate,
            description: action.description.clone(),
            description_file: action.description_file.clone(),
            labels: action.label.clone(),
            team: action.team.clone(),
            project: action.project.clone(),
            state: action.state.clone(),
            milestone: action.milestone.clone(),
            cycle: action.cycle.clone(),
            template: action.template.clone(),
            use_default_template: !action.no_use_default_template,
        }
    }
}
