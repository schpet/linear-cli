use chrono::{DateTime, Utc};
use clap::{Args, Subcommand};

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct Notification {
    #[command(subcommand)]
    pub command: NotificationCommand,
}

#[derive(Debug, Subcommand)]
pub enum NotificationCommand {
    /// List the notifications in your inbox, newest first
    List(NotificationList),
    /// Mark a notification as read
    Read(NotificationTarget),
    /// Mark a notification as unread
    Unread(NotificationTarget),
    /// Hide a notification from your inbox until a later time
    Snooze(NotificationSnooze),
    /// Bring a snoozed notification back to your inbox now
    Unsnooze(NotificationTarget),
    /// Archive a notification
    Archive(NotificationTarget),
    /// Bring an archived notification back to your inbox
    Unarchive(NotificationTarget),
}

#[derive(Debug, Args)]
pub struct NotificationList {
    /// Show only unread notifications
    #[arg(long)]
    pub unread: bool,
    /// Also show archived notifications
    #[arg(long)]
    pub include_archived: bool,
    /// Maximum number of notifications to show (a number or `all`)
    #[arg(long, value_parser = super::limit::parse, default_value = "50")]
    pub limit: super::Limit,
    /// Print JSON
    #[arg(long, short)]
    pub json: bool,
}

/// One notification, or several with the --bulk flags.
#[derive(Debug, Args)]
pub struct NotificationTarget {
    /// Notification ID, as `linear notification list` prints it
    #[arg(value_name = "NOTIFICATION", value_parser = super::values::notification_id, conflicts_with_all = ["bulk", "bulk_file", "bulk_stdin"])]
    pub id: Option<String>,
    #[command(flatten)]
    pub bulk: super::BulkArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct NotificationSnooze {
    /// When to bring it back: a YYYY-MM-DD date (midnight UTC) or a date-time like 2099-01-31T09:00:00Z
    #[arg(long, value_name = "TIME", required = true, value_parser = super::values::date_or_datetime)]
    pub until: DateTime<Utc>,
    #[command(flatten)]
    pub target: NotificationTarget,
}
