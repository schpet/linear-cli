//! `linear label`: issue labels.
mod create;
mod delete;
mod list;
mod lookup;
mod update;

pub(crate) use list::for_team;
pub(crate) use lookup::by_name;

use crate::cli::label::{GroupType, LabelCommand};
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::Result;
use crate::graphql::operations::label::{IssueLabel, LabelGroupType};

pub fn run(ctx: &Ctx, command: &LabelCommand) -> Result<()> {
    match command {
        LabelCommand::List(args) => list::run(ctx, args),
        LabelCommand::Create(args) => create::run(ctx, args),
        LabelCommand::Update(args) => update::run(ctx, args),
        LabelCommand::Delete(args) => delete::run(ctx, args),
    }
}

impl From<GroupType> for LabelGroupType {
    fn from(value: GroupType) -> Self {
        match value {
            GroupType::Single => Self::SingleSelect,
            GroupType::Multi => Self::MultiSelect,
        }
    }
}

fn kind(label: &IssueLabel) -> &'static str {
    if label.is_group {
        "label group"
    } else {
        "label"
    }
}

fn mode(label: &IssueLabel) -> &'static str {
    match label.group_type {
        Some(LabelGroupType::SingleSelect) | None => "single",
        Some(LabelGroupType::MultiSelect) => "multi",
    }
}

fn render(action: &str, label: &IssueLabel) -> String {
    let mut output = outcome::done(action, kind(label), &label.name, None);
    output.push_str(&format!("  ID: {}\n", label.id.inner()));
    if label.is_group {
        output.push_str(&format!("  Group type: {}\n", mode(label)));
    }
    if let Some(parent) = &label.parent {
        output.push_str(&format!("  Parent: {}\n", parent.name));
    }
    output.push_str(&format!("  Color: {}\n", label.color));
    if let Some(description) = label.description.as_deref().filter(|text| !text.is_empty()) {
        output.push_str(&format!("  Description: {description}\n"));
    }
    let scope = match &label.team {
        Some(team) if !team.name.is_empty() => format!("{} ({})", team.name, team.key),
        Some(_) | None => "Workspace".to_owned(),
    };
    output.push_str(&format!("  Scope: {scope}\n"));
    output
}
