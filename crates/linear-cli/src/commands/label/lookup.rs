//! Resolve label names in the scope of the operation.
use crate::client::LinearClient;
use crate::commands::team_key::configured_team_key;
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::label::{
    GetLabelById, GetLabelByName, IssueLabel, LabelNameVariables,
};
use crate::graphql::pagination::{self, Page};
use crate::platform::prompt::Choice;
use crate::refs::{self, is_linear_uuid, reject_linear_url, team::TeamReference};

pub(super) fn target(ctx: &Ctx, reference: &str, team: Option<&str>) -> Result<IssueLabel> {
    reject_linear_url(reference, "a label name or UUID")?;
    let by_id = is_linear_uuid(reference);
    // A name is looked up in --team (or the configured team) and the workspace.
    let team = match team {
        Some(team) => Some(team.to_owned()),
        None if by_id => None,
        None => configured_team_key(ctx.options()),
    };
    let team = team
        .map(|team| TeamReference::parse(&team, &ctx.scope()?))
        .transpose()?;
    let client = ctx.client()?;
    let (labels, team_key) = ctx.spin(true, async {
        if by_id {
            return Ok::<_, Error>((vec![by_uuid(client, reference).await?], None));
        }
        let team_key = match &team {
            Some(lookup) => Some(refs::team::resolve(client, lookup).await?.key),
            None => None,
        };
        let labels = by_name(client, reference).await?;
        Ok((scoped(labels, team_key.as_deref()), team_key))
    })?;
    match labels.as_slice() {
        [] => {
            let error = Error::not_found("Label", reference);
            Err(match team_key {
                Some(key) => error.with_hint(format!("Searched in team {key} and the workspace.")),
                None => error,
            })
        }
        [label] => Ok(label.clone()),
        _ => choose(ctx, reference, &labels),
    }
}

// A label and its parent must have exactly the same scope. In particular,
// a team label cannot use the workspace fallback of a target lookup.
pub(super) fn parent(ctx: &Ctx, reference: &str, team: Option<&str>) -> Result<IssueLabel> {
    reject_linear_url(reference, "a group name or UUID")?;
    let client = ctx.client()?;
    let mut labels = ctx.spin(true, async {
        if is_linear_uuid(reference) {
            Ok(vec![by_uuid(client, reference).await?])
        } else {
            by_name(client, reference).await
        }
    })?;
    labels.retain(|l| l.team.as_ref().map(|t| t.key.as_str()) == team);
    if labels.is_empty() {
        let scope = team.unwrap_or("the workspace");
        return Err(Error::invalid(format!("No matching parent {reference} in {scope}"))
            .with_hint("Check --team. The label and group must belong to the same team or both be workspace labels."));
    }
    labels.retain(|l| l.is_group);
    match labels.as_slice() {
        [] => Err(Error::invalid(format!("{reference} is not a label group"))
            .with_hint("Use `linear label list --groups-only` to find a group.")),
        [label] => Ok(label.clone()),
        _ => choose(ctx, reference, &labels),
    }
}

async fn by_uuid(client: &LinearClient, id: &str) -> Result<IssueLabel> {
    match client
        .query::<GetLabelById, _>(IdVariables { id: id.to_owned() })
        .await
    {
        Ok(data) => Ok(data.issue_label),
        Err(failure) => Err(failure.or_not_found("Label", id)),
    }
}

/// Labels whose name matches, ignoring case, in server order.
pub(crate) async fn by_name(client: &LinearClient, name: &str) -> Result<Vec<IssueLabel>> {
    pagination::collect(None, |after, first| async move {
        let data: GetLabelByName = client
            .query(LabelNameVariables {
                name: name.to_owned(),
                after,
                first,
            })
            .await?;
        Ok(Page {
            nodes: data.issue_labels.nodes,
            page_info: data.issue_labels.page_info,
        })
    })
    .await
}

/// With a team, its labels win; workspace labels are the fallback.
fn scoped(labels: Vec<IssueLabel>, team_key: Option<&str>) -> Vec<IssueLabel> {
    let Some(key) = team_key else {
        return labels;
    };
    let (team, rest): (Vec<IssueLabel>, Vec<IssueLabel>) = labels
        .into_iter()
        .partition(|label| label.team.as_ref().is_some_and(|team| team.key == key));
    if team.is_empty() {
        rest.into_iter()
            .filter(|label| label.team.is_none())
            .collect()
    } else {
        team
    }
}

/// Asks which of several same-named labels to use.
fn choose(ctx: &Ctx, name: &str, labels: &[IssueLabel]) -> Result<IssueLabel> {
    if !ctx.interactive() {
        return Err(
            Error::new(format!("Multiple labels named \"{name}\" found"))
                .with_hint("Pass --team to pick one, or use its UUID."),
        );
    }
    let choices = labels
        .iter()
        .map(|label| Choice::new(format!("{} - {}", display(label), label.color), label))
        .collect();
    ctx.eprint(format!("Several labels are named \"{name}\".\n"))?;
    let label = ctx.prompter()?.select("Label:", choices)?;
    Ok(label.clone())
}

pub(super) fn display(label: &IssueLabel) -> String {
    let team = label
        .team
        .as_ref()
        .map(|team| team.key.as_str())
        .filter(|key| !key.is_empty())
        .unwrap_or("Workspace");
    format!("{} ({team})", label.name)
}
