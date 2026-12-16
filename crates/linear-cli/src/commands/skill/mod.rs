//! `linear skill`: the guide that teaches a coding agent to use this CLI, and
//! the small skill file that points an agent at it.
//!
//! The guide ships in the binary, so what an agent reads always matches the
//! commands it can run. The installed skill is a stub that says to run
//! `linear skill show`; it changes only if that instruction does. Skill
//! installation needs no configuration, credentials or network. Guide
//! rendering loads only template preferences, before authentication or dotenv.
use std::collections::BTreeSet;

use crate::cli;
use crate::cli::skill::{Agent, HookAgent, SkillCommand, SkillRemove, SkillSetup, SkillStatus};
use crate::commands::json;
use crate::config::RealFileSource;
use crate::error::{Error, Result};
use crate::platform::output::{self, Stdout};
use crate::templates::TemplateConfig;

mod apply;
mod guide;
mod hooks;
mod plan;
mod report;
mod slots;

#[cfg(test)]
mod tests;

use apply::{Files, RealFiles};
use plan::{Change, State, Step, Stubs};
use report::Action;
use slots::{Layout, Scope, SkillEnv};

/// `guide` is what `show` renders with: the template configuration and the
/// pre-write hook section appended to the guide.
pub fn run(command: &SkillCommand, guide: Option<&(TemplateConfig, String)>) -> Result<()> {
    match command {
        SkillCommand::SessionStart(args) => hooks::session_start(args.agent),
        SkillCommand::Show(args) => {
            let (templates, pre_write_hook_section) =
                guide.expect("show loads template configuration");
            show(args, templates, pre_write_hook_section)
        }
        SkillCommand::Setup(args) => {
            let (stdout, stderr, result) = setup(
                args,
                &SkillEnv::capture()?,
                Stubs::SHIPPED,
                &RealFiles,
                &stamp(),
            )?;
            print(&stdout, &stderr)?;
            result
        }
        SkillCommand::Status(args) => {
            let (stdout, stderr, result) = status(args, &SkillEnv::capture()?, Stubs::SHIPPED)?;
            print(&stdout, &stderr)?;
            result
        }
        SkillCommand::Remove(args) => {
            let (stdout, stderr, result) =
                remove(args, &SkillEnv::capture()?, Stubs::SHIPPED, &RealFiles)?;
            print(&stdout, &stderr)?;
            result
        }
    }
}

/// A command's report for stdout, its notes for stderr, and whether it
/// succeeded. The report is printed either way.
type Outcome = (Vec<u8>, String, Result<()>);

fn print(stdout: &[u8], stderr: &str) -> Result<()> {
    let out = Stdout::new();
    out.write(stdout)?;
    out.flush()?;
    output::eprint(stderr.as_bytes())
}

/// Prints the guide as raw Markdown, without a pager, color or wrapping.
fn show(
    args: &cli::skill::SkillShow,
    templates: &TemplateConfig,
    pre_write_hook_section: &str,
) -> Result<()> {
    let mut rendered = guide::render(&cli::command(), templates, &args.command)?;
    if !pre_write_hook_section.is_empty() {
        rendered = format!("{}\n\n{pre_write_hook_section}", rendered.trim_end());
    }
    let rendered = with_length_notice(rendered);
    let stdout = Stdout::new();
    stdout.write(rendered.as_bytes())?;
    stdout.flush()
}

/// The longest guide that coding agents are sure to see whole. Claude Code
/// shows only the first 2 KB of a command's output once it passes 30,000
/// characters, and Codex cuts the middle out at about 40,000 bytes.
const SEEN_WHOLE_CHARS: usize = 28_000;
const SEEN_WHOLE_BYTES: usize = 38_000;

/// Template preferences can make a guide any length. Every tool keeps the
/// start of what it cuts, so an agent always sees a warning placed there.
fn with_length_notice(guide: String) -> String {
    let length = guide.chars().count();
    if length <= SEEN_WHOLE_CHARS && guide.len() <= SEEN_WHOLE_BYTES {
        return guide;
    }
    format!(
        "**This guide is {length} characters long, so your tool may have cut it.** Run the same \
        command again, with all of its arguments, and send the output to a file by adding \
        `> \"${{TMPDIR:-/tmp}}/linear-guide.md\"`. Read the whole file, in parts of at most 12000 \
        characters, before you run any other `linear` command.\n\n{guide}"
    )
}

