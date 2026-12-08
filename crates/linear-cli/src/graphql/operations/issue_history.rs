//! Typed selections for `issue history`: an issue's history records and
//! comments, each oldest first. People, bots and comments have their own
//! fragments here so `issue view --json` keeps its shape.

use serde::Serialize;

use super::issue_read::IssuePageVariablesFields;
use crate::graphql::pagination::PageInfo;
use crate::graphql::scalars::{DateTime, Float, JsonObject, TimelessDate, WholeNumber};
use crate::graphql::schema;

#[derive(cynic::QueryVariables, Clone, Debug)]
pub struct GetIssueHistoryVariables {
    pub id: String,
    pub include_comments: bool,
}

#[derive(cynic::QueryFragment, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "GetIssueHistoryVariables"
)]
pub struct GetIssueHistory {
    #[arguments(id: $id)]
    pub issue: Option<HistoryIssue>,
}

/// The issue with the first page of its history and, when asked for, of its
/// comments.
#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Issue",
    variables = "GetIssueHistoryVariables"
)]
#[serde(rename_all = "camelCase")]
pub struct HistoryIssue {
    pub id: cynic::Id,
    pub identifier: String,
    pub title: String,
    pub url: String,
    pub created_at: DateTime,
    pub creator: Option<HistoryUser>,
    pub external_user_creator: Option<HistoryExternalUser>,
    pub bot_actor: Option<HistoryBot>,
    #[arguments(first: 100, includeArchived: true, orderBy: createdAt)]
    pub history: HistoryRecords,
    #[arguments(first: 100, includeArchived: true, orderBy: createdAt)]
    #[directives(include(if: $include_comments))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments: Option<TimelineComments>,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "IssueHistoryConnection")]
#[serde(transparent)]
pub struct HistoryRecords {
    pub nodes: Vec<HistoryRecord>,
    #[serde(skip)]
    pub page_info: PageInfo,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "CommentConnection")]
#[serde(transparent)]
pub struct TimelineComments {
    pub nodes: Vec<TimelineComment>,
    #[serde(skip)]
    pub page_info: PageInfo,
}

/// One history record. A record can carry several changes at once, such as
/// a status change with the relations it resolved.
#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "IssueHistory")]
#[serde(rename_all = "camelCase")]
pub struct HistoryRecord {
    pub id: cynic::Id,
    pub created_at: DateTime,
    pub updated_at: DateTime,
    pub actor_id: Option<String>,
    pub actor: Option<HistoryUser>,
    pub bot_actor: Option<HistoryBot>,
    pub from_state_id: Option<String>,
    pub to_state_id: Option<String>,
    pub from_state: Option<HistoryState>,
    pub to_state: Option<HistoryState>,
    pub auto_closed: Option<bool>,
    pub from_assignee_id: Option<String>,
    pub to_assignee_id: Option<String>,
    pub from_assignee: Option<HistoryUser>,
    pub to_assignee: Option<HistoryUser>,
    pub from_delegate: Option<HistoryUser>,
    pub to_delegate: Option<HistoryUser>,
    pub from_priority: Option<WholeNumber>,
    pub to_priority: Option<WholeNumber>,
    pub from_estimate: Option<Float>,
    pub to_estimate: Option<Float>,
    pub from_due_date: Option<TimelessDate>,
    pub to_due_date: Option<TimelessDate>,
    pub from_title: Option<String>,
    pub to_title: Option<String>,
    pub added_label_ids: Option<Vec<String>>,
    pub removed_label_ids: Option<Vec<String>>,
    pub added_labels: Option<Vec<HistoryLabel>>,
    pub removed_labels: Option<Vec<HistoryLabel>>,
    pub from_project_id: Option<String>,
    pub to_project_id: Option<String>,
    pub from_project: Option<HistoryProject>,
    pub to_project: Option<HistoryProject>,
    pub from_project_milestone: Option<HistoryMilestone>,
    pub to_project_milestone: Option<HistoryMilestone>,
    pub from_cycle_id: Option<String>,
    pub to_cycle_id: Option<String>,
    pub from_cycle: Option<HistoryCycle>,
    pub to_cycle: Option<HistoryCycle>,
    pub from_parent_id: Option<String>,
    pub to_parent_id: Option<String>,
    pub from_parent: Option<HistoryIssueLink>,
    pub to_parent: Option<HistoryIssueLink>,
    pub from_team_id: Option<String>,
    pub to_team_id: Option<String>,
    pub from_team: Option<HistoryTeam>,
    pub to_team: Option<HistoryTeam>,
    pub relation_changes: Option<Vec<HistoryRelationChange>>,
    pub attachment_id: Option<String>,
    pub attachment: Option<HistoryAttachment>,
    pub updated_description: Option<bool>,
    pub description_updated_by: Option<Vec<HistoryUser>>,
    pub added_to_release_ids: Option<Vec<String>>,
    pub removed_from_release_ids: Option<Vec<String>>,
    pub added_to_releases: Option<Vec<HistoryRelease>>,
    pub removed_from_releases: Option<Vec<HistoryRelease>>,
    pub from_sla_type: Option<String>,
    pub to_sla_type: Option<String>,
    pub from_sla_started_at: Option<DateTime>,
    pub to_sla_started_at: Option<DateTime>,
    pub from_sla_breaches_at: Option<DateTime>,
    pub to_sla_breaches_at: Option<DateTime>,
    pub from_sla_breached: Option<bool>,
    pub to_sla_breached: Option<bool>,
    pub archived: Option<bool>,
    pub auto_archived: Option<bool>,
    pub trashed: Option<bool>,
    pub to_converted_project_id: Option<String>,
    pub to_converted_project: Option<HistoryProject>,
    pub changes: Option<JsonObject>,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "User")]
