//! Issue lookups and mutations: create, update, archive, delete, relations, links and state changes.

use serde::Serialize;

use super::common::DeletePayload;
use super::common::IdVariablesFields;
use super::project::ProjectFilter;
use super::team::TeamKey;
use super::team::TeamRef;
use crate::graphql::edit::Edit;
use crate::graphql::pagination::PageInfo;
use crate::graphql::scalars::DateTime;
use crate::graphql::scalars::Json;
use crate::graphql::scalars::TimelessDate;
use crate::graphql::schema;

/// What archive and delete confirm and report.
#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetIssueSummary {
    #[arguments(id: $id)]
    pub issue: Option<IssueSummary>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct IssueSummary {
    pub identifier: String,
    pub title: String,
    pub trashed: Option<bool>,
    pub archived_at: Option<DateTime>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "IdVariables"
)]
pub struct ArchiveIssue {
    #[arguments(id: $id)]
    pub issue_archive: SuccessPayload,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "IdVariables"
)]
pub struct DeleteIssue {
    #[arguments(id: $id)]
    pub issue_delete: SuccessPayload,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "IdVariables"
)]
pub struct UnarchiveIssue {
    #[arguments(id: $id)]
    pub issue_unarchive: SuccessPayload,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "IssueArchivePayload")]
pub struct SuccessPayload {
    pub success: bool,
}

#[derive(
    cynic::InputObject,
    schemars::JsonSchema,
    serde::Deserialize,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[cynic(schema = "linear", graphql_type = "IssueCreateInput")]
#[schemars(
    rename_all = "camelCase",
    deny_unknown_fields,
    description = "The issue the command proposes to create. A field the command does not set is omitted, so Linear's default applies. `teamId`, `labelIds` and every other reference are Linear UUIDs."
)]
pub struct IssueCreateInput {
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub title: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub assignee_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub delegate_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub due_date: Edit<TimelessDate>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub parent_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub priority: Edit<i32>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub estimate: Edit<i32>,
    #[schemars(with = "Vec<String>", skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub label_ids: Option<Vec<String>>,
    pub team_id: String,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub project_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub project_milestone_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub cycle_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub state_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub template_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub use_default_template: Edit<bool>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub description: Edit<String>,
}

#[derive(cynic::QueryVariables, Clone, Debug)]
pub struct CreateIssueVariables {
    pub input: IssueCreateInput,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "CreateIssueVariables"
)]
pub struct CreateIssue {
    #[arguments(input:$input)]
    pub issue_create: CreatePayload,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "IssuePayload")]
pub struct CreatePayload {
    pub success: bool,
    pub issue: Option<CreatedIssue>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct CreatedIssue {
    pub identifier: String,
    pub title: String,
    pub url: String,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetIssueDetails {
    #[arguments(id: $id)]
    pub issue: IssueDetails,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct IssueDetails {
    pub trashed: Option<bool>,
    pub archived_at: Option<DateTime>,
    pub title: String,
    pub url: String,
    pub description: Option<String>,
}

/// What moving an issue to another status needs: where it is now, and what
/// a branch or change for it is named after.
#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetIssueTransitionDetails {
    #[arguments(id: $id)]
    pub issue: IssueTransitionDetails,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct IssueTransitionDetails {
    pub trashed: Option<bool>,
    pub archived_at: Option<DateTime>,
    pub identifier: String,
    pub title: String,
    pub url: String,
    pub description: Option<String>,
    pub branch_name: String,
    pub team: TeamKey,
    pub state: CurrentState,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "WorkflowState")]
pub struct CurrentState {
    pub name: String,
    #[cynic(rename = "type")]
    #[serde(rename = "type")]
    pub state_type: String,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetIssueId {
    #[arguments(id: $id)]
    pub issue: IssueId,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct IssueId {
    pub id: cynic::Id,
}

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct LinkVariables {
    pub issue_id: String,
    pub url: String,
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "LinkVariables"
)]
pub struct AttachmentLinkURL {
    #[arguments(issueId: $issue_id, url: $url, title: $title)]
    #[cynic(rename = "attachmentLinkURL")]
    pub attachment_link_url: LinkedPayload,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "AttachmentPayload")]
pub struct LinkedPayload {
    pub success: bool,
    pub attachment: LinkedAttachment,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "Attachment")]
pub struct LinkedAttachment {
    pub id: cynic::Id,
    pub title: String,
    pub url: String,
}

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct RelationsVariables {
    pub issue_id: String,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "RelationsVariables"
)]
pub struct ListIssueRelations {
    #[arguments(id: $issue_id)]
    pub issue: ListedIssue,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct ListedIssue {
    pub trashed: Option<bool>,
    pub archived_at: Option<DateTime>,
    pub id: cynic::Id,
    pub identifier: String,
    pub title: String,
    pub url: String,
    #[arguments(first: 100)]
    pub relations: Outgoing,
    #[arguments(first: 100)]
    pub inverse_relations: Incoming,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "IssueRelationConnection")]
