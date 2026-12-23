//! `attachment update`: change the title or subtitle of one attachment.
use crate::cli::attachment::AttachmentUpdate;
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::edit::Edit;
use crate::graphql::operations::attachment::{
    AttachmentUpdateInput, UpdateAttachment, UpdateAttachmentVariables,
};
use crate::hook::Op;

pub fn run(ctx: &Ctx, args: &AttachmentUpdate) -> Result<()> {
    update(ctx, args).context("Failed to update attachment")
}

fn update(ctx: &Ctx, args: &AttachmentUpdate) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::AttachmentUpdate], &[])?;
    let client = ctx.client()?;
    // Linear requires a title on every update, so one that only changes the
    // subtitle sends the title it has now.
    let title = match &args.title {
        Some(title) => title.clone(),
        None => ctx.spin(true, super::details(client, &args.id))?.title,
    };
    let variables = UpdateAttachmentVariables {
        id: args.id.clone(),
        input: AttachmentUpdateInput {
            title,
            subtitle: if args.clear_subtitle {
                Edit::Clear
            } else {
                Edit::set_or_unchanged(args.subtitle.clone())
            },
        },
    };
    let Some(write) = crate::hook::prepare::<UpdateAttachment>(ctx, &args.hook, variables)? else {
        return Ok(());
    };
    let attachment = ctx.spin(true, async {
        let data: UpdateAttachment = client
            .mutate(write)
            .await
            .map_err(|failure| failure.or_not_found("Attachment", &args.id))?;
        if !data.attachment_update.success {
            return Err(Error::new("Linear did not update the attachment"));
        }
        Ok(data.attachment_update.attachment)
    })?;
    ctx.print(outcome::done(
        "Updated",
        "attachment",
        &attachment.title,
        Some(&attachment.url),
    ))
}
