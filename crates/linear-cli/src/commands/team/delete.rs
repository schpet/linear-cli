//! `team delete`: delete a team after moving its issues to another team.
use crate::cli::team::TeamDelete;
use crate::client::LinearClient;
use crate::commands::bulk::{self, BulkOutcome, BulkResult, Verb};
use crate::commands::confirm;
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::edit::Edit;
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::issue::{IssueUpdateInput, UpdateIssueVariables};
use crate::graphql::operations::team::{
    DeleteTeam, GetTeamIssuesForMove, MoveIssue, MoveIssueToTeam, MovePageVariables,
};
use crate::graphql::pagination::{self, Page};
use crate::hook::{Batch, Op, Prepared};
use crate::platform::prompt::Choice;
use crate::refs::{self, team::ResolvedTeam, team::TeamReference};

pub fn run(ctx: &Ctx, args: &TeamDelete) -> Result<()> {
    delete(ctx, args).context("Failed to delete team")
}

fn delete(ctx: &Ctx, args: &TeamDelete) -> Result<()> {
    // A team with no issues moves none.
    crate::hook::preflight(ctx, &args.hook, &[Op::TeamDelete], &[Op::IssueUpdate])?;
    confirm::require_terminal(ctx, args.confirm.yes, &args.hook)?;
    let scope = ctx.scope()?;
    let source = TeamReference::parse(&args.team, &scope)?;
    let target = args
        .move_issues
        .as_deref()
        .map(|target| TeamReference::parse(target, &scope))
        .transpose()?;
    let client = ctx.client()?;
    let (team, target, issues) = ctx.spin(true, async {
        let team = refs::team::resolve(client, &source).await?;
        let target = match &target {
            Some(target) => Some(refs::team::resolve(client, target).await?),
            None => None,
        };
        if target.as_ref().is_some_and(|target| target.id == team.id) {
            return Err(Error::new("Cannot move issues to the team being deleted"));
        }
        let issues = team_issues(client, &team).await?;
        Ok((team, target, issues))
    })?;
    let target = match target {
        _ if issues.is_empty() => None,
        Some(target) => Some(target),
        None => Some(choose_target(ctx, client, &team, issues.len())?),
    };
    let question = match &target {
        Some(target) => format!(
            "Move {} issue(s) to {} and delete team \"{}: {}\"?",
            issues.len(),
            target.key,
            team.key,
            team.name
        ),
        None => format!("Delete team \"{}: {}\"?", team.key, team.name),
    };
    if !confirm::proceed(ctx, args.confirm.yes, &args.hook, &question)? {
        return Ok(());
    }
    // Every move, then the delete, passes its hooks before any is sent.
    let mut batch = Batch::new(ctx, &args.hook)?;
    let mut moves = Vec::new();
    if let Some(target) = &target {
        for issue in &issues {
            // Issue writes name the issue by identifier, as `issue update`
            // does: the envelope's `id` is `ENG-123`, never the UUID.
            let variables = UpdateIssueVariables {
                id: issue.identifier.clone(),
                input: IssueUpdateInput {
                    team_id: Edit::Set(target.id.clone()),
                    ..Default::default()
                },
            };
            let pending = batch.add::<MoveIssueToTeam>(variables)?;
            // An issue that stays would be deleted with the team.
            if pending.variables().input.team_id != Edit::Set(target.id.clone()) {
                return Err(Error::new(format!(
                    "A hook changed the `teamId` that moves {} to {}, so team {} can't be deleted",
                    issue.identifier, target.key, team.key
                )));
            }
            moves.push((issue, pending));
        }
    }
    let delete = batch.add::<DeleteTeam>(IdVariables {
        id: team.id.clone(),
    })?;
    let Some(approval) = batch.finish()? else {
        return Ok(());
    };
    let moves: Vec<_> = moves
        .into_iter()
        .map(|(issue, pending)| (issue, pending.approve(&approval)))
        .collect();
    if let Some(target) = &target {
        move_issues(ctx, client, &team, target, moves)?;
    }
    let result: DeleteTeam = ctx.spin(true, client.mutate(delete.approve(&approval)))?;
    if !result.team_delete.success {
        return Err(Error::new("Linear did not delete the team"));
    }
    ctx.print(outcome::done(
        "Deleted",
        "team",
        &format!("{}: {}", team.key, team.name),
        None,
    ))
}

/// Every issue of the team.
async fn team_issues(client: &LinearClient, team: &ResolvedTeam) -> Result<Vec<MoveIssue>> {
    pagination::collect(None, |after, first| {
        let variables = MovePageVariables {
            team_id: team.id.clone(),
            first,
            after,
        };
        async move {
            let data: GetTeamIssuesForMove = client.query(variables).await?;
            let issues = data
                .team
                .ok_or_else(|| Error::not_found("Team", &team.key))?
                .issues;
            Ok::<Page<MoveIssue>, Error>(Page {
                nodes: issues.nodes,
                page_info: issues.page_info,
            })
        }
    })
    .await
}

/// Asks which team gets the issues of the team being deleted.
fn choose_target(
    ctx: &Ctx,
    client: &LinearClient,
    team: &ResolvedTeam,
    count: usize,
) -> Result<ResolvedTeam> {
    if !ctx.interactive() {
        return Err(Error::new(format!(
            "Team {} has {count} issue(s) to move before it can be deleted",
            team.key
        ))
        .with_hint("Pass --move-issues <team> to choose where they go."));
    }
    ctx.eprint(format!(
        "Team {} ({}) has {count} issue(s). They must move to another team before it is deleted.\n",
        team.key, team.name
    ))?;
    let mut teams = ctx.spin(true, refs::team::fetch_all(client))?;
    teams.retain(|other| other.id != team.id);
    if teams.is_empty() {
        return Err(Error::new("There is no other team to move the issues to"));
    }
    let choices = teams
        .into_iter()
        .map(|team| Choice::new(format!("{} ({})", team.name, team.key), team))
        .collect();
    ctx.prompter()?.select("Move issues to team:", choices)
}

/// Sends the approved move of every issue to `target`. Any failure stops the delete, after
/// reporting which issues did not move.
fn move_issues(
    ctx: &Ctx,
    client: &LinearClient,
    team: &ResolvedTeam,
    target: &ResolvedTeam,
    moves: Vec<(&MoveIssue, Prepared<MoveIssueToTeam>)>,
) -> Result<()> {
    ctx.eprint(format!(
        "Moving {} issue(s) to {}...\n",
        moves.len(),
        target.key
    ))?;
    let results = bulk::run(ctx, moves, |(issue, write)| async move {
        let outcome = match client.mutate(write).await {
            Ok(result) if result.issue_update.success => BulkOutcome::Succeeded,
            Ok(_) => BulkOutcome::failed(&Error::new("Linear did not move the issue")),
            Err(error) => BulkOutcome::failed(&Error::from(error)),
        };
        BulkResult {
            id: issue.identifier.clone(),
            name: None,
            outcome,
        }
    })?;
    let moved = Verb {
        present: "move",
        past: "moved",
    };
    let (summary, failure) = bulk::summary(&results, "issue", moved);
    ctx.print(summary)?;
    let Some(failure) = failure else {
        return Ok(());
    };
    let failed = results.iter().filter(|row| !row.succeeded()).count();
    Err(Error::failed(
        failure,
        format!(
            "{failed} issue(s) could not be moved, so team {} was not deleted",
            team.key
        ),
    )
    .with_hint("Run the command again to retry."))
}