pub struct Outgoing {
    pub nodes: Vec<OutgoingRelation>,
    pub page_info: PageInfo,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "IssueRelation")]
pub struct OutgoingRelation {
    pub id: cynic::Id,
    #[cynic(rename = "type")]
    pub relation_type: String,
    pub related_issue: DisplayIssue,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "IssueRelationConnection")]
pub struct Incoming {
    pub nodes: Vec<IncomingRelation>,
    pub page_info: PageInfo,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "IssueRelation")]
pub struct IncomingRelation {
    pub id: cynic::Id,
    #[cynic(rename = "type")]
    pub relation_type: String,
    pub issue: DisplayIssue,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct DisplayIssue {
    pub trashed: Option<bool>,
    pub archived_at: Option<DateTime>,
    pub identifier: String,
    pub title: String,
    pub url: String,
}

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct RelationsPageVariables {
    pub issue_id: String,
    pub first: i32,
    pub after: Option<String>,
}

/// A later page of the outgoing relations `issue relation list` shows.
#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "RelationsPageVariables"
)]
pub struct GetOutgoingRelationsPage {
    #[arguments(id: $issue_id)]
    pub issue: OutgoingRelationsPage,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Issue",
    variables = "RelationsPageVariables"
)]
pub struct OutgoingRelationsPage {
    #[arguments(first: $first, after: $after)]
    pub relations: Outgoing,
}

/// A later page of the incoming relations `issue relation list` shows.
#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "RelationsPageVariables"
)]
pub struct GetIncomingRelationsPage {
    #[arguments(id: $issue_id)]
    pub issue: IncomingRelationsPage,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Issue",
    variables = "RelationsPageVariables"
)]
pub struct IncomingRelationsPage {
    #[arguments(first: $first, after: $after)]
    pub inverse_relations: Incoming,
}

/// A page of an issue's outgoing relations.
#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "RelationsPageVariables"
)]
pub struct FindIssueRelation {
    #[arguments(id: $issue_id)]
    pub issue: FindIssue,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Issue",
    variables = "RelationsPageVariables"
)]
pub struct FindIssue {
    #[arguments(first: $first, after: $after)]
    pub relations: FoundRelations,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "IssueRelationConnection")]
pub struct FoundRelations {
    pub nodes: Vec<FoundRelation>,
    pub page_info: PageInfo,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "IssueRelation")]
pub struct FoundRelation {
    pub id: cynic::Id,
    #[cynic(rename = "type")]
    pub relation_type: String,
    pub related_issue: IssueId,
}

#[derive(cynic::Enum, Clone, Copy, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "IssueRelationType",
    rename_all = "lowercase"
)]
pub enum ApiRelationType {
    Blocks,
    Duplicate,
    Related,
    Similar,
}

crate::graphql::scalars::open_enum_schema!(
    ApiRelationType,
    "`blocks`, `duplicate`, `related`, `similar`"
);

