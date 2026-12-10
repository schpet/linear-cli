//! `project-update update`: edit a project status update.
use crate::cli::project_update::StatusUpdateEdit;
use crate::commands::status_update::{self, Kind};
use crate::ctx::Ctx;
use crate::error::{Result, ResultExt};

pub fn run(ctx: &Ctx, args: &StatusUpdateEdit) -> Result<()> {
    status_update::edit(ctx, Kind::Project, args).context("Failed to update project update")
}
