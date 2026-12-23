//! Release notes, and the release pipelines they belong to.

use serde::Serialize;

use super::common::{DeletePayload, IdVariablesFields};
use super::initiative::IDComparator;
use super::release::ReleasePipelineFilter;
use crate::graphql::pagination::PageInfo;
use crate::graphql::scalars::DateTime;
use crate::graphql::schema;

#[derive(cynic::QueryVariables, Clone, Debug)]
pub struct ListReleaseNotesVariables {
    pub filter: Option<ReleaseNoteFilter>,
    pub first: i32,
    pub after: Option<String>,
}

#[derive(cynic::InputObject, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleaseNoteFilter")]
pub struct ReleaseNoteFilter {
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<ReleasePipelineFilter>,
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub release: Option<ReleaseNoteReleaseFilter>,
}

#[derive(cynic::InputObject, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleaseFilter")]
pub struct ReleaseNoteReleaseFilter {
    pub id: IDComparator,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "ListReleaseNotesVariables"
)]
pub struct ListReleaseNotes {
    #[arguments(filter: $filter, first: $first, after: $after)]
    pub release_notes: ReleaseNoteConnection,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleaseNoteConnection")]
pub struct ReleaseNoteConnection {
    pub nodes: Vec<ListedReleaseNote>,
    pub page_info: PageInfo,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleaseNote")]
#[serde(rename_all = "camelCase")]
pub struct ListedReleaseNote {
    pub id: cynic::Id,
    pub slug_id: String,
    pub title: Option<String>,
    pub url: String,
    pub release_count: i32,
    pub first_release: Option<NotedRelease>,
    pub last_release: Option<NotedRelease>,
    pub generation_status: Option<ReleaseNoteGenerationStatus>,
    pub pipeline: PipelineRef,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

/// How far Linear has come writing the text itself; none when a person did.
#[derive(cynic::Enum, Clone, Debug, PartialEq, Eq)]
#[cynic(schema = "linear", rename_all = "camelCase")]
pub enum ReleaseNoteGenerationStatus {
    Completed,
    Pending,
    #[cynic(fallback)]
    Unknown(String),
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Release")]
pub struct NotedRelease {
    pub id: cynic::Id,
    pub name: String,
    pub version: Option<String>,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleasePipeline")]
#[serde(rename_all = "camelCase")]
pub struct PipelineRef {
    pub id: cynic::Id,
    pub name: String,
    pub slug_id: String,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetReleaseNote {
    #[arguments(id: $id)]
    pub release_note: Option<ReleaseNoteDetails>,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleaseNote")]
#[serde(rename_all = "camelCase")]
pub struct ReleaseNoteDetails {
    pub id: cynic::Id,
    pub slug_id: String,
    pub title: Option<String>,
    pub url: String,
    pub generation_status: Option<ReleaseNoteGenerationStatus>,
    pub pipeline: PipelineRef,
    pub releases: Vec<NotedRelease>,
    pub document_content: Option<ReleaseNoteContent>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "DocumentContent")]
pub struct ReleaseNoteContent {
    pub content: Option<String>,
}

/// A release note as it is named before a change, and its pipeline.
#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetReleaseNoteTitle {
    #[arguments(id: $id)]
    pub release_note: Option<ReleaseNoteTitle>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleaseNote")]
pub struct ReleaseNoteTitle {
    pub id: cynic::Id,
    pub slug_id: String,
    pub title: Option<String>,
    pub url: String,
    pub generation_status: Option<ReleaseNoteGenerationStatus>,
    pub pipeline: PipelineRef,
}

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct CreateReleaseNoteVariables {
    pub input: ReleaseNoteCreateInput,
}

#[derive(
    cynic::InputObject, schemars::JsonSchema, serde::Deserialize, Clone, Debug, PartialEq, Eq,
)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[cynic(schema = "linear", graphql_type = "ReleaseNoteCreateInput")]
#[schemars(
    rename_all = "camelCase",
    description = "The release note the command proposes to create, with its Markdown `content` when the command sends one. It covers either `releaseIds` or every release from `rangeFromReleaseId` to `rangeToReleaseId`. IDs are Linear UUIDs."
)]
pub struct ReleaseNoteCreateInput {
    pub pipeline_id: String,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[schemars(with = "Vec<String>", skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub release_ids: Option<Vec<String>>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub range_from_release_id: Option<String>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub range_to_release_id: Option<String>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "CreateReleaseNoteVariables"
)]
pub struct CreateReleaseNote {
    #[arguments(input: $input)]
    pub release_note_create: ReleaseNotePayload,
}

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct UpdateReleaseNoteVariables {
    pub id: String,
    pub input: ReleaseNoteUpdateInput,
}

#[derive(
    cynic::InputObject, schemars::JsonSchema, serde::Deserialize, Clone, Debug, PartialEq, Eq,
)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[cynic(schema = "linear", graphql_type = "ReleaseNoteUpdateInput")]
#[schemars(
    rename_all = "camelCase",
    description = "The fields the command proposes to change on the release note. `content` is Markdown and replaces the text; `releaseIds`, or `rangeFromReleaseId` with `rangeToReleaseId`, replaces the releases it covers."
)]
pub struct ReleaseNoteUpdateInput {
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[schemars(with = "Vec<String>", skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub release_ids: Option<Vec<String>>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub range_from_release_id: Option<String>,
    #[schemars(skip_serializing_if = "Option::is_none")]
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub range_to_release_id: Option<String>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "UpdateReleaseNoteVariables"
)]
pub struct UpdateReleaseNote {
    #[arguments(id: $id, input: $input)]
    pub release_note_update: ReleaseNotePayload,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleaseNotePayload")]
pub struct ReleaseNotePayload {
    pub success: bool,
    pub release_note: ReleaseNoteTitle,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "IdVariables"
)]
pub struct DeleteReleaseNote {
    #[arguments(id: $id)]
    pub release_note_delete: DeletePayload,
}

#[derive(cynic::QueryVariables, Clone, Debug)]
pub struct ListReleasePipelinesVariables {
    pub first: i32,
    pub after: Option<String>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "ListReleasePipelinesVariables"
)]
pub struct ListReleasePipelines {
    #[arguments(first: $first, after: $after)]
    pub release_pipelines: ReleasePipelineConnection,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleasePipelineConnection")]
pub struct ReleasePipelineConnection {
    pub nodes: Vec<PipelineRef>,
    pub page_info: PageInfo,
}
