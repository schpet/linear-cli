//! What `notification read`, `unread`, `snooze`, `unsnooze`, `archive` and
//! `unarchive` share: one notification, or several with a summary. None of
//! them loses more than a read or snooze time, so nothing is asked first.
use std::collections::HashSet;

use chrono::{DateTime, TimeDelta, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::cli::notification::{NotificationSnooze, NotificationTarget};
use crate::cli::values::notification_id;
use crate::client::LinearClient;
use crate::commands::bulk::{self, BulkInput, BulkOutcome, BulkResult, Found, Skipped, Verb};
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::edit::Edit;
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::notification::{
    ArchiveNotification, NotificationArchivePayload, NotificationUpdateInput,
    UnarchiveNotification, UpdateNotification, UpdateNotificationVariables,
};
use crate::graphql::scalars;
use crate::hook::{Covered, Prepared};

/// A mutation that changes one notification.
trait Change:
    Covered<Variables: Serialize> + cynic::MutationBuilder<Self::Variables> + DeserializeOwned
{
    /// Whether Linear did it, and the notification's title when it sent one.
    fn reply(self) -> (bool, Option<String>);
}

impl Change for UpdateNotification {
    fn reply(self) -> (bool, Option<String>) {
        let payload = self.notification_update;
        (payload.success, Some(payload.notification.title))
    }
}

impl Change for ArchiveNotification {
    fn reply(self) -> (bool, Option<String>) {
        archived(self.notification_archive)
    }
}

impl Change for UnarchiveNotification {
    fn reply(self) -> (bool, Option<String>) {
        archived(self.notification_unarchive)
    }
}

fn archived(payload: NotificationArchivePayload) -> (bool, Option<String>) {
    (payload.success, payload.entity.map(|entity| entity.title))
}

/// How a change is reported.
struct Wording {
    /// For several, as in `Successfully marked as read 3 notifications`.
    verb: Verb,
    /// For one, as in `Marked notification <title> as read`.
    done: &'static str,
    suffix: String,
}

impl Wording {
    fn new(verb: Verb, done: &'static str, suffix: impl Into<String>) -> Self {
        Self {
            verb,
            done,
            suffix: suffix.into(),
        }
    }
}

pub fn read(ctx: &Ctx, target: &NotificationTarget, now: DateTime<Utc>) -> Result<()> {
    let verb = Verb {
        present: "mark as read",
        past: "marked as read",
    };
    let input = NotificationUpdateInput {
        read_at: Edit::Set(scalars::DateTime(now)),
        ..Default::default()
    };
    update(
        ctx,
        target,
        input,
        &Wording::new(verb, "Marked", " as read"),
    )
}

pub fn unread(ctx: &Ctx, target: &NotificationTarget) -> Result<()> {
    let verb = Verb {
        present: "mark as unread",
        past: "marked as unread",
    };
    let input = NotificationUpdateInput {
        read_at: Edit::Clear,
        ..Default::default()
    };
    update(
        ctx,
        target,
        input,
        &Wording::new(verb, "Marked", " as unread"),
    )
}

pub fn snooze(ctx: &Ctx, args: &NotificationSnooze, now: DateTime<Utc>) -> Result<()> {
    if args.until <= now {
        let tomorrow = (now + TimeDelta::days(1)).format("%Y-%m-%dT09:00:00Z");
        return Err(Error::invalid("The snooze time is in the past")
            .with_hint(format!("Pass a later --until, such as {tomorrow}.")));
    }
    let verb = Verb {
        present: "snooze",
        past: "snoozed",
    };
    let input = NotificationUpdateInput {
        snoozed_until_at: Edit::Set(scalars::DateTime(args.until)),
        ..Default::default()
    };
    let suffix = format!(" until {}", args.until.format("%Y-%m-%d %H:%M UTC"));
    update(
        ctx,
        &args.target,
        input,
        &Wording::new(verb, "Snoozed", suffix),
    )
}

pub fn unsnooze(ctx: &Ctx, target: &NotificationTarget) -> Result<()> {
    let verb = Verb {
        present: "unsnooze",
        past: "unsnoozed",
    };
    let input = NotificationUpdateInput {
        snoozed_until_at: Edit::Clear,
        ..Default::default()
    };
    update(ctx, target, input, &Wording::new(verb, "Unsnoozed", ""))
}

pub fn archive(ctx: &Ctx, target: &NotificationTarget) -> Result<()> {
    let verb = Verb {
        present: "archive",
        past: "archived",
    };
    let wording = Wording::new(verb, "Archived", "");
    run::<ArchiveNotification>(ctx, target, &wording, |id| IdVariables { id })
}

pub fn unarchive(ctx: &Ctx, target: &NotificationTarget) -> Result<()> {
    let verb = Verb {
        present: "unarchive",
        past: "unarchived",
    };
    let wording = Wording::new(verb, "Unarchived", "");
    run::<UnarchiveNotification>(ctx, target, &wording, |id| IdVariables { id })
}

fn update(
    ctx: &Ctx,
    target: &NotificationTarget,
    input: NotificationUpdateInput,
    wording: &Wording,
) -> Result<()> {
    run::<UpdateNotification>(ctx, target, wording, |id| UpdateNotificationVariables {
        id,
        input: input.clone(),
    })
}

fn run<M: Change>(
    ctx: &Ctx,
    target: &NotificationTarget,
    wording: &Wording,
    variables: impl Fn(String) -> M::Variables,
) -> Result<()> {
    change::<M>(ctx, target, wording, variables)
        .context(format!("Failed to {} notification", wording.verb.present))
}

fn change<M: Change>(
    ctx: &Ctx,
    target: &NotificationTarget,
    wording: &Wording,
    variables: impl Fn(String) -> M::Variables,
) -> Result<()> {
    crate::hook::preflight(ctx, &target.hook, &[M::OP], &[])?;
    let input = BulkInput::from(&target.bulk);
    if input.requested() {
        return several::<M>(ctx, target, &input, wording, variables);
    }
    let id = target.id.as_deref().ok_or_else(|| {
        Error::invalid("Notification ID required")
            .with_hint("Use --bulk for multiple notifications.")
    })?;
    let client = ctx.client()?;
    let Some(write) = crate::hook::prepare::<M>(ctx, &target.hook, variables(id.to_owned()))?
    else {
        return Ok(());
    };
    let title = ctx.spin(true, submit(client, write, id))?;
    ctx.print(outcome::done(
        wording.done,
        "notification",
        &format!("{}{}", title.as_deref().unwrap_or(id), wording.suffix),
        None,
    ))
}

fn several<M: Change>(
    ctx: &Ctx,
    target: &NotificationTarget,
    input: &BulkInput<'_>,
    wording: &Wording,
    variables: impl Fn(String) -> M::Variables,
) -> Result<()> {
    let ids = bulk::collect_ids(input, &mut std::io::stdin().lock())?;
    if ids.is_empty() {
        return Err(Error::new("No notification IDs provided"));
    }
    let mut found = Vec::new();
    let mut missing = Vec::new();
    let mut seen = HashSet::new();
    for original in ids {
        match notification_id(&original) {
            // Listed twice, once in upper and once in lower case.
            Ok(id) if !seen.insert(id.clone()) => {}
            Ok(id) => found.push(Found {
                name: original.clone(),
                original,
                item: id,
            }),
            Err(reason) => missing.push(Skipped::failed(original, &Error::invalid(reason))),
        }
    }
    // Nothing is looked up or asked, so only what is skipped is announced.
    ctx.eprint(bulk::preview::<String>(
        &[],
        &missing,
        "notification",
        wording.verb,
    ))?;
    if found.is_empty() {
        return Err(bulk::none_found(&missing, "notifications"));
    }
    let client = ctx.client()?;
    let Some((items, approval)) = bulk::prepare(
        ctx,
        &target.hook,
        found,
        &missing,
        "notification",
        |batch, id| batch.add::<M>(variables(id.clone())),
    )?
    else {
        return Ok(());
    };
    let items: Vec<_> = items
        .into_iter()
        .map(|(found, pending)| (found, pending.approve(&approval)))
        .collect();
    let mut results = bulk::run(ctx, items, |(found, write)| async move {
        let (name, outcome) = match submit(client, write, &found.item).await {
            Ok(title) => (title, BulkOutcome::Succeeded),
            Err(error) => (None, BulkOutcome::failed(&error)),
        };
        BulkResult {
            id: found.original,
            name,
            outcome,
        }
    })?;
    results.extend(missing.into_iter().map(BulkResult::from));
    bulk::report(ctx, &results, "notification", wording.verb)
}

/// Sends one change. Returns the notification's title, when Linear sent it.
async fn submit<M: Change>(
    client: &LinearClient,
    write: Prepared<M>,
    id: &str,
) -> Result<Option<String>> {
    let data: M = client
        .mutate(write)
        .await
        .map_err(|failure| failure.or_not_found("Notification", id))?;
    let (success, title) = data.reply();
    if !success {
        return Err(Error::new("Linear did not change the notification"));
    }
    Ok(title.filter(|title| !title.is_empty()))
}
