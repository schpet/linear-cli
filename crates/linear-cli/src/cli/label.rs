use clap::{ArgGroup, Args, Subcommand, ValueEnum};

use super::values::{HexColor, NonBlank};

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct Label {
    #[command(subcommand)]
    pub command: LabelCommand,
}

#[derive(Debug, Subcommand)]
pub enum LabelCommand {
    /// List issue labels and groups
    List(LabelList),
    /// Create an issue label or group
    Create(LabelCreate),
    /// Update an issue label or group
    Update(LabelUpdate),
    /// Delete an issue label or empty group
    ///
    /// Linear deletes child labels along with their group. Move each child
    /// with `label update <LABEL> --parent <GROUP>` or detach it with
    /// `--clear-parent` before deleting a group, even with --yes.
    Delete(LabelDelete),
}

#[derive(Debug, Args)]
pub struct LabelList {
    /// Show this team's labels (key, name, or ID) plus workspace labels
    #[arg(long, value_parser = NonBlank)]
    pub team: Option<String>,
    /// Show only workspace labels
    #[arg(long, conflicts_with_all = ["team", "all_teams"])]
    pub workspace_only: bool,
    /// Show workspace labels and every team's labels
    #[arg(long, alias = "all", conflicts_with = "team")]
    pub all_teams: bool,
    /// Show only label groups
    #[arg(long, conflicts_with = "parent")]
    pub groups_only: bool,
    /// Show only children of this group (name or ID) within the listed scope
    #[arg(long, value_name = "GROUP", value_parser = NonBlank)]
    pub parent: Option<String>,
    /// Maximum number of labels to show (a number or `all`)
    #[arg(long, value_parser = super::limit::parse, default_value = "all")]
    pub limit: super::Limit,
    /// Print JSON including isGroup, groupType and the parent group
    #[arg(long, short)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct LabelCreate {
    /// Label name
    #[arg(long, short, value_parser = NonBlank)]
    pub name: Option<String>,
    /// Color, like #EB5757 (defaults to the parent group’s color or Indigo)
    #[arg(long, short)]
    pub color: Option<HexColor>,
    /// Label description
    #[arg(long, short, value_parser = NonBlank)]
    pub description: Option<String>,
    /// Team (key, name, or ID) for a team label; omit for a workspace label
    #[arg(long, short, value_parser = NonBlank)]
    pub team: Option<String>,
    /// Create a group. Apply its child labels to issues instead of the group itself
    #[arg(long, conflicts_with = "parent")]
    pub group: bool,
    /// How many children an issue can carry (defaults to single)
    #[arg(long, value_enum, requires = "group")]
    pub group_type: Option<GroupType>,
    /// Add to a group by name or ID. For a team group also pass --team
    #[arg(long, value_name = "GROUP", value_parser = NonBlank)]
    pub parent: Option<String>,
    /// Also prompt for color, description and team
    #[arg(long, short)]
    pub interactive: bool,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum GroupType {
    Single,
    Multi,
}

#[derive(Debug, Args)]
#[command(override_usage = "linear label update [OPTIONS] <LABEL>")]
#[command(group(ArgGroup::new("changes").required(true).multiple(true)
    .args(["name", "color", "description", "clear_description", "group_type", "parent", "clear_parent"])))]
pub struct LabelUpdate {
    /// Label or group name or ID
    #[arg(value_name = "LABEL", value_parser = NonBlank)]
    pub name_or_id: String,
    /// Disambiguate a name by team (key, name, or ID). The label stays in its team
    #[arg(long, short, value_parser = NonBlank)]
    pub team: Option<String>,
    /// New name
    #[arg(long, short, value_parser = NonBlank)]
    pub name: Option<String>,
    /// New hex color. Children sharing a group's old color change with it
    #[arg(long, short)]
    pub color: Option<HexColor>,
    /// New description
    #[arg(long, short, value_parser = NonBlank)]
    pub description: Option<String>,
    /// Remove the description
    #[arg(long, conflicts_with = "description")]
    pub clear_description: bool,
    /// Allow one or multiple child labels per issue (groups only)
    #[arg(long, value_enum, conflicts_with_all = ["parent", "clear_parent"])]
    pub group_type: Option<GroupType>,
    /// Move the label into a group (name or ID) in the same team or workspace scope
    #[arg(long, value_name = "GROUP", value_parser = NonBlank)]
    pub parent: Option<String>,
    /// Remove the label from its group, keeping the label
    #[arg(long, conflicts_with = "parent")]
    pub clear_parent: bool,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct LabelDelete {
    /// Label or group name or ID
    #[arg(value_name = "LABEL", value_parser = NonBlank)]
    pub name_or_id: String,
    /// Team (key, name, or ID) whose label to delete, when names repeat
    #[arg(long, short, value_parser = NonBlank)]
    pub team: Option<String>,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}
