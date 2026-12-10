//! `issue link`: attach a URL to an issue.
use crate::cli::issue::IssueLink;
use crate::client::LinearClient;
use crate::commands::issue::id;
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::issue::{AttachmentLinkURL, LinkVariables, LinkedAttachment};
use crate::hook::{Op, Prepared};

pub fn run(ctx: &Ctx, args: &IssueLink) -> Result<()> {
    link(ctx, args).context("Failed to link URL")
}

fn link(ctx: &Ctx, args: &IssueLink) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::AttachmentLink], &[])?;
    let url = checked(&args.url)?;
    let identifier = super::require(ctx, &args.issue_id)?;
    let client = ctx.client()?;
    let issue_id = ctx.block_on(id::fetch(client, &identifier))?;
    let variables = LinkVariables {
        issue_id,
        url: url.to_owned(),
        title: args.title.clone(),
    };
    let Some(write) = crate::hook::prepare::<AttachmentLinkURL>(ctx, &args.hook, variables)? else {
        return Ok(());
    };
    let attachment = ctx.block_on(submit(client, write))?;
    ctx.print(outcome::done(
        "Linked",
        "issue",
        &format!("{identifier} to {}", attachment.title),
        Some(&attachment.url),
    ))
}

const URL_SUGGESTION: &str = "Provide a URL starting with http:// or https://.";
fn looks_like_url(value: &str) -> bool {
    value.starts_with("http://") || value.starts_with("https://")
}

/// `url`, when it is one a browser can open.
pub fn checked(url: &str) -> Result<&str, Error> {
    if !looks_like_url(url) {
        return Err(Error::invalid(format!("Invalid URL: '{url}'")).with_hint(URL_SUGGESTION));
    }
    Ok(url)
}
async fn submit(
    client: &LinearClient,
    write: Prepared<AttachmentLinkURL>,
) -> Result<LinkedAttachment, Error> {
    let result: AttachmentLinkURL = client.mutate(write).await?;
    if !result.attachment_link_url.success {
        return Err(Error::new("Linear did not link the URL to the issue"));
    }
    Ok(result.attachment_link_url.attachment)
}
