//! The final question before a destructive action, or before sending content
//! that was typed at a prompt or in the editor. A dry run sends nothing, so
//! it asks nothing: every write's question goes through [`asks`].
use crate::cli::HookArgs;
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::Result;

/// Whether the command asks before its writes: not with `--yes` (`yes`),
/// and never on a dry run.
pub fn asks(yes: bool, hook: &HookArgs) -> bool {
    !yes && !hook.dry_run
}

/// Fails before any lookup when the command will ask and cannot, with no
/// terminal or with prompts turned off.
pub fn require_terminal(ctx: &Ctx, yes: bool, hook: &HookArgs) -> Result<()> {
    if asks(yes, hook) {
        ctx.require_tty("for confirmation", "--yes")?;
    }
    Ok(())
}

/// Whether the command goes ahead: at once when it [`asks`] nothing, or on a
/// yes at a question that defaults to no, so a stray Enter never deletes
/// anything or sends a half-finished draft. A no reports the cancellation.
/// Commands whose content comes entirely from flags do not ask before
/// creating or updating.
pub fn proceed(ctx: &Ctx, yes: bool, hook: &HookArgs, question: &str) -> Result<bool> {
    if !asks(yes, hook) || ctx.confirm(question, "--yes")? {
        return Ok(true);
    }
    outcome::canceled(ctx)?;
    Ok(false)
}
