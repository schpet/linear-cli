//! Delete a single label or an empty label group.
use super::lookup;
use crate::cli::label::LabelDelete;
use crate::commands::{confirm, outcome};
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::label::{DeleteIssueLabel, GetGroupChildren};
use crate::hook::Op;

pub fn run(ctx: &Ctx, args: &LabelDelete) -> Result<()> {
    delete(ctx, args).context("Failed to delete label")
}

fn delete(ctx: &Ctx, args: &LabelDelete) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::LabelDelete], &[])?;
    confirm::require_terminal(ctx, args.confirm.yes, &args.hook)?;
    let label = lookup::target(ctx, &args.name_or_id, args.team.as_deref())?;
    let client = ctx.client()?;
    let variables = IdVariables {
        id: label.id.inner().to_owned(),
    };
    // Linear cascades a group deletion to its children, including labels
    // that ordinary lists may hide.
    if label.is_group {
        let data: GetGroupChildren = ctx.spin(true, client.query(variables.clone()))?;
        if let Some(child) = data.issue_label.children.nodes.first() {
            return Err(Error::new(format!("Cannot delete group {} while it contains {} ({})", label.name, child.name, child.id.inner()))
                .with_hint("Move each child with `label update <LABEL> --parent <GROUP>` or detach it with `--clear-parent` first."));
        }
    }
    let kind = super::kind(&label);
    let display = lookup::display(&label);
    let question = format!("Delete {kind} {display}?");
    if !confirm::proceed(ctx, args.confirm.yes, &args.hook, &question)? {
        return Ok(());
    }
    let Some(write) = crate::hook::prepare::<DeleteIssueLabel>(ctx, &args.hook, variables)? else {
        return Ok(());
    };
    let result: DeleteIssueLabel = ctx.spin(true, client.mutate(write))?;
    if !result.issue_label_delete.success {
        return Err(Error::new("Linear did not delete the label"));
    }
    ctx.print(outcome::done("Deleted", kind, &display, None))
}