impl ApiRelationType {
    pub fn spelling(self) -> &'static str {
        match self {
            Self::Blocks => "blocks",
            Self::Duplicate => "duplicate",
            Self::Related => "related",
            Self::Similar => "similar",
        }
    }
}

#[derive(cynic::InputObject, schemars::JsonSchema, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "IssueRelationCreateInput")]
#[schemars(
    rename_all = "camelCase",
    description = "The relation the command proposes: `issueId` relates to `relatedIssueId` as `type`, both as Linear UUIDs."
)]
pub struct RelationInput {
    pub issue_id: String,
    pub related_issue_id: String,
    #[schemars(rename = "type")]
    #[cynic(rename = "type")]
    pub relation_type: ApiRelationType,
}

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct CreateVariables {
    pub input: RelationInput,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "CreateVariables"
)]
pub struct CreateIssueRelation {
    #[arguments(input: $input)]
    pub issue_relation_create: CreatedPayload,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "IssueRelationPayload")]
pub struct CreatedPayload {
    pub success: bool,
}

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct DeleteVariables {
    pub id: String,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "DeleteVariables"
)]
pub struct DeleteIssueRelation {
    #[arguments(id: $id)]
    pub issue_relation_delete: DeletePayload,
}

/// An update that only moves an issue's status, as `issue start`,
/// `complete` and `cancel` send it: the update the hooks approved, with
/// only the status it left the issue in selected.
#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "UpdateIssueVariables"
)]
pub struct UpdateIssueState {
    #[arguments(id: $id, input: $input)]
    pub issue_update: StateResult,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "IssuePayload")]
pub struct StateResult {
    pub success: bool,
    pub issue: Option<MovedIssue>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct MovedIssue {
    pub state: MovedState,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "WorkflowState")]
pub struct MovedState {
    pub name: String,
}

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct UpdateIssueVariables {
    pub id: String,
    pub input: IssueUpdateInput,
}

/// The `IssueUpdateInput` fields `issue update` can send, plus `trashed`.
///
/// Only provided fields are sent. Nullable scalar fields use [`Edit<T>`] so a
/// clear sends an explicit `null`; list fields use `Option<Vec<T>>` (omit or
/// set), because Cynic's derive check cannot accept `Edit<Vec<T>>`.
///
/// `trashed` is documented by Linear as "true to trash, or null to restore",
/// so `Edit::Clear` is a meaningful restore, not an absence of intent.
#[derive(
    cynic::InputObject,
    schemars::JsonSchema,
    serde::Deserialize,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[cynic(schema = "linear", graphql_type = "IssueUpdateInput")]
#[schemars(
    rename_all = "camelCase",
    deny_unknown_fields,
    description = "The changes the command proposes. A field it leaves alone is omitted, and a field it clears is null. `labelIds` replaces the labels, while `addedLabelIds` and `removedLabelIds` change them. References such as `teamId`, `stateId` and the label lists are Linear UUIDs."
)]
pub struct IssueUpdateInput {
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub title: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub assignee_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub delegate_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub due_date: Edit<TimelessDate>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub parent_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub priority: Edit<i32>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub estimate: Edit<i32>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub description: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub description_data: Edit<Json>,
    #[schemars(with = "Vec<String>", skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub label_ids: Option<Vec<String>>,
    #[schemars(with = "Vec<String>", skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub added_label_ids: Option<Vec<String>>,
    #[schemars(with = "Vec<String>", skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub removed_label_ids: Option<Vec<String>>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub team_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub project_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub project_milestone_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub cycle_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub state_id: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub trashed: Edit<bool>,
    // Not sent by any command yet; an `Edit<Enum>` field.
    #[schemars(
        skip_serializing_if = "Edit::is_unchanged",
        description = "Which days count toward the issue's SLA: currently `all` (all days) or `onlyBusinessDays`"
    )]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub sla_type: Edit<SlaDayCountType>,
}

