//! The viewer's inbox: list notifications, and mark, snooze and archive them.

use serde::Serialize;

use super::common::IdVariablesFields;
use crate::graphql::edit::Edit;
use crate::graphql::pagination::PageInfo;
use crate::graphql::scalars::DateTime;
use crate::graphql::schema;

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct ListNotificationsVariables {
    pub first: i32,
    pub after: Option<String>,
    pub include_archived: bool,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "ListNotificationsVariables"
)]
pub struct ListNotifications {
    #[arguments(first: $first, after: $after, includeArchived: $include_archived)]
    pub notifications: NotificationConnection,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "NotificationConnection")]
pub struct NotificationConnection {
    pub nodes: Vec<ListedNotification>,
    pub page_info: PageInfo,
}

/// The fields every kind of notification has. What it is about is in `url`.
#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Notification")]
#[serde(rename_all = "camelCase")]
pub struct ListedNotification {
    pub id: cynic::Id,
    #[cynic(rename = "type")]
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub subtitle: String,
    pub url: String,
    pub inbox_url: String,
    pub actor: Option<NotificationActor>,
    pub read_at: Option<DateTime>,
    pub snoozed_until_at: Option<DateTime>,
    pub archived_at: Option<DateTime>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

#[derive(cynic::QueryFragment, Serialize, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "User")]
#[serde(rename_all = "camelCase")]
pub struct NotificationActor {
    pub id: cynic::Id,
    pub name: String,
    pub display_name: String,
}

#[derive(cynic::QueryVariables, Clone, Debug, PartialEq, Eq)]
pub struct UpdateNotificationVariables {
    pub id: String,
    pub input: NotificationUpdateInput,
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
#[cynic(schema = "linear", graphql_type = "NotificationUpdateInput")]
#[schemars(
    rename_all = "camelCase",
    description = "What the command proposes to change on the notification: when it was read, null to mark it unread, or until when it is snoozed, null to end the snooze."
)]
pub struct NotificationUpdateInput {
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub read_at: Edit<DateTime>,
    #[schemars(skip_serializing_if = "Edit::is_unchanged")]
    #[cynic(skip_serializing_if = "Edit::is_unchanged")]
    #[serde(default)]
    pub snoozed_until_at: Edit<DateTime>,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "UpdateNotificationVariables"
)]
pub struct UpdateNotification {
    #[arguments(id: $id, input: $input)]
    pub notification_update: NotificationPayload,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "NotificationPayload")]
pub struct NotificationPayload {
    pub success: bool,
    pub notification: NotificationTitle,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Notification")]
pub struct NotificationTitle {
    pub title: String,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "IdVariables"
)]
pub struct ArchiveNotification {
    #[arguments(id: $id)]
    pub notification_archive: NotificationArchivePayload,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Mutation",
    variables = "IdVariables"
)]
pub struct UnarchiveNotification {
    #[arguments(id: $id)]
    pub notification_unarchive: NotificationArchivePayload,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "NotificationArchivePayload")]
pub struct NotificationArchivePayload {
    pub success: bool,
    pub entity: Option<NotificationTitle>,
}
