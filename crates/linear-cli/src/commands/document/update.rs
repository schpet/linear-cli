//! `document update`: new fields from flags, stdin or an editor, then one
//! mutation.
use crate::cli::document::DocumentUpdate;
use crate::client::LinearClient;
use crate::commands::text_input;
use crate::commands::{confirm, draft, outcome};
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::document::*;
use crate::graphql::pagination::{self, Page};
use crate::hook::{Batch, Op, Prepared};

use super::common::{self, attach, read_source};
use super::target::{self, TargetOptions};

pub fn run(ctx: &Ctx, args: &DocumentUpdate) -> Result<()> {
    update(ctx, args).context("Failed to update document")
}

fn update(ctx: &Ctx, args: &DocumentUpdate) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::DocumentUpdate], &[])?;
    let reference = common::reference(ctx, &args.document_id)?;
    let target = target::prepare(
        ctx,
        TargetOptions {
            project: args.project.as_deref(),
            issue: args.issue.as_ref(),
            initiative: args.initiative.as_deref(),
            team: args.team.as_deref(),
            cycle: args.cycle.as_deref(),
            release: args.release.as_deref(),
        },
    )?;
    let metadata = args.title.is_some() || args.icon.is_some() || target.is_some();
    let content = match (&args.content, &args.content_file) {
        (Some(content), _) => Some(content.clone()),
        (None, Some(source)) => read_source(source)?,
        // Piped stdin is the new content when nothing else is being changed.
        (None, None) if !args.edit && !metadata && !ctx.stdin_tty() => {
            text_input::read_stdin(std::io::stdin().lock())?
        }
        (None, None) => None,
    };
    let edit = args.edit && content.is_none();
    if content.is_none() && !edit && !metadata {
        return Err(Error::invalid("No changes given").with_hint(
            "Use --title, --content, --content-file, --icon, --edit, or re-point the attachment with --project, --issue, --initiative, --team, --cycle, or --release.",
        ));
    }
    let client = ctx.client()?;
    let mut input = DocumentUpdateInput {
        title: args.title.clone(),
        icon: args.icon.clone(),
        content,
        ..Default::default()
    };
    if target.is_some() {
        ctx.spin(true, attach(client, &mut input, target.as_ref()))?;
    }
    // The write names the document by UUID: the editor's lookup gives it,
    // otherwise a slug or URL is looked up.
    let id;
    // Content typed in the editor, saved if the write is stopped before it
    // is sent, as it was before any rewrite.
    let mut typed = None;
    if edit {
        let document = ctx.spin(true, for_edit(client, &reference))?;
        id = document.id.into_inner();
        let seed = document.content.unwrap_or_default();
        ctx.eprint(format!("Opening {} in editor...\n", document.title))?;
        let edited = ctx.edit_text(&seed)?;
        if edited != seed {
            input.content = text_input::edited_markdown(&edited);
            typed = input.content.clone();
        }
        if input.content.is_none() && !metadata {
            return outcome::unchanged(ctx, args.hook.dry_run, outcome::NO_CHANGES);
        }
        // A terminal user confirms the edit; a script driving the editor
        // asked for it with --edit.
        if input.content.is_some()
            && ctx.interactive()
            && !confirm::proceed(
                ctx,
                args.confirm.yes,
                &args.hook,
                &format!("Save the edited text of \"{}\"?", document.title),
            )?
        {
            return Ok(());
        }
    } else {
        id = ctx.spin(true, common::uuid(client, &reference, &args.document_id))?;
    }
    let prepared = propose(ctx, args, client, id, input)
        .map_err(|error| draft::rescue(error, typed.as_deref(), draft::Kind::Document));
    let Some(write) = prepared? else {
        return Ok(());
    };
    let updated = ctx.spin(true, async {
        let data: UpdateDocument = client.mutate(write).await?;
        if !data.document_update.success {
            return Err(Error::new("Linear did not update the document"));
        }
        Ok(data.document_update.document)
    })?;
    ctx.print(outcome::done(
        "Updated",
        "document",
        &updated.title,
        Some(&updated.url),
    ))
}

/// Checks that new content detaches no inline comment (unless `--force`),
/// then runs the hooks on the update. `None` when `--dry-run` printed it.
fn propose(
    ctx: &Ctx,
    args: &DocumentUpdate,
    client: &LinearClient,
    id: String,
    input: DocumentUpdateInput,
) -> Result<Option<Prepared<UpdateDocument>>> {
    let guard = || ctx.spin(true, refuse_inline_comments(client, &id));
    let guarded = input.content.is_some();
    if guarded && !args.force {
        guard()?;
    }
    let mut batch = Batch::new(ctx, &args.hook)?;
    let pending = batch.add::<UpdateDocument>(UpdateDocumentVariables {
        id: id.clone(),
        input,
    })?;
    // A hook may have added content to an update that had none.
    if !guarded && !args.force && pending.variables().input.content.is_some() {
        guard()?;
    }
    Ok(batch.finish()?.map(|approval| pending.approve(&approval)))
}

async fn for_edit(client: &LinearClient, id: &str) -> Result<DocumentForEdit> {
    let data: GetDocumentForEdit = client
        .query(DocumentEditVariables { id: id.to_owned() })
        .await
        .map_err(|failure| common::not_found(failure, id))?;
    data.document
        .ok_or_else(|| Error::not_found("Document", id))
}

/// Replacing the Markdown can detach or hide inline comments, so content
/// updates stop while any open comment quotes the document.
async fn refuse_inline_comments(client: &LinearClient, id: &str) -> Result<()> {
    let comments = pagination::collect(None, |after, _first| {
        let variables = DocumentGuardVariables {
            id: id.to_owned(),
            after,
        };
        async move {
            let data: DocumentInlineCommentGuard = client
                .query(variables)
                .await
                .map_err(|failure| common::not_found(failure, id))?;
            let document = data
                .document
                .ok_or_else(|| Error::not_found("Document", id))?;
            Ok::<_, Error>(Page {
                nodes: document.comments.nodes,
                page_info: document.comments.page_info,
            })
        }
    })
    .await?;
    let open_quote = comments.into_iter().find_map(|comment| {
        let open = comment.resolved_at.is_none() && comment.archived_at.is_none();
        comment
            .quoted_text
            .filter(|_| open)
            .map(|quoted| (comment.id, quoted))
    });
    match open_quote {
        None => Ok(()),
        Some((comment, quoted)) => Err(Error::new(
            "Refusing to update document content because this document has inline comments.",
        )
        .with_hint(format!(
            "Updating Markdown content can detach or hide Linear document comments. First review comment {} quoting \"{quoted}\", then rerun with --force if you accept that risk.",
            comment.inner()
        ))),
    }
}
