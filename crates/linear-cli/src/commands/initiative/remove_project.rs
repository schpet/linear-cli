//! `initiative remove-project`: unlink a project from an initiative.
use crate::cli::initiative::InitiativeRemoveProject;
use crate::commands::{confirm, outcome};
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::initiative::RemoveProjectFromInitiative;
use crate::hook::Op;

use super::common::Pair;

pub fn run(ctx: &Ctx, args: &InitiativeRemoveProject) -> Result<()> {
    remove(ctx, args).context("Failed to remove project from initiative")
}

fn remove(ctx: &Ctx, args: &InitiativeRemoveProject) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::InitiativeProjectDelete], &[])?;
    confirm::require_terminal(ctx, args.confirm.yes, &args.hook)?;
    let pair = Pair::parse(ctx, &args.initiative, &args.project)?;
    let client = ctx.client()?;
    let link = ctx.spin(true, pair.link(client))?;
    let Some(link_id) = link.id else {
        return Err(Error::new(format!(
            "Project \"{}\" is not linked to initiative \"{}\"",
            link.project, link.initiative
        )));
    };
    let question = format!(
        "Remove \"{}\" from initiative \"{}\"?",
        link.project, link.initiative
    );
    if !confirm::proceed(ctx, args.confirm.yes, &args.hook, &question)? {
        return Ok(());
    }
    let variables = IdVariables { id: link_id };
    let Some(write) =
        crate::hook::prepare::<RemoveProjectFromInitiative>(ctx, &args.hook, variables)?
    else {
        return Ok(());
    };
    let result: RemoveProjectFromInitiative = ctx.spin(true, client.mutate(write))?;
    if !result.initiative_to_project_delete.success {
        return Err(Error::new("Linear did not unlink the project"));
    }
    ctx.print(outcome::done(
        "Removed",
        "project",
        &format!("{} from initiative {}", link.project, link.initiative),
        None,
    ))
}
