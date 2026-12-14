//! `issue attach`: upload a file and link it in the issue's sidebar. Also the
//! file uploads `issue comment add --attach` embeds.
use std::path::Path;

use crate::cli::issue::IssueAttach;
use crate::client::LinearClient;
use crate::commands::comment_add::{self, CommentTarget};
use crate::commands::outcome;
use crate::commands::upload::PreparedFile;
use crate::commands::upload::{self, UploadedFile};
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::comment::{AddComment, AddCommentVariables, CommentCreateInput};
use crate::graphql::operations::upload::{
    AttachmentCreate, CreatedAttachment, FileUpload, GetIssueId, GetIssueIdVariables,
};
use crate::hook::{Batch, FileUploadInput, Op, Prepared};

pub fn run(ctx: &Ctx, args: &IssueAttach) -> Result<()> {
    attach_file(ctx, args).context("Failed to attach file")
}

/// Three writes, each through its hooks before anything is sent: the
/// upload, the comment of `--comment` (which Linear adds with the
/// attachment, and which comment hooks see as any comment), then the
/// attachment, carrying the comment as its hooks left it.
fn attach_file(ctx: &Ctx, args: &IssueAttach) -> Result<()> {
    let hook = &args.hook;
    let ops: &[Op] = if args.comment.is_some() {
        &[Op::FileUpload, Op::CommentCreate, Op::AttachmentCreate]
    } else {
        &[Op::FileUpload, Op::AttachmentCreate]
    };
    crate::hook::preflight(ctx, hook, ops, &[])?;
    let identifier = super::require(ctx, &args.issue_id)?;
    // Everything Linear would refuse about the file fails before any hook.
    let file = upload::prepare(&args.filepath, args.public)?;
    let client = ctx.client()?;
    let issue_uuid = ctx.spin(true, lookup(client, &identifier))?;
    let mut batch = Batch::new(ctx, hook)?;
    let upload = batch.add::<FileUpload>(upload::variables(&file))?;
    let comment = match &args.comment {
        None => None,
        Some(text) => {
            let input = comment_add::build_input(
                CommentTarget::Issue {
                    issue_id: identifier.clone(),
                },
                text.clone(),
                None,
                None,
            );
            let pending = batch.add::<AddComment>(AddCommentVariables {
                input: input.clone(),
            })?;
            // The attachment carries the comment's text and nothing else.
            let body = pending.variables().input.body.clone();
            if pending.variables().input
                != (CommentCreateInput {
                    body: body.clone(),
                    ..input
                })
            {
                return Err(Error::new(
                    "A hook changed more than the `body` of the comment, which is all that can be sent with an attachment",
                )
                .with_hint("Use `linear issue comment add --attach` to send a comment of its own."));
            }
            Some(body)
        }
    };
    let title = args
        .title
        .as_deref()
        .filter(|title| !title.is_empty())
        .unwrap_or(&file.filename)
        .to_owned();
    let attachment = batch.add_uploaded_attachment(
        issue_uuid,
        title,
        comment,
        FileUploadInput::from(upload.variables()),
    )?;
    let Some(approval) = batch.finish()? else {
        return Ok(());
    };
    let uploaded = upload_file(ctx, &args.filepath, file, upload.approve(&approval), &[])?;
    let write = attachment
        .approve(&approval)
        .with_url(uploaded.asset_url.clone());
    let attachment = ctx.spin(true, attach(client, write))?;
    let file = uploaded;
    ctx.print(attach_output(
        &attachment,
        &identifier,
        &args.filepath,
        &file,
    ))
}

/// Uploads one file its hooks approved as `file`, printing its result
/// (and any warning) as soon as it is done. [`upload::upload`] sends it only
/// when its content is still what the hooks approved. `earlier` names the
/// files this command uploaded before it.
pub(super) fn upload_file(
    ctx: &Ctx,
    path: &Path,
    file: PreparedFile,
    write: Prepared<FileUpload>,
    earlier: &[String],
) -> Result<UploadedFile> {
    let client = ctx.client()?;
    let message = format!("Uploading {}...", file.filename);
    let uploaded = ctx.spin_with(&message, upload::upload(client, path, file, write, earlier))?;
    ctx.print(upload::output(&uploaded))?;
    if let Some(warning) = upload::warning(&uploaded) {
        ctx.eprint(warning)?;
    }
    Ok(uploaded)
}
async fn lookup(client: &LinearClient, identifier: &str) -> Result<String, Error> {
    let data: GetIssueId = client
        .query(GetIssueIdVariables {
            id: identifier.to_owned(),
        })
        .await
        .map_err(|failure| failure.or_not_found("Issue", identifier))?;
    data.issue
        .map(|x| x.id.into_inner())
        .filter(|x| !x.is_empty())
        .ok_or_else(|| Error::not_found("Issue", identifier))
}
async fn attach(
    client: &LinearClient,
    write: Prepared<AttachmentCreate>,
) -> Result<CreatedAttachment, Error> {
    let data = client
        .mutate(write)
        .await
        .map_err(|failure| failure.into_create_error("attachment"))?;
    if !data.attachment_create.success {
        return Err(Error::new("Linear did not create the attachment"));
    }
    Ok(data.attachment_create.attachment)
}
fn quote_shell(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|x| x.is_ascii_alphanumeric() || b"_./:@%+=-".contains(&x))
    {
        value.to_owned()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}
fn attach_output(
    attachment: &CreatedAttachment,
    identifier: &str,
    path: &Path,
    file: &UploadedFile,
) -> Vec<u8> {
    let mut output = outcome::done(
        "Attached",
        "file",
        &format!("{} to issue {identifier}", attachment.title),
        Some(&attachment.url),
    );
    if file.file.content_type.starts_with("image/") {
        output.push_str(&format!("Hint: Sidebar link attachments do not render images inline. For inline display, run: linear issue comment add {identifier} --attach {}{}\n",quote_shell(&path.to_string_lossy()),if file.file.public{" --public"}else{""}));
    }
    output.into_bytes()
}
