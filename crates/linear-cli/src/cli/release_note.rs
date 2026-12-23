use clap::{ArgGroup, Args, Subcommand, ValueHint};

use super::LINEAR_MARKDOWN;
use super::values::{NonBlank, TextSource};

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct ReleaseNote {
    #[command(subcommand)]
    pub command: ReleaseNoteCommand,
}

#[derive(Debug, Subcommand)]
pub enum ReleaseNoteCommand {
    /// List release notes, newest first
    List(ReleaseNoteList),
    /// Show a release note and the releases it covers
    #[command(alias = "v")]
    View(ReleaseNoteView),
    /// Create a release note for one or more releases
    ///
    /// Name the releases with --release, or a range with --from-release and
    /// --to-release. A range follows creation date, not version order. Without
    /// --content or --content-file, Linear may write the text itself.
    #[command(after_long_help = LINEAR_MARKDOWN)]
    Create(ReleaseNoteCreate),
    /// Change a release note's title, text or releases
    ///
    /// Each flag replaces what it names: --content the whole text, and
    /// --release or a range all the releases the note covers now. A range
    /// follows creation date, not version order.
    #[command(after_long_help = LINEAR_MARKDOWN)]
    Update(ReleaseNoteUpdate),
    /// Delete a release note
    Delete(ReleaseNoteDelete),
}

#[derive(Debug, Args)]
pub struct ReleaseNoteList {
    /// Show this release pipeline's notes (ID, slug, or name)
    #[arg(long, value_parser = NonBlank)]
    pub pipeline: Option<String>,
    /// Show the notes that cover this release (ID, name, or version)
    #[arg(long, value_parser = NonBlank)]
    pub release: Option<String>,
    /// Maximum number of release notes to show (a number or `all`)
    #[arg(long, value_parser = super::limit::parse, default_value = "50")]
    pub limit: super::Limit,
    /// Print JSON
    #[arg(long, short)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ReleaseNoteView {
    /// Release note ID or slug
    #[arg(value_name = "RELEASE_NOTE", value_parser = NonBlank)]
    pub id: String,
    /// Print the Markdown source of the text and nothing else
    #[arg(long, conflicts_with_all = ["json", "web"])]
    pub raw: bool,
    /// Open the release note in the browser
    #[arg(long, short, conflicts_with = "json")]
    pub web: bool,
    /// Print JSON
    #[arg(long, short)]
    pub json: bool,
    /// Do not page long output
    #[arg(long)]
    pub no_pager: bool,
}

/// The releases a note covers: named one by one, or as a range.
#[derive(Debug, Args)]
pub struct CoveredReleases {
    /// Release the note covers (ID, name, or version); repeatable
    #[arg(long, value_parser = NonBlank, conflicts_with_all = ["from_release", "to_release"])]
    pub release: Vec<String>,
    /// First release created in a range the note covers (ID, name, or version)
    #[arg(long, value_name = "RELEASE", value_parser = NonBlank, requires = "to_release")]
    pub from_release: Option<String>,
    /// Last release created in the range (ID, name, or version)
    #[arg(long, value_name = "RELEASE", value_parser = NonBlank, requires = "from_release")]
    pub to_release: Option<String>,
}

#[derive(Debug, Args)]
#[command(
    override_usage = "linear release-note create [OPTIONS] --pipeline <PIPELINE> <--release <RELEASE>|--from-release <RELEASE> --to-release <RELEASE>>"
)]
#[command(group(ArgGroup::new("covered").required(true).multiple(true)
    .args(["release", "from_release", "to_release"])))]
pub struct ReleaseNoteCreate {
    /// Release pipeline the note belongs to (ID, slug, or name)
    #[arg(long, value_parser = NonBlank)]
    pub pipeline: String,
    #[command(flatten)]
    pub releases: CoveredReleases,
    /// Release note title
    #[arg(long, short, value_parser = NonBlank)]
    pub title: Option<String>,
    /// Release note text, in Markdown
    #[arg(long, short, value_name = "MARKDOWN", value_parser = NonBlank)]
    pub content: Option<String>,
    /// Read the text from a Markdown file (- for stdin)
    #[arg(long, short = 'f', value_name = "FILE", value_hint = ValueHint::FilePath, conflicts_with = "content")]
    pub content_file: Option<TextSource>,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
#[command(override_usage = "linear release-note update [OPTIONS] <RELEASE_NOTE>")]
#[command(group(ArgGroup::new("changes").required(true).multiple(true)
    .args(["title", "content", "content_file", "release", "from_release", "to_release"])))]
pub struct ReleaseNoteUpdate {
    /// Release note ID or slug
    #[arg(value_name = "RELEASE_NOTE", value_parser = NonBlank)]
    pub id: String,
    /// New title
    #[arg(long, short, value_parser = NonBlank)]
    pub title: Option<String>,
    /// New text, in Markdown
    #[arg(long, short, value_name = "MARKDOWN", value_parser = NonBlank)]
    pub content: Option<String>,
    /// Read the new text from a Markdown file (- for stdin)
    #[arg(long, short = 'f', value_name = "FILE", value_hint = ValueHint::FilePath, conflicts_with = "content")]
    pub content_file: Option<TextSource>,
    #[command(flatten)]
    pub releases: CoveredReleases,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct ReleaseNoteDelete {
    /// Release note ID or slug
    #[arg(value_name = "RELEASE_NOTE", value_parser = NonBlank)]
    pub id: String,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}
