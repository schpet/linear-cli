//! `attachment list`: an issue's attachments, as a table or JSON.
use std::time::SystemTime;

use crate::cli::Limit;
use crate::cli::attachment::AttachmentList;
use crate::client::LinearClient;
use crate::commands::issue;
use crate::commands::json;
use crate::commands::relative_time::ago;
use crate::commands::table::{Cell, Column, Table};
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::attachment::{
    ListIssueAttachments, ListIssueAttachmentsVariables, ListedAttachment,
};
use crate::graphql::pagination::{self, Page};
use crate::platform::style;

pub fn run(ctx: &Ctx, args: &AttachmentList) -> Result<()> {
    list(ctx, args).context("Failed to list attachments")
}

fn list(ctx: &Ctx, args: &AttachmentList) -> Result<()> {
    let identifier = issue::require(ctx, &args.issue)?;
    let client = ctx.client()?;
    let attachments = ctx.spin(!args.json, fetch(client, &identifier, args.limit))?;
    if args.json {
        ctx.print(json::render(&attachments))
    } else if attachments.is_empty() {
        ctx.print(format!("No attachments found on {identifier}.\n"))
    } else {
        ctx.print(table(&attachments, SystemTime::now()).render_for(ctx))
    }
}

async fn fetch(
    client: &LinearClient,
    identifier: &str,
    limit: Limit,
) -> Result<Vec<ListedAttachment>> {
    pagination::collect(limit.max(), |after, first| {
        let variables = ListIssueAttachmentsVariables {
            id: identifier.to_owned(),
            first,
            after,
        };
        async move {
            let data: ListIssueAttachments = client
                .query(variables)
                .await
                .map_err(|failure| failure.or_not_found("Issue", identifier))?;
            let connection = data
                .issue
                .ok_or_else(|| Error::not_found("Issue", identifier))?
                .attachments;
            Ok(Page {
                nodes: connection.nodes,
                page_info: connection.page_info,
            })
        }
    })
    .await
}

fn table(attachments: &[ListedAttachment], now: SystemTime) -> Table {
    let mut table = Table::new([
        Column::fixed("ID"),
        Column::flexible("TITLE"),
        Column::flexible("URL").droppable(3),
        Column::fixed("SOURCE").droppable(1),
        Column::fixed("ADDED").droppable(2),
    ]);
    for attachment in attachments {
        table.row([
            Cell::from(attachment.id.inner()),
            Cell::from(attachment.title.as_str()),
            Cell::from(attachment.url.as_str()),
            Cell::from(attachment.source_type.as_deref().unwrap_or("-")),
            Cell::styled(
                ago(attachment.created_at.0, now.into(), &chrono::Local),
                style::gray,
            ),
        ]);
    }
    table
}
