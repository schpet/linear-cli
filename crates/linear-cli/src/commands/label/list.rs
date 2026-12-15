//! `label list`: a team's labels plus workspace labels, or every label, as a
//! table or JSON.
use crate::cli::label::LabelList;
use crate::client::LinearClient;
use crate::commands::json;
use crate::commands::table::{Cell, Column, Table};
use crate::commands::team_key::configured_team_key;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::label::{
    GetIssueLabels, GetIssueLabelsVariables, IssueLabel, IssueLabelFilter, NullableTeamFilter,
};
use crate::graphql::operations::team::StringComparator;
use crate::graphql::pagination::{self, Page};
use crate::platform::{collation, style};
use crate::refs::{self, team::TeamReference};

const WORKSPACE: &str = "Workspace";

/// Which labels to list.
enum Scope {
    /// Only labels without a team.
    Workspace,
    /// A team's labels plus workspace labels.
    Team(TeamReference),
    All,
}

pub fn run(ctx: &Ctx, args: &LabelList) -> Result<()> {
    list(ctx, args).context("Failed to list labels")
}

fn list(ctx: &Ctx, args: &LabelList) -> Result<()> {
    let scope = if args.workspace_only {
        Scope::Workspace
    } else {
        // --team, then the configured team unless --all-teams.
        let team = match &args.team {
            Some(team) => Some(team.clone()),
            None if args.all_teams => None,
            None => configured_team_key(ctx.options()),
        };
        match team {
            Some(team) => Scope::Team(TeamReference::parse(&team, &ctx.scope()?)?),
            None => Scope::All,
        }
    };
    let client = ctx.client()?;
    let mut labels = ctx.spin(!args.json, async {
        let filter = match &scope {
            Scope::Workspace => Some(workspace_only_filter()),
            Scope::Team(lookup) => {
                let team = refs::team::resolve(client, lookup).await?;
                Some(team_filter(team.key))
            }
            Scope::All => None,
        };
        fetch(client, filter).await
    })?;
    if args.groups_only {
        labels.retain(|l| l.is_group);
    }
    if let Some(reference) = &args.parent {
        let id = group_id(&labels, reference)?;
        labels.retain(|l| l.parent.as_ref().is_some_and(|p| p.id == id));
    }
    labels.sort_by(|left, right| {
        collation::compare(&left.name.to_lowercase(), &right.name.to_lowercase())
    });
    args.limit.apply(&mut labels);
    if args.json {
        ctx.print(json::render(&labels))
    } else if labels.is_empty() {
        ctx.print("No labels found.\n")
    } else {
        ctx.print(render_text(&labels).render_for(ctx))
    }
}

/// Resolve against all pages in the selected scope before applying --limit.
fn group_id(labels: &[IssueLabel], reference: &str) -> Result<cynic::Id> {
    let by_id = refs::is_linear_uuid(reference);
    let name = reference.to_lowercase();
    let mut groups = labels.iter().filter(|label| {
        label.is_group
            && if by_id {
                label.id.inner().eq_ignore_ascii_case(reference)
            } else {
                label.name.to_lowercase() == name
            }
    });
    let group = groups.next().ok_or_else(|| {
        Error::not_found("Label group", reference).with_hint(
            "Run `linear label list --groups-only --all-teams` to check the name and scope.",
        )
    })?;
    if groups.next().is_some() {
        return Err(Error::invalid(format!("Multiple groups named {reference}"))
            .with_hint("Pass the group UUID to --parent."));
    }
    Ok(group.id.clone())
}

/// The labels an issue in the team with `key` can carry: the team's own and
/// the workspace's, as `label list --team` shows them.
pub(crate) async fn for_team(client: &LinearClient, key: String) -> Result<Vec<IssueLabel>> {
    let mut labels = fetch(client, Some(team_filter(key))).await?;
    labels.retain(|label| !label.is_group);
    Ok(labels)
}

/// Every label matching `filter`.
async fn fetch(client: &LinearClient, filter: Option<IssueLabelFilter>) -> Result<Vec<IssueLabel>> {
    pagination::collect(None, |after, first| {
        let variables = GetIssueLabelsVariables {
            filter: filter.clone(),
            first: Some(first),
            after,
        };
        async move {
            let data: GetIssueLabels = client.query(variables).await?;
            Ok(Page {
                nodes: data.issue_labels.nodes,
                page_info: data.issue_labels.page_info,
            })
        }
    })
    .await
}

fn workspace_only_filter() -> IssueLabelFilter {
    IssueLabelFilter {
        team: Some(NullableTeamFilter {
            null: Some(true),
            ..NullableTeamFilter::default()
        }),
        ..IssueLabelFilter::default()
    }
}

/// A team's labels plus workspace labels, keyed by the team's key.
fn team_filter(key: String) -> IssueLabelFilter {
    IssueLabelFilter {
        or: Some(vec![
            IssueLabelFilter {
                team: Some(NullableTeamFilter {
                    key: Some(StringComparator {
                        eq: Some(key),
                        ..StringComparator::default()
                    }),
                    ..NullableTeamFilter::default()
                }),
                ..IssueLabelFilter::default()
            },
            workspace_only_filter(),
        ]),
        ..IssueLabelFilter::default()
    }
}

fn team_display(label: &IssueLabel) -> &str {
    label
        .team
        .as_ref()
        .map(|team| team.key.as_str())
        .filter(|key| !key.is_empty())
        .unwrap_or(WORKSPACE)
}

fn render_text(labels: &[IssueLabel]) -> Table {
    let mut table = Table::new([
        Column::fixed("ID"),
        Column::flexible("NAME"),
        Column::flexible("GROUP"),
        Column::fixed("COLOR").droppable(1),
        Column::fixed("TEAM").droppable(2),
    ]);
    for label in labels {
        let hex = label.color.clone();
        table.row([
            Cell::from(label.id.inner()),
            Cell::from(label.name.as_str()),
            Cell::from(if label.is_group {
                format!("[{}]", super::mode(label))
            } else {
                label
                    .parent
                    .as_ref()
                    .map_or_else(String::new, |p| p.name.clone())
            }),
            Cell::styled(label.color.as_str(), move |text, on| {
                style::rgb(text, &hex, on)
            }),
            Cell::from(team_display(label)),
        ]);
    }
    table
}
