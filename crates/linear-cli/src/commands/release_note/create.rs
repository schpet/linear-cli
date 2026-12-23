//! `release-note create`: one release note, for listed releases or a range.
use crate::cli::release_note::ReleaseNoteCreate;
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::release_note::{
    CreateReleaseNote, CreateReleaseNoteVariables, ReleaseNoteCreateInput,
};
use crate::hook::Op;
use crate::refs;

pub fn run(ctx: &Ctx, args: &ReleaseNoteCreate) -> Result<()> {
    create(ctx, args).context("Failed to create release note")
}

fn create(ctx: &Ctx, args: &ReleaseNoteCreate) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::ReleaseNoteCreate], &[])?;
    let content = super::content(args.content.as_ref(), args.content_file.as_ref())?;
    let client = ctx.client()?;
    let (pipeline_id, covered) = ctx.spin(true, async {
        let pipeline = refs::release_pipeline::resolve(client, &args.pipeline).await?;
        let covered = super::resolve_releases(client, &args.releases, Some(&pipeline)).await?;
        Ok::<_, Error>((pipeline.id, covered))
    })?;
    let variables = CreateReleaseNoteVariables {
        input: ReleaseNoteCreateInput {
            pipeline_id,
            title: args.title.clone(),
            content,
            release_ids: covered.release_ids,
            range_from_release_id: covered.range_from,
            range_to_release_id: covered.range_to,
        },
    };
    let Some(write) = crate::hook::prepare::<CreateReleaseNote>(ctx, &args.hook, variables)? else {
        return Ok(());
    };
    let note = ctx.spin(true, async {
        let data: CreateReleaseNote = client
            .mutate(write)
            .await
            .map_err(|failure| failure.into_create_error("release note"))?;
        if !data.release_note_create.success {
            return Err(Error::new("Linear did not create the release note"));
        }
        Ok(data.release_note_create.release_note)
    })?;
    super::report_generation(ctx, &note)?;
    ctx.print(outcome::done(
        "Created",
        "release note",
        &super::label(note.title.as_deref(), &note.slug_id),
        Some(&note.url),
    ))
}