#[serde(rename_all = "camelCase")]
pub struct HistoryUser {
    pub id: cynic::Id,
    pub name: String,
    pub display_name: String,
    pub url: String,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ActorBot")]
#[serde(rename_all = "camelCase")]
pub struct HistoryBot {
    pub id: Option<cynic::Id>,
    pub name: Option<String>,
    #[cynic(rename = "type")]
    #[serde(rename = "type")]
    pub r#type: String,
    pub sub_type: Option<String>,
    pub user_display_name: Option<String>,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ExternalUser")]
#[serde(rename_all = "camelCase")]
pub struct HistoryExternalUser {
    pub id: cynic::Id,
    pub name: String,
    pub display_name: String,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "WorkflowState")]
pub struct HistoryState {
    pub id: cynic::Id,
    pub name: String,
    #[cynic(rename = "type")]
    #[serde(rename = "type")]
    pub r#type: String,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "IssueLabel")]
pub struct HistoryLabel {
    pub id: cynic::Id,
    pub name: String,
    pub color: String,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Project")]
pub struct HistoryProject {
    pub id: cynic::Id,
    pub name: String,
    pub url: String,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ProjectMilestone")]
pub struct HistoryMilestone {
    pub id: cynic::Id,
    pub name: String,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Cycle")]
pub struct HistoryCycle {
    pub id: cynic::Id,
    pub number: WholeNumber,
    pub name: Option<String>,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct HistoryIssueLink {
    pub id: cynic::Id,
    pub identifier: String,
    pub title: String,
    pub url: String,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Team")]
pub struct HistoryTeam {
    pub id: cynic::Id,
    pub key: String,
    pub name: String,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "IssueRelationHistoryPayload")]
pub struct HistoryRelationChange {
    pub identifier: String,
    #[cynic(rename = "type")]
    #[serde(rename = "type")]
    pub r#type: String,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Attachment")]
#[serde(rename_all = "camelCase")]
pub struct HistoryAttachment {
    pub id: cynic::Id,
    pub title: String,
    pub url: String,
    pub source_type: Option<String>,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Release")]
pub struct HistoryRelease {
    pub id: cynic::Id,
    pub name: String,
    pub url: String,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Comment")]
#[serde(rename_all = "camelCase")]
pub struct TimelineComment {
    pub id: cynic::Id,
    pub body: String,
    pub quoted_text: Option<String>,
    pub created_at: DateTime,
    pub edited_at: Option<DateTime>,
    pub url: String,
    pub user: Option<HistoryUser>,
    pub external_user: Option<HistoryExternalUser>,
    pub bot_actor: Option<HistoryBot>,
    pub parent: Option<TimelineCommentParent>,
    pub resolved_at: Option<DateTime>,
    pub resolving_comment_id: Option<String>,
    pub resolving_user: Option<HistoryUser>,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Comment")]
pub struct TimelineCommentParent {
    pub id: cynic::Id,
}

#[derive(cynic::QueryFragment, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "IssuePageVariables"
)]
pub struct GetIssueHistoryPage {
    #[arguments(id: $id)]
    pub issue: IssueHistoryPage,
}

#[derive(cynic::QueryFragment, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Issue",
    variables = "IssuePageVariables"
)]
pub struct IssueHistoryPage {
    #[arguments(first: $first, after: $after, includeArchived: true, orderBy: createdAt)]
    pub history: HistoryRecords,
}

#[derive(cynic::QueryFragment, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "IssuePageVariables"
)]
pub struct GetIssueHistoryCommentsPage {
    #[arguments(id: $id)]
    pub issue: IssueHistoryCommentsPage,
}

#[derive(cynic::QueryFragment, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Issue",
    variables = "IssuePageVariables"
)]
pub struct IssueHistoryCommentsPage {
    #[arguments(first: $first, after: $after, includeArchived: true, orderBy: createdAt)]
    pub comments: TimelineComments,
}
