//! `attachment delete`: remove one attachment, or many in bulk, from their
//! issues.
use std::collections::HashSet;

use crate::cli::attachment::AttachmentDelete;
use crate::cli::values::attachment_id;
use crate::client::LinearClient;
use crate::commands::bulk::{self, BulkInput, BulkResult, Found, Skipped, Verb};
use crate::commands::{confirm, outcome};
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::attachment::DeleteAttachment;
use crate::graphql::operations::common::IdVariables;
use crate::hook::{Op, Prepared};

pub fn run(ctx: &Ctx, args: &AttachmentDelete) -> Result<()> {
    delete(ctx, args).context("Failed to delete attachment")
}

fn delete(ctx: &Ctx, args: &AttachmentDelete) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::AttachmentDelete], &[])?;
    confirm::require_terminal(ctx, args.confirm.yes, &args.hook)?;
    let input = BulkInput::from(&args.bulk);
    if input.requested() {
        return delete_bulk(ctx, args, &input);
    }
    let id = args.id.as_deref().ok_or_else(|| {
        Error::invalid("Attachment ID required").with_hint("Use --bulk for multiple attachments.")
    })?;
    let client = ctx.client()?;
    let attachment = ctx.spin(true, super::details(client, id))?;
    let question = format!(
        "Delete attachment \"{}\" from {}?",
        attachment.title, attachment.issue.identifier
    );
    if !confirm::proceed(ctx, args.confirm.yes, &args.hook, &question)? {
        return Ok(());
    }
    let variables = IdVariables { id: id.to_owned() };
    let Some(write) = crate::hook::prepare::<DeleteAttachment>(ctx, &args.hook, variables)? else {
        return Ok(());
    };
    ctx.spin(true, submit(client, write))?;
    ctx.print(outcome::done(
        "Deleted",
        "attachment",
        &format!("{} from {}", attachment.title, attachment.issue.identifier),
        None,
    ))
}

fn delete_bulk(ctx: &Ctx, args: &AttachmentDelete, input: &BulkInput<'_>) -> Result<()> {
    let mut ids = bulk::collect_ids(input, &mut std::io::stdin().lock())?;
    // One attachment listed in upper and in lower case is still one.
    let mut seen = HashSet::new();
    ids.retain(|original| attachment_id(original).map_or(true, |id| seen.insert(id)));
    if ids.is_empty() {
        return Err(Error::new("No attachment IDs provided for bulk delete"));
    }
    let client = ctx.client()?;
    let (found, missing) = bulk::look_up(ctx, ids, |original| look_up_item(client, original));
    let verb = Verb {
        present: "delete",
        past: "deleted",
    };
    ctx.eprint(bulk::preview(&found, &missing, "attachment", verb))?;
    if found.is_empty() {
        return Err(bulk::none_found(&missing, "attachments"));
    }
    let question = format!("Delete {}?", bulk::count(found.len(), "attachment"));
    if !confirm::proceed(ctx, args.confirm.yes, &args.hook, &question)? {
        return Ok(());
    }
    let Some((items, approval)) = bulk::prepare(
        ctx,
        &args.hook,
        found,
        &missing,
        "attachment",
        |batch, id| batch.add::<DeleteAttachment>(IdVariables { id: id.clone() }),
    )?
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
    bulk::report(ctx, &results, "attachment", verb)
}

/// Looks up one listed attachment; the found item is its UUID.
async fn look_up_item(
    client: &LinearClient,
    original: String,
) -> std::result::Result<Found<String>, Skipped> {
    let found = async {
        let id = attachment_id(&original).map_err(Error::invalid)?;
        let attachment = super::details(client, &id).await?;
        Ok::<_, Error>((id, attachment))
    };
    match found.await {
        Ok((id, attachment)) => Ok(Found {
            original,
            name: format!("{}: {}", attachment.issue.identifier, attachment.title),
            item: id,
        }),
        Err(error) => Err(Skipped::failed(original, &error)),
    }
}

async fn submit(client: &LinearClient, write: Prepared<DeleteAttachment>) -> Result<()> {
    let data: DeleteAttachment = client.mutate(write).await?;
    if !data.attachment_delete.success {
        return Err(Error::new("Linear did not delete the attachment"));
    }
    Ok(())
}
