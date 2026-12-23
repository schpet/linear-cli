//! `notification list`: the inbox, newest first, as a table or JSON.
use chrono::{DateTime, Utc};

use crate::cli::notification::NotificationList;
use crate::client::LinearClient;
use crate::commands::json;
use crate::commands::relative_time::ago;
use crate::commands::table::{Cell, Column, Table};
use crate::ctx::Ctx;
use crate::error::{Result, ResultExt};
use crate::graphql::operations::notification::{
    ListNotifications, ListNotificationsVariables, ListedNotification,
};
use crate::graphql::pagination::{self, Page};
use crate::platform::style;

pub fn run(ctx: &Ctx, args: &NotificationList) -> Result<()> {
    list(ctx, args).context("Failed to list notifications")
}

fn list(ctx: &Ctx, args: &NotificationList) -> Result<()> {
    let client = ctx.client()?;
    let notifications = ctx.spin(!args.json, fetch(client, args))?;
    if args.json {
        ctx.print(json::render(&notifications))
    } else if notifications.is_empty() {
        ctx.print(if args.unread {
            "No unread notifications.\n"
        } else {
            "No notifications found.\n"
        })
    } else {
        ctx.print(table(&notifications, Utc::now()).render_for(ctx))
    }
}

async fn fetch(client: &LinearClient, args: &NotificationList) -> Result<Vec<ListedNotification>> {
    pagination::collect(args.limit.max(), |after, first| {
        let variables = ListNotificationsVariables {
            // Linear cannot filter by read state. The unread ones are picked
            // from full pages, since asking only for as many as are still
            // missing would end in one request per notification.
            first: if args.unread {
                i32::try_from(pagination::PAGE_SIZE).expect("a page size fits in i32")
            } else {
                first
            },
            after,
            include_archived: args.include_archived,
        };
        async move {
            let data: ListNotifications = client.query(variables).await?;
            let mut nodes = data.notifications.nodes;
            if args.unread {
                nodes.retain(|notification| notification.read_at.is_none());
            }
            Ok(Page {
                nodes,
                page_info: data.notifications.page_info,
            })
        }
    })
    .await
}

fn status(notification: &ListedNotification, now: DateTime<Utc>) -> &'static str {
    if notification.archived_at.is_some() {
        "archived"
    } else if notification
        .snoozed_until_at
        .is_some_and(|until| until.0 > now)
    {
        "snoozed"
    } else if notification.read_at.is_none() {
        "unread"
    } else {
        "read"
    }
}

fn table(notifications: &[ListedNotification], now: DateTime<Utc>) -> Table {
    let mut table = Table::new([
        Column::fixed("ID"),
        Column::fixed("STATUS"),
        Column::flexible("TITLE"),
        Column::flexible("FROM").droppable(1),
        Column::fixed("RECEIVED").droppable(2),
    ]);
    for notification in notifications {
        let status = status(notification, now);
        table.row([
            Cell::from(notification.id.inner()),
            if status == "unread" {
                Cell::styled(status, style::bold)
            } else {
                Cell::styled(status, style::gray)
            },
            Cell::from(notification.title.as_str()),
            Cell::from(
                notification
                    .actor
                    .as_ref()
                    .map_or("-", |actor| actor.display_name.as_str()),
            ),
            Cell::styled(
                ago(notification.created_at.0, now, &chrono::Local),
                style::gray,
            ),
        ]);
    }
    table
}