/// The name of this run's backup directory: the time, to the second.
fn stamp() -> String {
    chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

fn layout(env: &SkillEnv, project: bool) -> Result<Layout> {
    if project {
        Layout::project(env, &RealFileSource)
    } else {
        Layout::user(env)
    }
}

fn setup(
    args: &SkillSetup,
    env: &SkillEnv,
    stubs: Stubs,
    files: &impl Files,
    stamp: &str,
) -> Result<Outcome> {
    let layout = layout(env, args.project)?;
    let agents = layout.setup_agents(&args.agent);
    let mut steps = plan::setup(&layout, &agents, args.force, stubs, stamp);
    let mut hooks = plan_hooks(&layout, &agents, &args.agent, Action::Setup)?;
    if !args.dry_run {
        apply::apply(&mut steps, stubs, files);
        apply_hooks(&mut hooks, &steps, files);
    }
    let hook_reports = hooks
        .into_iter()
        .map(|hook| hook.report)
        .collect::<Vec<_>>();
    let stdout = if args.json {
        json::render(&report::changes_json(
            &layout,
            Action::Setup,
            args.dry_run,
            &steps,
            &hook_reports,
        ))
    } else {
        (report::changes_text(&steps, args.dry_run, env.home.as_deref())
            + &report::hooks_text(&hook_reports, args.dry_run, env.home.as_deref()))
            .into_bytes()
    };

    let mut notes = Vec::new();
    if args.dry_run {
        notes.push("Dry run: nothing was changed.".to_owned());
    }
    if layout.scope == Scope::User && args.agent.is_empty() && !layout.claude_present {
        notes.push(
            "Claude Code's directory was not found, so its skill was not installed. \
             `linear skill setup --agent claude` installs it anyway."
                .to_owned(),
        );
    }
    if layout.scope == Scope::Project && agents.contains(&Agent::Codex) {
        notes.push(CODEX_PROJECT_NOTE.to_owned());
    }
    if hook_reports.iter().any(|hook| {
        hook.agent == HookAgent::Codex
            && matches!(hook.change, Some(Change::Created | Change::Unchanged))
    }) {
        notes.push(CODEX_TRUST_NOTE.to_owned());
    }
    if let Some(note) = twice(&steps) {
        notes.push(note);
    }
    let installed = steps.iter().any(|step| {
        matches!(
            step.change,
            Change::Created | Change::Updated | Change::Replaced
        )
    }) || hook_reports
        .iter()
        .any(|hook| hook.change.is_some_and(Change::mutates));
    if installed && !args.dry_run {
        if !env.linear_on_path() {
            notes.push(
                "linear is not on PATH. The skill tells agents to run `linear skill show`, \
                 so they need it there."
                    .to_owned(),
            );
        }
        if layout.scope == Scope::Project && agents.contains(&Agent::Pi) {
            notes.push("Pi reads a project's skills only after the project is trusted.".to_owned());
        }
    }
    Ok((
        stdout,
        note_lines(&notes),
        setup_result(&steps, args).and_then(|()| hook_result(&hook_reports)),
    ))
}

/// A note for a machine where one agent reads two of the directories the
/// skill is in, as when an agent's own skills directory is a symlink to
/// another's: that agent will list the skill twice.
fn twice(steps: &[Step]) -> Option<String> {
    let holding: Vec<&Step> = steps
        .iter()
        .filter(|step| {
            step.slot.location == slots::Location::Canonical
                && matches!(
                    step.change,
                    Change::Created | Change::Updated | Change::Unchanged | Change::Replaced
                )
        })
        .collect();
    let agents: Vec<Agent> = Agent::ALL
        .into_iter()
        .filter(|agent| {
            holding
                .iter()
                .filter(|step| step.slot.agents.contains(agent))
                .count()
                > 1
        })
        .collect();
    (!agents.is_empty()).then(|| {
        format!(
            "{} read more than one of these directories on this machine, so the skill will \
             show up twice there. `--agent` installs into one of them.",
            plan::titles(&agents)
        )
    })
}

fn setup_result(steps: &[Step], args: &SkillSetup) -> Result<()> {
    if let Some(failed) = steps.iter().find(|step| step.change == Change::Failed) {
        return Err(Error::new(format!(
            "Failed to install the skill: {}",
            failed.note.as_deref().unwrap_or("the reason is unknown")
        ))
        .with_hint("Fix the problem and run the command again; it carries on where it stopped"));
    }
    let conflicts = steps
        .iter()
        .filter(|step| step.change == Change::Conflict)
        .count();
    if conflicts == 0 {
        return Ok(());
    }
    let forceable = steps.iter().any(|step| {
        step.change == Change::Conflict
            && step.seen.state == State::Foreign
            && step.slot.location != slots::Location::Nested
    });
    let error = Error::new(format!(
        "{conflicts} linear-cli {} left alone",
        if conflicts == 1 {
            "skill was"
        } else {
            "skills were"
        }
    ));
    Err(if forceable && !args.force {
        error.with_hint(
            "`linear skill setup --force` moves them to a backup directory and installs the \
             skill; add --dry-run to see what it would do",
        )
    } else {
        error.with_hint("Move or remove them by hand, then run the command again")
    })
}

fn status(args: &SkillStatus, env: &SkillEnv, stubs: Stubs) -> Result<Outcome> {
    let layout = layout(env, args.project)?;
    let items = plan::status(&layout, stubs);
    let hook_reports = HookAgent::ALL
        .into_iter()
        .filter(|agent| hook_supported(&layout, *agent))
        .map(|agent| hooks::status(&layout, agent))
        .collect::<Vec<_>>();
    let stdout = if args.json {
        json::render(&report::status_json(&layout, &items, &hook_reports))
    } else {
        (report::status_text(&items, env.home.as_deref())
            + &report::hooks_text(&hook_reports, false, env.home.as_deref()))
            .into_bytes()
    };
    let project = if args.project { " --project" } else { "" };
    let mut notes = Vec::new();
    // The slots a plain `setup` would write: not Claude Code's on a machine
    // without Claude Code.
    let wanted = layout.setup_agents(&[]);
    let needs_setup = items.iter().any(|item| {
        item.slot.location == slots::Location::Canonical
            && matches!(item.seen.state, State::Missing | State::Outdated)
            && item.slot.agents.iter().any(|agent| wanted.contains(agent))
    }) || hook_reports.iter().any(|hook| {
        hook.state == State::Missing
            && wanted.contains(&hook.agent.agent())
            && (hook.agent == HookAgent::Claude || layout.codex_present)
    });
    if needs_setup {
        notes.push(format!(
            "`linear skill setup{project}` installs or updates the skill."
        ));
    }
    if items.iter().any(|item| item.seen.state == State::Foreign) {
        notes.push(format!(
            "`linear skill setup{project} --force` moves a foreign skill to a backup directory \
             and installs over it."
        ));
    }
    if hook_reports
        .iter()
        .any(|hook| hook.agent == HookAgent::Codex && hook.state == State::Current)
    {
        notes.push(CODEX_TRUST_NOTE.to_owned());
    }
    let result = if items
        .iter()
        .any(|item| item.seen.state == State::Unreadable)
    {
        Err(Error::new("A skill directory could not be read"))
    } else if let Some(hook) = hook_reports
        .iter()
        .find(|hook| hook.state == State::Unreadable)
    {
        Err(Error::new(
            hook.reason
                .as_deref()
                .unwrap_or("Agent hook settings could not be read"),
        )
        .with_hint("Fix the hook settings and run `linear skill status` again"))
    } else {
        Ok(())
    };
    Ok((stdout, note_lines(&notes), result))
}

fn remove(args: &SkillRemove, env: &SkillEnv, stubs: Stubs, files: &impl Files) -> Result<Outcome> {
    let layout = layout(env, args.project)?;
    let agents: BTreeSet<Agent> = if args.agent.is_empty() {
        Agent::ALL.into_iter().collect()
    } else {
        args.agent.iter().copied().collect()
    };
    let mut steps = plan::remove(&layout, &agents, stubs);
    let mut hooks = plan_hooks(&layout, &agents, &args.agent, Action::Remove)?;
    if !args.dry_run {
        apply::apply(&mut steps, stubs, files);
        apply_hooks(&mut hooks, &steps, files);
    }
    let hook_reports = hooks
        .into_iter()
        .map(|hook| hook.report)
        .collect::<Vec<_>>();
    let stdout = if args.json {
        json::render(&report::changes_json(
            &layout,
            Action::Remove,
            args.dry_run,
            &steps,
            &hook_reports,
        ))
    } else {
        (report::changes_text(&steps, args.dry_run, env.home.as_deref())
            + &report::hooks_text(&hook_reports, args.dry_run, env.home.as_deref()))
            .into_bytes()
    };
    let mut notes = Vec::new();
    if args.dry_run {
        notes.push("Dry run: nothing was changed.".to_owned());
    }
    if layout.scope == Scope::Project && agents.contains(&Agent::Codex) {
        notes.push(CODEX_PROJECT_REMOVE_NOTE.to_owned());
    }
    let result = match steps.iter().find(|step| step.change.failed()) {
        Some(step) => Err(Error::new(format!(
            "Failed to remove the skill at {}: {}",
            step.slot.path.display(),
            step.note.as_deref().unwrap_or("the reason is unknown")
        ))),
        None => Ok(()),
    };
    Ok((
        stdout,
        note_lines(&notes),
        result.and_then(|()| hook_result(&hook_reports)),
    ))
}

const CODEX_PROJECT_NOTE: &str = "Codex project hooks require project and per-hook trust, so only the skill is installed there. Run `linear skill setup --agent codex` for an account startup reminder.";
const CODEX_TRUST_NOTE: &str =
    "Codex runs new or changed hooks only after you review and trust them in its /hooks menu.";
const CODEX_PROJECT_REMOVE_NOTE: &str = "Project removal leaves Codex account hooks alone. Run `linear skill remove --agent codex` without --project to remove the account reminder.";

fn hook_supported(layout: &Layout, agent: HookAgent) -> bool {
    match (layout.scope, agent) {
        (Scope::User, _) | (Scope::Project, HookAgent::Claude) => true,
        (Scope::Project, HookAgent::Codex) => false,
    }
}

fn plan_hooks(
    layout: &Layout,
    agents: &BTreeSet<Agent>,
    explicit: &[Agent],
    action: Action,
) -> Result<Vec<hooks::Plan>> {
    HookAgent::ALL
        .into_iter()
        .filter(|agent| agents.contains(&agent.agent()) && hook_supported(layout, *agent))
        .filter(|agent| {
            *agent != HookAgent::Codex
                || action == Action::Remove
                || layout.codex_present
                || explicit.contains(&Agent::Codex)
        })
        .map(|agent| hooks::plan(layout, agent, Some(action)).map_err(|error| {
            if action == Action::Remove {
                error.with_hint("Fix the hook settings, or use --agent to remove other agents' skills and hooks")
            } else { error }
        }))
        .collect()
}

fn apply_hooks(hooks: &mut [hooks::Plan], steps: &[Step], files: &impl Files) {
    let mut stopped = steps.iter().any(|step| filesystem_failed(step.change));
    for hook in hooks {
        hook.apply(files, stopped);
        stopped |= hook.report.change.is_some_and(filesystem_failed);
    }
}

fn filesystem_failed(change: Change) -> bool {
    matches!(change, Change::Failed | Change::NotRun)
}

fn hook_result(reports: &[hooks::Report]) -> Result<()> {
    match reports
        .iter()
        .find(|hook| hook.change.is_some_and(Change::failed))
    {
        Some(hook) => Err(Error::new(format!(
            "Failed to configure the SessionStart hook at {}: {}",
            hook.path.display(),
            hook.reason
                .as_deref()
                .unwrap_or("the operation did not complete")
        ))
        .with_hint(
            "Fix the settings file and run the command again; edited hooks are never overwritten",
        )),
        None => Ok(()),
    }
}

fn note_lines(notes: &[String]) -> String {
    notes.iter().map(|note| format!("{note}\n")).collect()
}
