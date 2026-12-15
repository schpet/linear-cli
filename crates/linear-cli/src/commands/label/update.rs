//! Update a label or group without changing unspecified fields.
use super::lookup;
use crate::cli::label::LabelUpdate;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::edit::Edit;
use crate::graphql::operations::label::{
    IssueLabelUpdateInput, UpdateIssueLabel, UpdateIssueLabelVariables,
};
use crate::hook::{self, Op};

pub fn run(ctx: &Ctx, args: &LabelUpdate) -> Result<()> {
    update(ctx, args).context("Failed to update label")
}

fn update(ctx: &Ctx, args: &LabelUpdate) -> Result<()> {
    hook::preflight(ctx, &args.hook, &[Op::LabelUpdate], &[])?;
    let label = lookup::target(ctx, &args.name_or_id, args.team.as_deref())?;
    if label.is_group && (args.parent.is_some() || args.clear_parent) {
        return Err(Error::invalid("A label group cannot have a parent")
            .with_hint("Pass a child label to change its group."));
    }
    if !label.is_group && args.group_type.is_some() {
        return Err(Error::invalid("--group-type requires a label group")
            .with_hint("Use `linear label list --groups-only` to find a group."));
    }
    let parent_id = match &args.parent {
        Some(name) => Edit::Set(
            lookup::parent(ctx, name, label.team.as_ref().map(|t| t.key.as_str()))?
                .id
                .into_inner(),
        ),
        None if args.clear_parent => Edit::Clear,
        None => Edit::Unchanged,
    };
    let variables = UpdateIssueLabelVariables {
        id: label.id.into_inner(),
        input: IssueLabelUpdateInput {
            name: args.name.clone(),
            color: args.color.clone().map(String::from),
            description: if args.clear_description {
                Edit::Clear
            } else {
                Edit::set_or_unchanged(args.description.clone())
            },
            group_type: args.group_type.map(Into::into),
            parent_id,
        },
    };
    let Some(write) = hook::prepare::<UpdateIssueLabel>(ctx, &args.hook, variables)? else {
        return Ok(());
    };
    let result: UpdateIssueLabel = ctx.spin(true, ctx.client()?.mutate(write))?;
    if !result.issue_label_update.success {
        return Err(Error::new("Linear did not update the label"));
    }
    ctx.print(super::render(
        "Updated",
        &result.issue_label_update.issue_label,
    ))
}
