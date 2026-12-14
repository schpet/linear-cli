//! `issue comment add`: a comment or reply, optionally with uploaded files.
use crate::cli::issue::IssueCommentAdd;
use crate::commands::comment_add::{self, CommentTarget};
use crate::commands::draft::Source;
use crate::commands::issue::attach;
use crate::commands::upload;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::hook::Op;

pub fn run(ctx: &Ctx, args: &IssueCommentAdd) -> Result<()> {
    add(ctx, args).context("Failed to add comment")
}

fn add(ctx: &Ctx, args: &IssueCommentAdd) -> Result<()> {
    let ops: &[Op] = if args.attach.is_empty() {
        &[Op::CommentCreate]
    } else {
        &[Op::FileUpload, Op::CommentCreate]
    };
    crate::hook::preflight(ctx, &args.hook, ops, &[])?;
    validate_comment_id(args.id.as_deref())?;
    let text = comment_add::resolve_body(args.body.as_deref(), args.body_file.as_ref())?;
    let identifier = crate::commands::issue::require(ctx, &args.issue_id)?;
    if args.public && args.attach.is_empty() {
        return Err(Error::new("--public requires at least one --attach")
            .with_hint("Add --attach <file> to upload, or remove --public."));
    }
    // Everything Linear would refuse about the files fails before any hook.
    let files = upload::prepare_all(&args.attach, args.public)?;
    let editor = text.is_none() && args.attach.is_empty();
    if editor {
        comment_add::require_editor(ctx)?;
    }
    let client = ctx.client()?;
    // The issue and the comment replied to must exist before anything is
    // typed for them, and a reply must answer a thread on this issue.
    if editor || args.reply_to.is_some() {
        let (issue_id, parent) = ctx.spin(true, async {
            tokio::try_join!(
                crate::commands::issue::id::fetch(client, &identifier),
                comment_add::fetch_parent(client, args.reply_to.as_deref()),
            )
        })?;
        if let Some(parent) = parent {
            parent.check(
                &CommentTarget::Issue { issue_id },
                &format!("issue {identifier}"),
            )?;
        }
    }
    let (text, source) = if editor {
        let question = comment_add::question(&identifier, args.reply_to.as_deref());
        match comment_add::write_in_editor(ctx, "", args.confirm.yes, &args.hook, &question)? {
            Some(body) => (Some(body), Source::Typed),
            None => return Ok(()),
        }
    } else {
        (text, Source::Given)
    };
    // The comment's hooks see only the text, empty for a comment of files
    // alone. The files are uploaded, and their links appended, only once
    // every hook passed.
    let input = comment_add::build_input(
        CommentTarget::Issue {
            issue_id: identifier.clone(),
        },
        text.unwrap_or_default(),
        args.reply_to.as_deref(),
        args.id.as_deref(),
    );
    let Some(write) = comment_add::prepare(ctx, &args.hook, input, source, files)? else {
        return Ok(());
    };
    let mut uploaded: Vec<String> = Vec::new();
    let mut links = Vec::new();
    for (path, file, upload) in write.uploads {
        let file = attach::upload_file(ctx, &path, file, upload, &uploaded)?;
        uploaded.push(file.file.filename.clone());
        links.push(upload::markdown(&file));
    }
    let comment = write.comment.append_links(&links);
    let comment = ctx.spin(true, comment_add::create(client, comment))?;
    ctx.print(comment_add::output(
        "issue",
        &identifier,
        args.reply_to.as_deref(),
        write.moved,
        &comment,
    ))
}

fn validate_comment_id(id: Option<&str>) -> Result<(), Error> {
    if let Some(id) = id {
        let bytes = id.as_bytes();
        if !(crate::refs::is_linear_uuid(id)
            && bytes.get(14) == Some(&b'4')
            && matches!(bytes.get(19), Some(b'8' | b'9' | b'a' | b'A' | b'b' | b'B')))
        {
            return Err(Error::new(format!("Invalid comment ID: {id}"))
                .with_hint("--id must be a v4 UUID, like 123e4567-e89b-42d3-a456-426614174000."));
        }
    }
    Ok(())
}
