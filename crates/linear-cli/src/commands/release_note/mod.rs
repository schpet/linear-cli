//! `linear release-note`: the notes of release pipelines.
mod create;
mod delete;
mod list;
mod update;
mod view;

use crate::cli::release_note::{CoveredReleases, ReleaseNoteCommand};
use crate::cli::values::TextSource;
use crate::client::LinearClient;
use crate::commands::text_input;
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::release_note::{
    GetReleaseNoteTitle, NotedRelease, ReleaseNoteGenerationStatus, ReleaseNoteTitle,
};
use crate::refs::{self, release_pipeline::Pipeline};

pub fn run(ctx: &Ctx, command: &ReleaseNoteCommand) -> Result<()> {
    match command {
        ReleaseNoteCommand::List(args) => list::run(ctx, args),
        ReleaseNoteCommand::View(args) => view::run(ctx, args),
        ReleaseNoteCommand::Create(args) => create::run(ctx, args),
        ReleaseNoteCommand::Update(args) => update::run(ctx, args),
        ReleaseNoteCommand::Delete(args) => delete::run(ctx, args),
    }
}

/// Refuses a Linear URL where a release note ID or slug is expected, before
/// any request.
fn check_reference(input: &str) -> Result<()> {
    refs::reject_linear_url(input, "a release note ID or slug")
}

/// The release note `input` (a UUID or slug ID) names.
async fn look_up(client: &LinearClient, input: &str) -> Result<ReleaseNoteTitle> {
    let data: GetReleaseNoteTitle = client
        .query(IdVariables {
            id: input.to_owned(),
        })
        .await
        .map_err(|failure| failure.or_not_found("Release note", input))?;
    data.release_note
        .ok_or_else(|| Error::not_found("Release note", input))
}

/// How a release note is named: its title, or its slug when it has none.
fn label(title: Option<&str>, slug_id: &str) -> String {
    match title.filter(|title| !title.is_empty()) {
        Some(title) => title.to_owned(),
        None => format!("{slug_id} (untitled)"),
    }
}

/// `Name (version)`, or the name alone when the version adds nothing.
fn release_label(release: &NotedRelease) -> String {
    match release.version.as_deref() {
        Some(version) if !version.is_empty() && version != release.name => {
            format!("{} ({version})", release.name)
        }
        _ => release.name.clone(),
    }
}

/// The releases a note is to cover, in the fields Linear takes them in.
#[derive(Default)]
struct Covered {
    release_ids: Option<Vec<String>>,
    range_from: Option<String>,
    range_to: Option<String>,
}

/// Resolves the releases among those of `pipeline`; without one, all must be
/// UUIDs, which are taken as given.
async fn resolve_releases(
    client: &LinearClient,
    releases: &CoveredReleases,
    pipeline: Option<&Pipeline>,
) -> Result<Covered> {
    let mut covered = Covered::default();
    for release in &releases.release {
        let id = refs::release::resolve(client, release, pipeline).await?;
        let ids = covered.release_ids.get_or_insert_default();
        // A release named twice, by name and by version, counts once.
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if let Some(release) = &releases.from_release {
        covered.range_from = Some(refs::release::resolve(client, release, pipeline).await?);
    }
    if let Some(release) = &releases.to_release {
        covered.range_to = Some(refs::release::resolve(client, release, pipeline).await?);
    }
    Ok(covered)
}

/// The text from `--content` or `--content-file`. An empty file is an error:
/// left out of a create, Linear could write the text itself, and an update
/// would leave the old text in place, neither of which was asked for.
fn content(text: Option<&String>, source: Option<&TextSource>) -> Result<Option<String>> {
    if let Some(text) = text {
        return Ok(Some(text.clone()));
    }
    let Some(source) = source else {
        return Ok(None);
    };
    let text = text_input::read_source(source).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::new(format!("File not found: {source}"))
        } else {
            Error::new(format!("Failed to read {source}: {error}")).with_source(error)
        }
    })?;
    if text.is_none() {
        return Err(Error::invalid(format!("No release note text in {source}"))
            .with_hint("Leave out --content-file to send no text."));
    }
    Ok(text)
}

/// Says that the text is not final yet when Linear is writing it.
fn report_generation(ctx: &Ctx, note: &ReleaseNoteTitle) -> Result<()> {
    if note.generation_status == Some(ReleaseNoteGenerationStatus::Pending) {
        ctx.eprint("Linear is still writing the text of this release note.\n")?;
    }
    Ok(())
}
