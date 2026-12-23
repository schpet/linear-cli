use clap::{ArgGroup, Args, Subcommand};

use super::values::{IssueRef, NonBlank};

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct Attachment {
    #[command(subcommand)]
    pub command: AttachmentCommand,
}

#[derive(Debug, Subcommand)]
pub enum AttachmentCommand {
    /// List the attachments and links in an issue's sidebar
    List(AttachmentList),
    /// Change an attachment's title or subtitle
    Update(AttachmentUpdate),
    /// Delete an attachment from its issue
    ///
    /// Removes the entry from the issue's sidebar. No command brings it back.
    /// Files shown inside an issue's text or a comment are not attachments.
    Delete(AttachmentDelete),
}

#[derive(Debug, Args)]
pub struct AttachmentList {
    /// Issue ID like ENG-123, a URL, @git or @jj
    pub issue: IssueRef,
    /// Maximum number of attachments to show (a number or `all`)
    #[arg(long, value_parser = super::limit::parse, default_value = "all")]
    pub limit: super::Limit,
    /// Print JSON
    #[arg(long, short)]
    pub json: bool,
}

#[derive(Debug, Args)]
#[command(override_usage = "linear attachment update [OPTIONS] <ATTACHMENT>")]
#[command(group(ArgGroup::new("changes").required(true).multiple(true)
    .args(["title", "subtitle", "clear_subtitle"])))]
pub struct AttachmentUpdate {
    /// Attachment ID, as `linear attachment list` prints it
    #[arg(value_name = "ATTACHMENT", value_parser = super::values::attachment_id)]
    pub id: String,
    /// New title
    #[arg(long, short, value_parser = NonBlank)]
    pub title: Option<String>,
    /// New subtitle
    #[arg(long, value_parser = NonBlank)]
    pub subtitle: Option<String>,
    /// Remove the subtitle
    #[arg(long, conflicts_with = "subtitle")]
    pub clear_subtitle: bool,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct AttachmentDelete {
    /// Attachment ID, as `linear attachment list` prints it
    #[arg(value_name = "ATTACHMENT", value_parser = super::values::attachment_id, conflicts_with_all = ["bulk", "bulk_file", "bulk_stdin"])]
    pub id: Option<String>,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub bulk: super::BulkArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}
