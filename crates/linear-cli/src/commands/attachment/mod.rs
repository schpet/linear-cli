//! `linear attachment`: the attachments and links in an issue's sidebar.
mod delete;
mod list;
mod update;

use crate::cli::attachment::AttachmentCommand;
use crate::client::LinearClient;
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::graphql::operations::attachment::{AttachmentDetails, GetAttachment};
use crate::graphql::operations::common::IdVariables;

pub fn run(ctx: &Ctx, command: &AttachmentCommand) -> Result<()> {
    match command {
        AttachmentCommand::List(args) => list::run(ctx, args),
        AttachmentCommand::Update(args) => update::run(ctx, args),
        AttachmentCommand::Delete(args) => delete::run(ctx, args),
    }
}

/// The title and issue of the attachment with this UUID.
async fn details(client: &LinearClient, id: &str) -> Result<AttachmentDetails> {
    let data: GetAttachment = client
        .query(IdVariables { id: id.to_owned() })
        .await
        .map_err(|failure| failure.or_not_found("Attachment", id))?;
    data.attachment
        .ok_or_else(|| Error::not_found("Attachment", id))
}
