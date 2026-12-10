//! `issue relation add`: relate two issues.
use crate::cli::issue::IssueRelationAdd;
use crate::client::LinearClient;
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::issue::{CreateIssueRelation, CreateVariables};
use crate::hook::{Op, Prepared};

pub fn run(ctx: &Ctx, args: &IssueRelationAdd) -> Result<()> {
    add(ctx, args).context("Failed to create relation")
}

fn add(ctx: &Ctx, args: &IssueRelationAdd) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::IssueRelationCreate], &[])?;
    let (a, b) = super::pair(ctx, &args.issue_id, &args.related_issue_id)?;
    let client = ctx.client()?;
    let input = ctx.spin(true, super::lookup_pair(client, args.relation_type, &a, &b))?;
    let variables = CreateVariables { input };
    let Some(write) = crate::hook::prepare::<CreateIssueRelation>(ctx, &args.hook, variables)?
    else {
        return Ok(());
    };
    ctx.spin(true, create(client, write, &a, &b))?;
    ctx.print(outcome::done(
        "Created",
        "relation",
        &super::label(args.relation_type, &a, &b),
        None,
    ))
}

async fn create(
    client: &LinearClient,
    write: Prepared<CreateIssueRelation>,
    a: &str,
    b: &str,
) -> Result<(), Error> {
    let data: Result<CreateIssueRelation, _> = client.mutate(write).await;
    let data = match data {
        Ok(data) => data,
        Err(failure) => {
            let uncertain = failure.outcome_unknown();
            let mut error = super::super::lifecycle::write_error(client, &[a, b], failure).await;
            if uncertain {
                error.push_message("; relation may already exist");
            }
            return Err(error);
        }
    };
    if !data.issue_relation_create.success {
        return Err(Error::new("Linear did not create the relation"));
    }
    Ok(())
}
