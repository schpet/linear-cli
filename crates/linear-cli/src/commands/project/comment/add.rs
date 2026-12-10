//! `project comment add`: a comment or reply on a project's discussion.
use crate::cli::project::ProjectCommentAdd;
use crate::commands::comment_add::{self, CommentTarget};
use crate::commands::draft::Source;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::refs::{self, project::ProjectReference};

pub fn run(ctx: &Ctx, args: &ProjectCommentAdd) -> Result<()> {
    add(ctx, args).context("Failed to add comment")
}

fn add(ctx: &Ctx, args: &ProjectCommentAdd) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[crate::hook::Op::CommentCreate], &[])?;
    let original = &args.project;
    let body = comment_add::resolve_body(args.body.as_deref(), args.body_file.as_ref())?;
    let reference = ProjectReference::parse(original, &ctx.scope()?)?;
    if body.is_none() {
        comment_add::require_editor(ctx)?;
    }
    let client = ctx.client()?;
    let (project_id, name) = ctx.spin(true, async {
        let (id, parent) = tokio::try_join!(
            refs::project::resolve(client, &reference),
            comment_add::fetch_parent(client, args.reply_to.as_deref()),
        )?;
        if let Some(parent) = parent {
            let target = CommentTarget::Project {
                project_id: id.clone(),
            };
            parent.check(&target, &format!("project {original}"))?;
        }
        let name = match body {
            Some(_) => None,
            None => Some(refs::project::name(client, &id).await?),
        };
        Ok::<_, Error>((id, name))
    })?;
    let (body, source) = match body {
        Some(body) => (body, Source::Given),
        None => {
            let name = name.expect("the name is looked up for the editor");
            let question =
                comment_add::question(&format!("project \"{name}\""), args.reply_to.as_deref());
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
    let input = comment_add::build_input(
        CommentTarget::Project { project_id },
        body,
        args.reply_to.as_deref(),
        None,
    );
    let Some(write) = comment_add::prepare(ctx, &args.hook, input, source, Vec::new())? else {
        return Ok(());
    };
    let comment = ctx.spin(true, comment_add::create(client, write.comment))?;
    ctx.print(comment_add::output(
        "project",
        original,
        args.reply_to.as_deref(),
        &comment,
    ))
}
