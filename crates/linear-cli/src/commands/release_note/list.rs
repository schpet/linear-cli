//! `release-note list`: release notes, newest first, as a table or JSON.
use std::time::SystemTime;

use crate::cli::Limit;
use crate::cli::release_note::ReleaseNoteList;
use crate::client::LinearClient;
use crate::commands::json;
use crate::commands::relative_time::ago;
use crate::commands::table::{Cell, Column, Table};
use crate::ctx::Ctx;
use crate::error::{Result, ResultExt};
use crate::graphql::operations::initiative::IDComparator;
use crate::graphql::operations::release::ReleasePipelineFilter;
use crate::graphql::operations::release_note::{
    ListReleaseNotes, ListReleaseNotesVariables, ListedReleaseNote, ReleaseNoteFilter,
    ReleaseNoteReleaseFilter,
};
use crate::graphql::pagination::{self, Page};
use crate::platform::style;
use crate::refs;

pub fn run(ctx: &Ctx, args: &ReleaseNoteList) -> Result<()> {
    list(ctx, args).context("Failed to list release notes")
}

fn list(ctx: &Ctx, args: &ReleaseNoteList) -> Result<()> {
    let client = ctx.client()?;
    let notes = ctx.spin(!args.json, async {
        let filter = filter(client, args).await?;
        fetch(client, filter, args.limit).await
    })?;
    if args.json {
        ctx.print(json::render(&notes))
    } else if notes.is_empty() {
        ctx.print("No release notes found.\n")
    } else {
        ctx.print(table(&notes, SystemTime::now()).render_for(ctx))
    }
}

async fn filter(
    client: &LinearClient,
    args: &ReleaseNoteList,
) -> Result<Option<ReleaseNoteFilter>> {
    let pipeline = match &args.pipeline {
        Some(pipeline) => Some(refs::release_pipeline::resolve(client, pipeline).await?),
        None => None,
    };
    let release = match &args.release {
        Some(release) => Some(ReleaseNoteReleaseFilter {
            id: equal(refs::release::resolve(client, release, pipeline.as_ref()).await?),
        }),
        None => None,
    };
    let pipeline = pipeline.map(|pipeline| ReleasePipelineFilter {
        id: equal(pipeline.id),
    });
    Ok(
        (pipeline.is_some() || release.is_some())
            .then_some(ReleaseNoteFilter { pipeline, release }),
    )
}

fn equal(id: String) -> IDComparator {
    IDComparator {
        eq: Some(cynic::Id::new(id)),
    }
}

async fn fetch(
    client: &LinearClient,
    filter: Option<ReleaseNoteFilter>,
    limit: Limit,
) -> Result<Vec<ListedReleaseNote>> {
    pagination::collect(limit.max(), |after, first| {
        let variables = ListReleaseNotesVariables {
            filter: filter.clone(),
            first,
            after,
        };
        async move {
            let data: ListReleaseNotes = client.query(variables).await?;
            Ok(Page {
                nodes: data.release_notes.nodes,
                page_info: data.release_notes.page_info,
            })
        }
    })
    .await
}

/// `1.4`, or `1.2 to 1.4 (3)` for a note that covers several releases.
fn releases(note: &ListedReleaseNote) -> String {
    let short = |release: &super::NotedRelease| {
        release
            .version
            .clone()
            .filter(|version| !version.is_empty())
            .unwrap_or_else(|| release.name.clone())
    };
    match (&note.first_release, &note.last_release) {
        (Some(first), Some(last)) if first.id != last.id => {
            format!(
                "{} to {} ({})",
                short(first),
                short(last),
                note.release_count
            )
        }
        (Some(only), _) | (None, Some(only)) => short(only),
        (None, None) => "-".to_owned(),
    }
}

fn table(notes: &[ListedReleaseNote], now: SystemTime) -> Table {
    let mut table = Table::new([
        Column::fixed("SLUG"),
        Column::flexible("TITLE"),
        Column::flexible("PIPELINE").droppable(1),
        Column::flexible("RELEASES").droppable(3),
        Column::fixed("UPDATED").droppable(2),
    ]);
    for note in notes {
        table.row([
            Cell::from(note.slug_id.as_str()),
            Cell::from(
                note.title
                    .as_deref()
                    .filter(|title| !title.is_empty())
                    .unwrap_or("(untitled)"),
            ),
            Cell::from(note.pipeline.name.as_str()),
            Cell::from(releases(note)),
            Cell::styled(
                ago(note.updated_at.0, now.into(), &chrono::Local),
                style::gray,
            ),
        ]);
    }
    table
}
