//! `document delete`: move one document, or many in bulk, to the trash.
use crate::cli::document::DocumentDelete;
use crate::client::LinearClient;
use crate::commands::bulk::{self, BulkInput, BulkResult, Found, Skipped, Verb};
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::document::DeleteDocument;
use crate::hook::{Op, Prepared};
use crate::refs;

pub fn run(ctx: &Ctx, args: &DocumentDelete) -> Result<()> {
    delete(ctx, args).context("Failed to delete document")
}

fn delete(ctx: &Ctx, args: &DocumentDelete) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::DocumentDelete], &[])?;
    if !args.confirm.yes && !args.hook.dry_run {
        ctx.require_tty("for confirmation", "--yes")?;
    }
    let input = BulkInput::from(&args.bulk);
    if input.requested() {
        return delete_bulk(ctx, args, &input);
    }
    let original = args.document_id.as_deref().ok_or_else(|| {
        Error::invalid("Document ID required").with_hint("Use --bulk for multiple documents.")
    })?;
    let id = super::common::reference(ctx, original)?;
    let client = ctx.client()?;
    let document = ctx.spin(true, async {
        super::common::details(client, &id)
            .await?
            .ok_or_else(|| Error::not_found("Document", original))
    })?;
    let question = format!("Delete document \"{}\"?", document.title);
    if !args.confirm.yes && !args.hook.dry_run && !ctx.confirm(&question, "--yes")? {
        return outcome::canceled(ctx);
    }
    let variables = IdVariables {
        id: document.id.inner().to_owned(),
    };
    let Some(write) = crate::hook::prepare::<DeleteDocument>(ctx, &args.hook, variables)? else {
        return Ok(());
    };
    ctx.spin(true, submit(client, write))?;
    ctx.print(outcome::done("Deleted", "document", &document.title, None))
}

fn delete_bulk(ctx: &Ctx, args: &DocumentDelete, input: &BulkInput<'_>) -> Result<()> {
    let ids = bulk::collect_ids(input, &mut std::io::stdin().lock())?;
    if ids.is_empty() {
        return Err(Error::new("No document IDs provided for bulk delete"));
    }
    let scope = ctx.scope()?;
    let targets: Vec<_> = ids
        .into_iter()
        .map(|original| {
            let id = refs::document::parse(&original, &scope);
            (original, id)
        })
        .collect();
    let client = ctx.client()?;
    let (found, missing) = bulk::look_up(ctx, targets, |(original, id)| {
        look_up_item(client, original, id)
    });
    let verb = Verb {
        present: "delete",
        past: "deleted",
    };
    ctx.eprint(bulk::preview(&found, &missing, "document", verb))?;
    if found.is_empty() {
        return Err(bulk::none_found(&missing, "documents"));
    }
    let question = format!("Delete {}?", bulk::count(found.len(), "document"));
    if !args.confirm.yes && !args.hook.dry_run && !ctx.confirm(&question, "--yes")? {
        return outcome::canceled(ctx);
    }
    let Some((items, approval)) =
        bulk::prepare(ctx, &args.hook, found, &missing, "document", |batch, id| {
            batch.add::<DeleteDocument>(IdVariables { id: id.clone() })
        })?
    else {
        return Ok(());
    };
    let items: Vec<_> = items
        .into_iter()
        .map(|(found, pending)| (found, pending.approve(&approval)))
        .collect();
    let mut results = bulk::run(ctx, items, |(found, write)| async move {
        let outcome = submit(client, write).await;
        found.result(outcome)
    })?;
    results.extend(missing.into_iter().map(BulkResult::from));
    bulk::report(ctx, &results, "document", verb)
}

/// Looks up one listed document; the found item is its UUID.
async fn look_up_item(
    client: &LinearClient,
    original: String,
    id: Result<String>,
) -> std::result::Result<Found<String>, Skipped> {
    let document = async { super::common::details(client, &id?).await }.await;
    match document {
        Ok(Some(document)) => Ok(Found {
            original,
            name: document.title,
            item: document.id.into_inner(),
        }),
        Ok(None) => Err(Skipped::not_found(original, "Document")),
        Err(error) => Err(Skipped::failed(original, &error)),
    }
}

async fn submit(client: &LinearClient, write: Prepared<DeleteDocument>) -> Result<()> {
    let data: DeleteDocument = client.mutate(write).await?;
    if !data.document_delete.success {
        return Err(Error::new("Linear did not delete the document"));
    }
    Ok(())
}
