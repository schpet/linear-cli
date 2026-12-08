//! `hook trust`: show a project hook and record the user's decision.
use crate::cli::hook::HookTrust;
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::hook::Origin;
use crate::hook::trust::{self, Decision, shown};
use crate::platform::prompt::Choice;

/// Reports the notes about unknown operations, and fails on a problem with
/// this hook or one that hides which hooks there are. Other hooks' problems
/// are reported as warnings.
pub fn run(ctx: &Ctx, args: &HookTrust) -> Result<()> {
    let id = &args.id;
    let config = ctx.hook_config();
    for note in &config.notes {
        ctx.eprint(format!("Note: {note}.\n"))?;
    }
    if let Some(problem) = config
        .problems
        .iter()
        .find(|problem| problem.id.as_ref().is_none_or(|other| other == id))
    {
        return Err(problem.error());
    }
    for problem in &config.problems {
        ctx.eprint(format!("Warning: {}\n", problem.message))?;
    }
    let hook = ctx
        .hooks()
        .iter()
        .find(|hook| &hook.id == id)
        .ok_or_else(|| {
            let ids = ctx
                .hooks()
                .iter()
                .map(|hook| hook.id.as_str())
                .collect::<Vec<_>>();
            let hint = if ids.is_empty() {
                "No hooks are configured here.".to_owned()
            } else {
                format!("Configured hooks: {}.", ids.join(", "))
            };
            Error::invalid(format!("No hook {id}")).with_hint(hint)
        })?;
    let Origin::Project { config, checkout } = &hook.origin else {
        return Err(Error::invalid(format!(
            "Hook {id} is in your global config; global hooks are always trusted"
        )));
    };
    if !ctx.interactive() {
        return Err(Error::invalid(format!(
            "`linear hook trust {id}` asks for a decision, so it needs a terminal"
        ))
        .with_hint("The user must run it themselves; an agent cannot trust a hook."));
    }
    let store = ctx.hook_store().ok_or_else(|| {
        Error::new("Could not determine where to keep trust decisions")
            .with_hint("Set HOME (or XDG_CONFIG_HOME).")
    })?;
    let bundle = trust::bundle(hook)?;
    let ops = hook.ops();
    let root = hook.program.parent().map_or_else(String::new, shown);
    let mut summary = format!(
        "Hook {id}\n  declared in: {}\n  {}: {}\n  on: {ops}\n  files in {root}:\n",
        shown(config),
        hook.phase.name(),
        shown(&hook.program),
    );
    for file in &bundle.files {
        summary.push_str(&format!("    {}\n", shown(file)));
    }
    summary.push_str(&format!("  digest: {}\n", bundle.digest));
    ctx.eprint(summary)?;
    let decision = ctx.prompter()?.select(
        "Run this hook on these writes?",
        vec![
            Choice::new("Approve", Decision::Approve),
            Choice::new(
                "Decline: skip it, with a note on each write",
                Decision::Decline,
            ),
        ],
    )?;
    store.record(checkout, config, id, &bundle.digest, decision)?;
    let verb = match decision {
        Decision::Approve => "Approved",
        Decision::Decline => "Declined",
    };
    ctx.print(crate::commands::outcome::done(verb, "hook", id, None))
}
