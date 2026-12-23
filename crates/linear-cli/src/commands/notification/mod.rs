//! `linear notification`: the viewer's inbox.
mod change;
mod list;

use chrono::Utc;

use crate::cli::notification::NotificationCommand;
use crate::ctx::Ctx;
use crate::error::Result;

pub fn run(ctx: &Ctx, command: &NotificationCommand) -> Result<()> {
    match command {
        NotificationCommand::List(args) => list::run(ctx, args),
        NotificationCommand::Read(target) => change::read(ctx, target, Utc::now()),
        NotificationCommand::Unread(target) => change::unread(ctx, target),
        NotificationCommand::Snooze(args) => change::snooze(ctx, args, Utc::now()),
        NotificationCommand::Unsnooze(target) => change::unsnooze(ctx, target),
        NotificationCommand::Archive(target) => change::archive(ctx, target),
        NotificationCommand::Unarchive(target) => change::unarchive(ctx, target),
    }
}
