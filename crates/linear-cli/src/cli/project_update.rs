use clap::{Args, Subcommand, ValueEnum, ValueHint};

use super::LINEAR_MARKDOWN;
use super::values::{NonBlank, TextSource};

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct ProjectUpdate {
    #[command(subcommand)]
    pub command: ProjectUpdateCommand,
}

#[derive(Debug, Subcommand)]
pub enum ProjectUpdateCommand {
    /// Post a status update on a project
    #[command(alias = "c", after_long_help = LINEAR_MARKDOWN)]
    Create(ProjectUpdateCreate),
    /// Edit a project status update's text or health
    ///
    /// Only what you pass changes: --health alone keeps the text. With neither
    /// text nor health, the new text is read from piped stdin, or on a terminal
    /// the current text opens in your editor.
    #[command(alias = "u", after_long_help = LINEAR_MARKDOWN)]
    Update(StatusUpdateEdit),
    /// List a project's status updates
    #[command(alias = "l")]
    List(ProjectUpdateList),
}

#[derive(Debug, Args)]
pub struct ProjectUpdateCreate {
    /// Project ID, slug, or name
    #[arg(value_name = "PROJECT")]
    pub project_id: String,
    #[command(flatten)]
    pub update: StatusUpdateArgs,
}

/// The content of a new project or initiative status update.
#[derive(Debug, Args)]
pub struct StatusUpdateArgs {
    /// Update text, in Markdown
    #[arg(long, value_name = "TEXT", value_parser = NonBlank, conflicts_with = "body_file")]
    pub body: Option<String>,
    /// Read the update from a Markdown file (- for stdin)
    #[arg(long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub body_file: Option<TextSource>,
    /// How the work is going
    #[arg(long)]
    pub health: Option<Health>,
    /// Also prompt for the optional fields
    #[arg(long, short)]
    pub interactive: bool,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

/// An edit of a project or initiative status update.
#[derive(Debug, Args)]
pub struct StatusUpdateEdit {
    /// The status update's ID, the `id` that `list --json` prints
    #[arg(value_name = "UPDATE-ID", value_parser = super::values::status_update_id)]
    pub update_id: String,
    /// New update text, in Markdown
    #[arg(long, value_name = "TEXT", value_parser = NonBlank, conflicts_with = "body_file")]
    pub body: Option<String>,
    /// Read the new text from a Markdown file (- for stdin)
    #[arg(long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub body_file: Option<TextSource>,
    /// How the work is going
    #[arg(long)]
    pub health: Option<Health>,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum Health {
    #[value(alias = "onTrack")]
    OnTrack,
    #[value(alias = "atRisk")]
    AtRisk,
    #[value(alias = "offTrack")]
    OffTrack,
}

#[derive(Debug, Args)]
pub struct ProjectUpdateList {
    /// Project ID, slug, or name
    #[arg(value_name = "PROJECT")]
    pub project_id: String,
    /// Print JSON
    #[arg(long, short)]
    pub json: bool,
    /// Maximum number of updates to show, newest first (a number or `all`)
    #[arg(long, value_parser = super::limit::parse, default_value = "10")]
    pub limit: super::Limit,
}