// Wire spellings are `all`/`onlyBusinessDays`.
#[derive(cynic::Enum, Clone, Copy, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "SLADayCountType",
    rename_all = "camelCase"
)]
pub enum SlaDayCountType {
    All,
    OnlyBusinessDays,
}

// A plain string in the hook schema, its current values listed in the
// field's description: an enum would make a hook that validates its stdin
// fail when Linear adds a value.
impl schemars::JsonSchema for SlaDayCountType {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "SlaDayCountType".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "string" })
    }

    fn inline_schema() -> bool {
        true
    }
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "UpdateIssueVariables"
)]
#[serde(rename_all = "camelCase")]
pub struct UpdateIssue {
    #[arguments(id: $id, input: $input)]
    pub issue_update: IssuePayload,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear")]
pub struct IssuePayload {
    pub success: bool,
    pub issue: Option<UpdatedIssue>,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct UpdatedIssue {
    pub id: cynic::Id,
    pub identifier: String,
    pub url: String,
    pub title: String,
}

#[cfg(test)]
mod tests {
    use cynic::MutationBuilder;
    use serde_json::{Value, json, to_string, to_value};

    use super::{IssueUpdateInput, SlaDayCountType, UpdateIssue, UpdateIssueVariables};
    use crate::graphql::edit::Edit;
    use crate::graphql::scalars::{Json, TimelessDate};

    fn variables(input: IssueUpdateInput) -> UpdateIssueVariables {
        UpdateIssue::build(UpdateIssueVariables {
            id: "issue-1".to_owned(),
            input,
        })
        .variables
    }

    fn value(input: IssueUpdateInput) -> Value {
        to_value(variables(input)).expect("variables serialize")
    }

    #[test]
    fn only_edited_fields_are_sent() {
        assert_eq!(
            value(IssueUpdateInput::default()),
            json!({"id": "issue-1", "input": {}})
        );
        assert_eq!(
            to_string(&variables(IssueUpdateInput {
                title: Edit::Set("x".to_owned()),
                ..IssueUpdateInput::default()
            }))
            .expect("variables serialize"),
            r#"{"id":"issue-1","input":{"title":"x"}}"#
        );
    }

    #[test]
    fn clear_sends_an_explicit_null_for_each_cleared_field() {
        let variables = value(IssueUpdateInput {
            assignee_id: Edit::Clear,
            delegate_id: Edit::Clear,
            due_date: Edit::Clear,
            parent_id: Edit::Clear,
            estimate: Edit::Clear,
            project_id: Edit::Clear,
            project_milestone_id: Edit::Clear,
            cycle_id: Edit::Clear,
            // Linear restores a trashed issue when `trashed` is null.
            trashed: Edit::Clear,
            sla_type: Edit::Clear,
            ..IssueUpdateInput::default()
        });
        assert_eq!(
            variables,
            json!({
                "id": "issue-1",
                "input": {
                    "assigneeId": null,
                    "delegateId": null,
                    "dueDate": null,
                    "parentId": null,
                    "estimate": null,
                    "projectId": null,
                    "projectMilestoneId": null,
                    "cycleId": null,
                    "trashed": null,
                    "slaType": null
                }
            })
        );
    }

    #[test]
    fn falsy_values_are_sent_not_omitted() {
        assert_eq!(
            value(IssueUpdateInput {
                title: Edit::Set(String::new()),
                estimate: Edit::Set(0),
                priority: Edit::Set(0),
                trashed: Edit::Set(false),
                label_ids: Some(Vec::new()),
                description: Edit::Set(String::new()),
                ..IssueUpdateInput::default()
            }),
            json!({
                "id": "issue-1",
                "input": {
                    "title": "",
                    "priority": 0,
                    "estimate": 0,
                    "description": "",
                    "labelIds": [],
                    "trashed": false
                }
            })
        );
    }

