//! Issue attachments: list, details, update and delete. Creating one is in
//! [`super::upload`] (files) and [`super::issue`] (links).

use serde::Serialize;

use super::common::{DeletePayload, IdVariablesFields};
use crate::graphql::edit::Edit;
use crate::graphql::pagination::PageInfo;
use crate::graphql::scalars::{DateTime, JsonObject};
use crate::graphql::schema;

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct ListIssueAttachmentsVariables {
    pub id: String,
    pub first: i32,
    pub after: Option<String>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "ListIssueAttachmentsVariables"
)]
pub struct ListIssueAttachments {
    #[arguments(id: $id)]
    pub issue: Option<IssueWithAttachments>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Issue",
    variables = "ListIssueAttachmentsVariables"
)]
pub struct IssueWithAttachments {
    #[arguments(first: $first, after: $after)]
    pub attachments: AttachmentConnection,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "AttachmentConnection")]
pub struct AttachmentConnection {
    pub nodes: Vec<ListedAttachment>,
    pub page_info: PageInfo,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Attachment")]
#[serde(rename_all = "camelCase")]
pub struct ListedAttachment {
    pub id: cynic::Id,
    pub title: String,
    pub subtitle: Option<String>,
    pub url: String,
    pub source_type: Option<String>,
    pub metadata: JsonObject,
    pub creator: Option<AttachmentCreator>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "User")]
#[serde(rename_all = "camelCase")]
pub struct AttachmentCreator {
    pub id: cynic::Id,
    pub name: String,
    pub display_name: String,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetAttachment {
    #[arguments(id: $id)]
    pub attachment: Option<AttachmentDetails>,
}

/// What names an attachment before it is changed or deleted.
#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Attachment")]
pub struct AttachmentDetails {
    pub title: String,
    pub issue: AttachmentIssue,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Issue")]
pub struct AttachmentIssue {
    pub identifier: String,
}

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct UpdateAttachmentVariables {
    pub id: String,
    pub input: AttachmentUpdateInput,
}

/// Linear requires `title` on every update, so it is sent even when only
/// the subtitle changes.
#[derive(
    cynic::InputObject, schemars::JsonSchema, serde::Deserialize, Clone, Debug, PartialEq, Eq,
)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[cynic(schema = "linear", graphql_type = "AttachmentUpdateInput")]
#[schemars(
    rename_all = "camelCase",
    description = "The fields the command proposes to change on the attachment. `title` is always sent, the current one when it is not changed; a null `subtitle` removes it."
)]
pub struct AttachmentUpdateInput {
    pub title: String,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub subtitle: Edit<String>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "UpdateAttachmentVariables"
)]
pub struct UpdateAttachment {
    #[arguments(id: $id, input: $input)]
    pub attachment_update: UpdateAttachmentPayload,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "AttachmentPayload")]
pub struct UpdateAttachmentPayload {
    pub success: bool,
    pub attachment: UpdatedAttachment,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Attachment")]
pub struct UpdatedAttachment {
    pub title: String,
    pub url: String,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "IdVariables"
)]
pub struct DeleteAttachment {
    #[arguments(id: $id)]
    pub attachment_delete: DeletePayload,
}
