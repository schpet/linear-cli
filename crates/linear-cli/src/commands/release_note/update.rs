//! `release-note update`: change the given fields of one release note.
use crate::cli::release_note::{CoveredReleases, ReleaseNoteUpdate};
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::release_note::{
    ReleaseNoteUpdateInput, UpdateReleaseNote, UpdateReleaseNoteVariables,
};
use crate::hook::Op;
use crate::refs::{self, release_pipeline::Pipeline};

pub fn run(ctx: &Ctx, args: &ReleaseNoteUpdate) -> Result<()> {
    update(ctx, args).context("Failed to update release note")
}

fn update(ctx: &Ctx, args: &ReleaseNoteUpdate) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::ReleaseNoteUpdate], &[])?;
    super::check_reference(&args.id)?;
    let content = super::content(args.content.as_ref(), args.content_file.as_ref())?;
    let client = ctx.client()?;
    let (id, covered) = ctx.spin(true, async {
        // The write names the note by UUID, whatever the user gave. A release
        // name means one of the note's own pipeline, so it needs the note too.
        let (id, pipeline) = if refs::is_linear_uuid(&args.id) && !names_a_release(&args.releases) {
            (args.id.to_ascii_lowercase(), None)
        } else {
            let note = super::look_up(client, &args.id).await?;
            let pipeline = Pipeline {
                id: note.pipeline.id.into_inner(),
                name: note.pipeline.name,
            };
            (note.id.into_inner(), Some(pipeline))
        };
        let covered = super::resolve_releases(client, &args.releases, pipeline.as_ref()).await?;
        Ok::<_, Error>((id, covered))
    })?;
    let variables = UpdateReleaseNoteVariables {
        id,
        input: ReleaseNoteUpdateInput {
            title: args.title.clone(),
            content,
            release_ids: covered.release_ids,
            range_from_release_id: covered.range_from,
            range_to_release_id: covered.range_to,
        },
    };
    let Some(write) = crate::hook::prepare::<UpdateReleaseNote>(ctx, &args.hook, variables)? else {
        return Ok(());
    };
    let note = ctx.spin(true, async {
        let data: UpdateReleaseNote = client.mutate(write).await.map_err(|failure| {
            // A release can be what is missing; Linear's message says so.
            if failure.is_missing_entity("ReleaseNote") {
                Error::not_found("Release note", &args.id)
            } else {
                Error::from(failure)
            }
        })?;
        if !data.release_note_update.success {
            return Err(Error::new("Linear did not update the release note"));
        }
        Ok(data.release_note_update.release_note)
    })?;
    ctx.print(outcome::done(
        "Updated",
        "release note",
        &super::label(note.title.as_deref(), &note.slug_id),
        Some(&note.url),
    ))
}

/// Whether any of `releases` is given by name or version, not by UUID.
fn names_a_release(releases: &CoveredReleases) -> bool {
    releases
        .release
        .iter()
        .chain(&releases.from_release)
        .chain(&releases.to_release)
        .any(|release| !refs::is_linear_uuid(release))
}
