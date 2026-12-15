//! Issue label operations: list, create, update and delete.

use serde::Serialize;

use super::common::DeletePayload;
use super::common::IdVariablesFields;
use super::team::StringComparator;
use crate::graphql::edit::Edit;
use crate::graphql::pagination::PageInfo;
use crate::graphql::schema;

/// Variables for [`GetIssueLabels`]. `first` is the document's nullable
/// `Int`; `label list` sends `100`.
#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct GetIssueLabelsVariables {
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub filter: Option<IssueLabelFilter>,
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub first: Option<i32>,
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// The subset of the schema's `IssueLabelFilter` that `label list` sends.
#[derive(cynic::InputObject, Clone, Debug, Default, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "IssueLabelFilter")]
pub struct IssueLabelFilter {
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub or: Option<Vec<IssueLabelFilter>>,
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub team: Option<NullableTeamFilter>,
}

/// The subset of the schema's `NullableTeamFilter` that `label list` sends.
#[derive(cynic::InputObject, Clone, Debug, Default, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "NullableTeamFilter")]
pub struct NullableTeamFilter {
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub key: Option<StringComparator>,
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub null: Option<bool>,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "GetIssueLabelsVariables"
)]
pub struct GetIssueLabels {
    #[arguments(filter: $filter, first: $first, after: $after)]
    pub issue_labels: IssueLabelConnection,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear")]
pub struct IssueLabelConnection {
    pub nodes: Vec<IssueLabel>,
    pub page_info: PageInfo,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear")]
#[serde(rename_all = "camelCase")]
pub struct IssueLabel {
    pub id: cynic::Id,
    pub name: String,
    pub description: Option<String>,
    pub color: String,
    pub team: Option<Team>,
    pub is_group: bool,
    pub group_type: Option<LabelGroupType>,
    pub parent: Option<ParentGroup>,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "IssueLabel")]
#[serde(rename_all = "camelCase")]
pub struct ParentGroup {
    pub id: cynic::Id,
    pub name: String,
    pub group_type: Option<LabelGroupType>,
}

#[derive(cynic::Enum, Clone, Copy, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", rename_all = "camelCase")]
pub enum LabelGroupType {
    SingleSelect,
    MultiSelect,
}

crate::graphql::scalars::open_enum_schema!(LabelGroupType, "`singleSelect`, `multiSelect`");

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct UpdateIssueLabelVariables {
    pub id: String,
    pub input: IssueLabelUpdateInput,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear")]
pub struct Team {
    pub key: String,
    pub name: String,
}

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct CreateIssueLabelVariables {
    pub input: IssueLabelCreateInput,
}

#[derive(
    cynic::InputObject, schemars::JsonSchema, serde::Deserialize, Clone, Debug, PartialEq, Eq,
)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[cynic(schema = "linear", graphql_type = "IssueLabelCreateInput")]
#[schemars(
    rename_all = "camelCase",
    description = "The label the command proposes to create; without `teamId` it is a workspace label."
)]
pub struct IssueLabelCreateInput {
    pub name: String,
    pub color: String,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub team_id: Option<String>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub is_group: Option<bool>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub group_type: Option<LabelGroupType>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

#[derive(
    cynic::InputObject, schemars::JsonSchema, serde::Deserialize, Clone, Debug, PartialEq, Eq,
)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[cynic(schema = "linear")]
#[schemars(rename_all = "camelCase")]
pub struct IssueLabelUpdateInput {
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub group_type: Option<LabelGroupType>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub description: Edit<String>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub parent_id: Edit<String>,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "CreateIssueLabelVariables"
)]
pub struct CreateIssueLabel {
    #[arguments(input: $input)]
    pub issue_label_create: IssueLabelPayload,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "UpdateIssueLabelVariables"
)]
pub struct UpdateIssueLabel {
    #[arguments(id: $id, input: $input)]
    pub issue_label_update: IssueLabelPayload,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear")]
pub struct IssueLabelPayload {
    pub success: bool,
    pub issue_label: IssueLabel,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetLabelById {
    #[arguments(id: $id)]
    pub issue_label: IssueLabel,
}

#[derive(cynic::QueryVariables, Clone, Debug)]
pub struct LabelNameVariables {
    pub name: String,
    pub first: i32,
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "LabelNameVariables"
)]
pub struct GetLabelByName {
    #[arguments(filter: { name: { eqIgnoreCase: $name } }, first: $first, after: $after)]
    pub issue_labels: IssueLabelConnection,
}

#[derive(cynic::QueryFragment, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetGroupChildren {
    #[arguments(id: $id)]
    pub issue_label: Group,
}

#[derive(cynic::QueryFragment, Debug)]
#[cynic(schema = "linear", graphql_type = "IssueLabel")]
pub struct Group {
    #[arguments(first: 1, includeArchived: true)]
    pub children: ChildConnection,
}

#[derive(cynic::QueryFragment, Debug)]
#[cynic(schema = "linear", graphql_type = "IssueLabelConnection")]
pub struct ChildConnection {
    pub nodes: Vec<ChildLabel>,
}

#[derive(cynic::QueryFragment, Debug)]
#[cynic(schema = "linear", graphql_type = "IssueLabel")]
pub struct ChildLabel {
    pub id: cynic::Id,
    pub name: String,
}

#[derive(cynic::QueryFragment, Clone, Debug, PartialEq, Eq)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "IdVariables"
)]
pub struct DeleteIssueLabel {
    #[arguments(id: $id)]
    pub issue_label_delete: DeletePayload,
}
