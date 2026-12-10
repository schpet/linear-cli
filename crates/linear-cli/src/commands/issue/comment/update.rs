//! `issue comment update`: body from a flag, a file or the editor, then one mutation.
use crate::client::LinearClient;
use crate::{
    cli::issue::IssueCommentUpdate,
    commands::{
        comment_add,
        draft::{self, Source},
        outcome,
    },
    ctx::Ctx,
    error::{Error, Result, ResultExt},
    graphql::operations::comment::*,
    hook::{Op, Prepared},
};

pub fn run(ctx: &Ctx, args: &IssueCommentUpdate) -> Result<()> {
    update(ctx, args).context("Failed to update comment")
}

fn update(ctx: &Ctx, args: &IssueCommentUpdate) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::CommentUpdate], &[])?;
    let id = &args.comment_id;
    let body = comment_add::resolve_body(args.body.as_deref(), args.body_file.as_ref())?;
    if body.is_none() {
        comment_add::require_editor(ctx)?;
    }
    let client = ctx.client()?;
    let (body, source) = match body {
        Some(body) => (body, Source::Given),
        None => {
            let existing = ctx.spin(true, existing_body(client, id))?;
            match comment_add::write_in_editor(
                ctx,
                &existing,
                args.confirm.yes,
                args.hook.dry_run,
                "Save the edited comment?",
            )? {
                Some(body) => (body, Source::Typed),
                None => return Ok(()),
            }
        }
    };
    let typed = match source {
        Source::Typed => Some(body.clone()),
        Source::Given => None,
    };
    let variables = UpdateCommentVariables {
        id: id.clone(),
        input: CommentUpdateInput { body },
    };
    let prepared =
        crate::hook::prepare::<UpdateComment>(ctx, &args.hook, variables).map_err(|error| {
            match &typed {
                Some(body) => draft::rescue(error, body, draft::Kind::Comment),
                None => error,
            }
        })?;
    let Some(write) = prepared else {
        return Ok(());
    };
    ctx.print(ctx.spin(true, submit(client, write))?)
}
pub async fn existing_body(client: &LinearClient, id: &str) -> Result<String, Error> {
    let result: GetComment = client
        .query(GetCommentVariables { id: id.to_owned() })
        .await
        .map_err(|failure| failure.or_not_found("Comment", id))?;
    let comment = result
        .comment
        .ok_or_else(|| Error::not_found("Comment", id))?;
    Ok(comment.body.unwrap_or_default())
}
pub async fn submit(
    client: &LinearClient,
    write: Prepared<UpdateComment>,
) -> Result<Vec<u8>, Error> {
    let id = write.variables().id.clone();
    let id = id.as_str();
    let result: Result<UpdateComment, _> = client.mutate(write).await;
    let result = match result {
        Ok(result) => result,
        Err(failure) => {
            let missing_issue = failure.is_missing_entity("Issue");
            let uncertain = failure.outcome_unknown();
            let mut error = Error::from(failure);
            if uncertain {
                error.push_message("; the comment may already be updated");
            }
            if missing_issue {
                let ownership: Result<GetCommentIssueLifecycle, _> = client
                    .query(GetCommentVariables { id: id.to_owned() })
                    .await;
                error = match ownership {
                    Ok(response) => match response.comment.and_then(|comment| comment.issue) {
                        Some(issue) => {
                            super::super::lifecycle::of(&issue).explain(&issue.identifier, error)
                        }
                        None => error,
                    },
                    Err(failure) => super::super::lifecycle::diagnostic_failed(
                        error,
                        &format!("comment {id}'s issue"),
                        failure.into(),
                    ),
                };
            }
            return Err(error);
        }
    };
    if !result.comment_update.success {
        return Err(Error::new("Linear did not update the comment"));
    }
    // `success: true` with a null comment means the update happened but its
    // result is unavailable; report that without retrying.
    let comment = result
        .comment_update
        .comment
        .ok_or_else(|| Error::new("Comment update failed - no comment returned"))?;
    Ok(outcome::done("Updated", "comment", id, Some(&comment.url)).into_bytes())
}

#[cfg(test)]
mod tests;
