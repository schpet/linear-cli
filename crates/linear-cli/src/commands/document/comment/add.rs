//! `document comment add`: a comment or reply on a document.
use crate::cli::document::DocumentCommentAdd;
use crate::commands::comment_add::{self, CommentTarget};
use crate::commands::draft::Source;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};

pub fn run(ctx: &Ctx, args: &DocumentCommentAdd) -> Result<()> {
    add(ctx, args).context("Failed to add comment")
}

fn add(ctx: &Ctx, args: &DocumentCommentAdd) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[crate::hook::Op::CommentCreate], &[])?;
    let document = crate::commands::document::common::reference(ctx, &args.document)?;
    let body = comment_add::resolve_body(args.body.as_deref(), args.body_file.as_ref())?;
    if body.is_none() {
        comment_add::require_editor(ctx)?;
    }
    let client = ctx.client()?;
    let target = ctx.spin(true, async {
        let (target, parent) = tokio::try_join!(
            comment_add::document_target(client, &document),
            comment_add::fetch_parent(client, args.reply_to.as_deref()),
        )?;
        if let Some(parent) = parent {
            let content = CommentTarget::Document {
                document_content_id: target.document_content_id.clone(),
            };
            parent.check(&content, &format!("document \"{}\"", target.title))?;
        }
        Ok::<_, Error>(target)
    })?;
    let (body, source) = match body {
        Some(body) => (body, Source::Given),
        None => {
            let question = comment_add::question(
                &format!("document \"{}\"", target.title),
                args.reply_to.as_deref(),
            );
            match comment_add::write_in_editor(
                ctx,
                "",
                args.confirm.yes,
                args.hook.dry_run,
                &question,
            )? {
                Some(body) => (body, Source::Typed),
                None => return Ok(()),
            }
        }
    };
    // Linear attaches document comments to the document's content record.
    let target = CommentTarget::Document {
        document_content_id: target.document_content_id,
    };
    let input = comment_add::build_input(target, body, args.reply_to.as_deref(), None);
    let Some(write) = comment_add::prepare(ctx, &args.hook, input, source, Vec::new())? else {
        return Ok(());
    };
    let comment = ctx.spin(true, comment_add::create(client, write.comment))?;
    ctx.print(comment_add::output(
        "document",
        &document,
        args.reply_to.as_deref(),
        &comment,
    ))
}
