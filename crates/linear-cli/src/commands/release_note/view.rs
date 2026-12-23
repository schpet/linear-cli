//! `release-note view`: one release note, as Markdown or JSON.
use chrono::{DateTime, TimeZone, Utc};

use crate::cli::release_note::ReleaseNoteView;
use crate::client::LinearClient;
use crate::commands::json;
use crate::commands::relative_time::ago;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::release_note::{
    GetReleaseNote, ReleaseNoteDetails, ReleaseNoteGenerationStatus,
};
use crate::platform::view_footer::Linked;

pub fn run(ctx: &Ctx, args: &ReleaseNoteView) -> Result<()> {
    view(ctx, args).context("Failed to view release note")
}

fn view(ctx: &Ctx, args: &ReleaseNoteView) -> Result<()> {
    super::check_reference(&args.id)?;
    let client = ctx.client()?;
    if args.web {
        let note = ctx.spin(true, super::look_up(client, &args.id))?;
        return ctx.open_url(&note.url, false);
    }
    let note = ctx.spin(!args.json && !args.raw, fetch(client, &args.id))?;
    if args.json {
        return ctx.print(json::render(&note));
    }
    if args.raw {
        return match text(&note) {
            Some(text) => ctx.print(format!("{text}\n")),
            None => Ok(()),
        };
    }
    let markdown = markdown(&note, Utc::now(), &chrono::Local);
    ctx.show_markdown_view(&markdown, !args.no_pager, Linked::ReleaseNote, &note.url)
}

async fn fetch(client: &LinearClient, id: &str) -> Result<ReleaseNoteDetails> {
    let data: GetReleaseNote = client
        .query(IdVariables { id: id.to_owned() })
        .await
        .map_err(|failure| failure.or_not_found("Release note", id))?;
    data.release_note
        .ok_or_else(|| Error::not_found("Release note", id))
}

fn text(note: &ReleaseNoteDetails) -> Option<&str> {
    note.document_content
        .as_ref()
        .and_then(|document| document.content.as_deref())
        .filter(|content| !content.is_empty())
}

fn markdown<Tz: TimeZone>(note: &ReleaseNoteDetails, now: DateTime<Utc>, zone: &Tz) -> String {
    let mut lines = vec![
        format!("# {}", super::label(note.title.as_deref(), &note.slug_id)),
        String::new(),
        format!("**Slug:** {}", note.slug_id),
        format!("**URL:** {}", note.url),
        format!("**Pipeline:** {}", note.pipeline.name),
    ];
    if !note.releases.is_empty() {
        let releases: Vec<_> = note.releases.iter().map(super::release_label).collect();
        lines.push(format!("**Releases:** {}", releases.join(", ")));
    }
    lines.push(format!(
        "**Created:** {}",
        ago(note.created_at.0, now, zone)
    ));
    lines.push(format!(
        "**Updated:** {}",
        ago(note.updated_at.0, now, zone)
    ));
    let pending = note.generation_status == Some(ReleaseNoteGenerationStatus::Pending);
    lines.push(String::new());
    lines.push(match text(note) {
        Some(text) => text.to_owned(),
        None if pending => "_Linear is still writing this release note._".to_owned(),
        None => "_This release note has no text yet._".to_owned(),
    });
    lines.join("\n")
}
