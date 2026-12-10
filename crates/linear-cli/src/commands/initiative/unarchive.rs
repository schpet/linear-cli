//! `initiative unarchive`: find the archived initiative, confirm, restore it.
use crate::cli::initiative::InitiativeUnarchive;
use crate::client::LinearClient;
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::initiative::{
    ArchivedLookupVariables, GetInitiativeForUnarchive, UnarchiveDetail, UnarchiveInitiative,
    UnarchiveVariables,
};
use crate::hook::Op;
use crate::refs::{self, initiative::Archived};

pub fn run(ctx: &Ctx, args: &InitiativeUnarchive) -> Result<()> {
    unarchive(ctx, args).context("Failed to unarchive initiative")
}

fn unarchive(ctx: &Ctx, args: &InitiativeUnarchive) -> Result<()> {
    // An initiative that is not archived proposes no write.
    crate::hook::preflight(ctx, &args.hook, &[], &[Op::InitiativeUnarchive])?;
    if !args.confirm.yes && !args.hook.dry_run {
        ctx.require_tty("for confirmation", "--yes")?;
    }
    let original = &args.initiative_id;
    let reference = super::common::reference(ctx, original)?;
    let client = ctx.client()?;
    let detail = ctx.spin(true, async {
        let id = refs::initiative::resolve(client, &reference, Archived::Include).await?;
        details(client, &id, original).await
    })?;
    if detail.archived_at.is_none() {
        return outcome::unchanged(
            ctx,
            args.hook.dry_run,
            &format!("Initiative \"{}\" is not archived.\n", detail.name),
        );
    }
    let question = format!("Unarchive initiative \"{}\"?", detail.name);
    if !args.confirm.yes && !args.hook.dry_run && !ctx.confirm(&question, "--yes")? {
        return outcome::canceled(ctx);
    }
    let variables = UnarchiveVariables {
        id: detail.id.inner().to_owned(),
    };
    let Some(write) = crate::hook::prepare::<UnarchiveInitiative>(ctx, &args.hook, variables)?
    else {
        return Ok(());
    };
    let result: UnarchiveInitiative = ctx.spin(true, client.mutate(write))?;
    if !result.initiative_unarchive.success {
        return Err(Error::new("Linear did not unarchive the initiative"));
    }
    let url = result.initiative_unarchive.entity.map(|entity| entity.url);
    let output = outcome::done("Unarchived", "initiative", &detail.name, url.as_deref());
    ctx.print(output)
}

async fn details(client: &LinearClient, id: &str, original: &str) -> Result<UnarchiveDetail> {
    let data: GetInitiativeForUnarchive = client
        .query(ArchivedLookupVariables {
            id: cynic::Id::new(id),
        })
        .await?;
    data.initiatives
        .nodes
        .into_iter()
        .next()
        .ok_or_else(|| Error::not_found("Initiative", original))
}