    #[test]
    fn scalars_lists_and_enums_keep_their_wire_form() {
        let variables = value(IssueUpdateInput {
            due_date: Edit::Set(TimelessDate(
                chrono::NaiveDate::from_ymd_opt(2026, 9, 30).expect("valid date"),
            )),
            description_data: Edit::Set(Json(r#"{"type":"doc"}"#.to_owned())),
            added_label_ids: Some(vec!["l1".to_owned(), "l2".to_owned()]),
            removed_label_ids: Some(vec![]),
            team_id: Edit::Set("team-1".to_owned()),
            state_id: Edit::Set("state-1".to_owned()),
            sla_type: Edit::Set(SlaDayCountType::OnlyBusinessDays),
            ..IssueUpdateInput::default()
        });
        // `JSON` is stringified: the value is a JSON string, not an embedded object.
        assert_eq!(
            variables,
            json!({
                "id": "issue-1",
                "input": {
                    "dueDate": "2026-09-30",
                    "descriptionData": "{\"type\":\"doc\"}",
                    "addedLabelIds": ["l1", "l2"],
                    "removedLabelIds": [],
                    "teamId": "team-1",
                    "stateId": "state-1",
                    "slaType": "onlyBusinessDays"
                }
            })
        );
    }
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query")]
pub struct GetUserSettings {
    pub user_settings: UserSettings,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear")]
pub struct UserSettings {
    pub auto_assign_to_self: bool,
}

#[derive(cynic::QueryVariables, Clone, Debug)]
pub struct LabelVariables {
    pub name: String,
    pub team_key: String,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "LabelVariables"
)]
pub struct GetIssueLabelIdByNameForTeam {
    #[arguments(filter:{isGroup:{eq:false},name:{eqIgnoreCase:$name},or:[{team:{key:{eq:$team_key}}},{team:{null:true}}]})]
    pub issue_labels: LookupLabelConnection,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "LabelVariables"
)]
pub struct GetIssueLabelIdOptionsByNameForTeam {
    #[arguments(filter:{isGroup:{eq:false},name:{containsIgnoreCase:$name},or:[{team:{key:{eq:$team_key}}},{team:{null:true}}]})]
    pub issue_labels: LookupLabelConnection,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "IssueLabelConnection")]
pub struct LookupLabelConnection {
    pub nodes: Vec<LookupLabel>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "IssueLabel")]
pub struct LookupLabel {
    pub id: cynic::Id,
    pub name: String,
}

#[derive(cynic::QueryVariables, Clone, Debug)]
pub struct ProjectsVariables {
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub filter: Option<ProjectFilter>,
    pub first: i32,
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "ProjectsVariables"
)]
pub struct GetProjectsForTeam {
    #[arguments(filter: $filter, first: $first, after: $after)]
    pub projects: ProjectsPage,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ProjectConnection")]
pub struct ProjectsPage {
    pub nodes: Vec<super::project::ProjectChoice>,
    pub page_info: PageInfo,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetParentIssueData {
    #[arguments(id:$id)]
    pub issue: Option<ParentIssue>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct ParentIssue {
    pub title: String,
    pub identifier: String,
    pub project: Option<ProjectId>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Project")]
pub struct ProjectId {
    pub id: cynic::Id,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetIssueProjectId {
    #[arguments(id:$id)]
    pub issue: Option<IssueProject>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct IssueProject {
    pub project: Option<ProjectId>,
}

#[derive(cynic::QueryVariables, Clone, Debug)]
pub struct TeamSubstring {
    pub team: String,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "TeamSubstring")]
pub struct GetTeamIdOptionsByKey {
    #[arguments(filter:{key:{containsIgnoreCase:$team}})]
    pub teams: TeamNames,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "TeamConnection")]
pub struct TeamNames {
    pub nodes: Vec<TeamRef>,
}

/// Lifecycle lookup used only to explain a rejected issue write.
#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetIssueLifecycle {
    #[arguments(id: $id)]
    pub issue: Option<IssueLifecycle>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct IssueLifecycle {
    pub identifier: String,
    pub trashed: Option<bool>,
    pub archived_at: Option<DateTime>,
}
