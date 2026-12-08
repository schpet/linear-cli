//! `issue attach`: upload a file and link it in the issue's sidebar. Also the
//! file uploads `issue comment add --attach` embeds.
use std::path::Path;

use crate::cli::HookArgs;
use crate::cli::issue::IssueAttach;
use crate::client::LinearClient;
use crate::commands::comment_add::{self, CommentTarget};
use crate::commands::draft::Source;
use crate::commands::outcome;
use crate::commands::upload::{self, UploadedFile};
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::upload::{
    AttachmentCreate, AttachmentCreateInput, AttachmentCreateVariables, CreatedAttachment,
    GetIssueId, GetIssueIdVariables,
};

pub fn run(ctx: &Ctx, args: &IssueAttach) -> Result<()> {
    attach_file(ctx, args).context("Failed to attach file")
}

/// With `--comment`, the hooks on comment.create approve the comment's text
/// before anything is uploaded, and only the approved text is sent. The
/// attachment alone is not a covered write.
fn attach_file(ctx: &Ctx, args: &IssueAttach) -> Result<()> {
    let hook = HookArgs {
        dry_run: args.dry_run,
        skip_hook: args.skip_hook.clone(),
    };
    if args.comment.is_some() {
        crate::hook::preflight(ctx, &hook, crate::hook::Op::CommentCreate)?;
    }
    let identifier = super::require(ctx, &args.issue_id)?;
    // Everything Linear would refuse about the file fails before any hook.
    upload::prepare(&args.filepath, args.public)?;
    let client = ctx.client()?;
    let issue_uuid = ctx.spin(true, lookup(client, &identifier))?;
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
            match comment_add::prepare(ctx, &hook, input, Source::Given)? {
                Some(write) => Some(write.into_inner().input.body),
                None => return Ok(()),
            }
        }
    };
    let file = upload_file(ctx, &args.filepath, args.public)?;
    let attachment = ctx.spin(
        true,
        attach(client, &issue_uuid, &file, args.title.as_deref(), comment),
    )?;
    ctx.print(attach_output(
        &attachment,
        &identifier,
        &args.filepath,
        &file,
    ))
}

/// Prepares and uploads one file, printing its result (and any warning) as
/// soon as it is done. The file is checked again here, as the hooks may
/// have run since it was first checked.
pub(super) fn upload_file(ctx: &Ctx, path: &Path, public: bool) -> Result<UploadedFile> {
    let file = upload::prepare(path, public)?;
    let client = ctx.client()?;
    let message = format!("Uploading {}...", file.filename);
    let uploaded = ctx.spin_with(&message, upload::upload(client, path, file))?;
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
    issue_uuid: &str,
    file: &UploadedFile,
    title: Option<&str>,
    approved_comment: Option<String>,
) -> Result<CreatedAttachment, Error> {
    let data: AttachmentCreate = client
        .mutate(AttachmentCreateVariables {
            input: AttachmentCreateInput {
                issue_id: issue_uuid.to_owned(),
                title: title
                    .filter(|x| !x.is_empty())
                    .unwrap_or(&file.file.filename)
                    .to_owned(),
                url: file.asset_url.clone(),
                comment_body: approved_comment,
            },
        })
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
