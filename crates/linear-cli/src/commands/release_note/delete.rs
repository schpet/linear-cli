//! `release-note delete`: delete one release note after confirmation.
use crate::cli::release_note::ReleaseNoteDelete;
use crate::commands::{confirm, outcome};
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::release_note::DeleteReleaseNote;
use crate::hook::Op;

pub fn run(ctx: &Ctx, args: &ReleaseNoteDelete) -> Result<()> {
    delete(ctx, args).context("Failed to delete release note")
}

fn delete(ctx: &Ctx, args: &ReleaseNoteDelete) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::ReleaseNoteDelete], &[])?;
    confirm::require_terminal(ctx, args.confirm.yes, &args.hook)?;
    super::check_reference(&args.id)?;
    let client = ctx.client()?;
    let note = ctx.spin(true, super::look_up(client, &args.id))?;
    let label = super::label(note.title.as_deref(), &note.slug_id);
    let question = format!("Delete release note \"{label}\"?");
    if !confirm::proceed(ctx, args.confirm.yes, &args.hook, &question)? {
        return Ok(());
    }
    let variables = IdVariables {
        id: note.id.into_inner(),
    };
    let Some(write) = crate::hook::prepare::<DeleteReleaseNote>(ctx, &args.hook, variables)? else {
        return Ok(());
    };
    let data: DeleteReleaseNote = ctx.spin(true, client.mutate(write))?;
    if !data.release_note_delete.success {
        return Err(Error::new("Linear did not delete the release note"));
    }
    ctx.print(outcome::done("Deleted", "release note", &label, None))
}
