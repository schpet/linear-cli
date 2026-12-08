//! Running a write's hooks: rewrites by ID, then checks by ID against the
//! final input, then `--dry-run` or the [`Prepared`] write.
use std::time::Duration;

use super::protocol::{CommentRewrite, Covered, Envelope};
use super::trust::{self, Status};
use super::{Hook, Op, Phase, Prepared};
use crate::cli::HookArgs;
use crate::commands::text_input;
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::graphql::operations::comment::{AddCommentVariables, CommentCreateInput};
use crate::platform::process::{self, ExchangeError};

/// How long one hook may run before it is killed.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The most a hook may print to stdout or to stderr.
const OUTPUT_LIMIT: usize = 1024 * 1024;

const PROTOCOL_HINT: &str = "A hook reads the write as JSON on stdin. It accepts by exiting 0 with no output and refuses by exiting 2 with its reasons on stderr; any other exit status is a failure. A comment rewrite may instead print {\"body\": \"…\"} with the new body. See `docs/hooks.md`.";

/// Fails on a hook definition that stops writes of `op` and is not
/// skipped, on a `--skip-hook` that names no hook on `op` or names one
/// twice, and on an applicable hook that is not trusted yet. Commands call
/// it before any lookup, editor or prompt, so nothing typed is lost to it.
pub fn preflight(ctx: &Ctx, args: &HookArgs, op: Op) -> Result<()> {
    let config = ctx.hook_config();
    // A problem that names no hook cannot be skipped, and hides which
    // hooks there are.
    if let Some(problem) = config.problems_on(op).find(|problem| problem.id.is_none()) {
        return Err(problem.error());
    }
    check_skips(ctx, args, op)?;
    if let Some(problem) = config.problems_on(op).find(|problem| {
        problem
            .id
            .as_ref()
            .is_some_and(|id| !args.skip_hook.contains(id))
    }) {
        return Err(problem.error());
    }
    let store = ctx.hook_store();
    for hook in applicable_hooks(ctx, args, op) {
        if trust::status(hook, store.as_ref())? == Status::NeedsTrust {
            return Err(needs_trust(&hook.id));
        }
    }
    Ok(())
}

/// Fails on a `--skip-hook` that names no hook on `op`, or names one twice.
/// A command whose write may turn out to change nothing checks this first,
/// and the rest of [`preflight`] only once it has a write to propose.
pub fn check_skips(ctx: &Ctx, args: &HookArgs, op: Op) -> Result<()> {
    let config = ctx.hook_config();
    let mut applicable = ctx
        .hooks()
        .iter()
        .filter(|hook| hook.on.contains(&op))
        .map(|hook| hook.id.as_str())
        .chain(
            config
                .problems_on(op)
                .filter_map(|problem| problem.id.as_deref()),
        )
        .collect::<Vec<_>>();
    applicable.sort_unstable();
    applicable.dedup();
    for (index, id) in args.skip_hook.iter().enumerate() {
        if args.skip_hook.iter().take(index).any(|other| other == id) {
            return Err(Error::invalid(format!("--skip-hook {id} is given twice")));
        }
        if !applicable.contains(&id.as_str()) {
            let hint = if applicable.is_empty() {
                format!("No hook applies to {op}; remove --skip-hook.")
            } else {
                // IDs of broken hooks come straight from the config file.
                let ids = applicable
                    .iter()
                    .map(|id| super::config::key(id))
                    .collect::<Vec<_>>();
                format!("Hooks on {op}: {}.", ids.join(", "))
            };
            return Err(Error::invalid(format!(
                "No hook {} applies to {op}",
                super::config::key(id)
            ))
            .with_hint(hint));
        }
    }
    Ok(())
}

/// The hooks on `op` that `--skip-hook` does not skip.
fn applicable_hooks<'a>(
    ctx: &'a Ctx,
    args: &'a HookArgs,
    op: Op,
) -> impl Iterator<Item = &'a Hook> {
    ctx.hooks()
        .iter()
        .filter(move |hook| hook.on.contains(&op) && !args.skip_hook.contains(&hook.id))
}

fn needs_trust(id: &str) -> Error {
    Error::new(format!(
        "Hook {id} is new or changed and has not been trusted"
    ))
    .with_hint(format!(
        "Ask the user to review it by running `linear hook trust {id}` in a terminal. Do not run it yourself."
    ))
}

/// Runs the checks on an issue create or update. `None` when `--dry-run`
/// printed the write instead.
pub fn prepare_issue<V: Covered>(
    ctx: &Ctx,
    args: &HookArgs,
    variables: V,
) -> Result<Option<Prepared<V>>> {
    prepare(ctx, args, variables, |id, _, _| {
        Err(Error::new(format!("Hook {id} cannot rewrite {}", V::OP)))
    })
}

/// Runs the rewrites and checks on a new comment's text; files attached to
/// it are uploaded and linked only once they pass. `None` when `--dry-run`
/// printed the write instead.
pub fn prepare_comment(
    ctx: &Ctx,
    args: &HookArgs,
    variables: AddCommentVariables,
) -> Result<Option<Prepared<AddCommentVariables>>> {
    prepare(ctx, args, variables, rewrite_comment)
}

fn prepare<V: Covered>(
    ctx: &Ctx,
    args: &HookArgs,
    mut variables: V,
    rewrite: impl Fn(&str, &V, &[u8]) -> Result<V>,
) -> Result<Option<Prepared<V>>> {
    for id in &args.skip_hook {
        ctx.eprint(format!("Skipping hook {id}\n"))?;
    }
    let applicable = applicable_hooks(ctx, args, V::OP).collect::<Vec<_>>();
    if applicable.is_empty() && !args.dry_run {
        return Ok(Some(Prepared(variables)));
    }
    let store = ctx.hook_store();
    let workspace = ctx.credential()?.workspace().map(str::to_owned);
    let workspace = workspace.as_deref();
    for hook in applicable
        .iter()
        .filter(|hook| hook.phase == Phase::Rewrite)
    {
        // Built again for each rewrite, from the input the last one printed.
        let input = Envelope::new(variables.write(workspace));
        match exchange(ctx, hook, store.as_ref(), &input)? {
            Outcome::Declined => {}
            Outcome::Accept(stdout) if stdout.is_empty() => {}
            Outcome::Accept(stdout) => variables = rewrite(&hook.id, &variables, &stdout)?,
            Outcome::Refuse(stderr) => return Err(refusal(&[(&hook.id, stderr)])),
        }
    }
    let input = Envelope::new(variables.write(workspace));
    // Every check runs, so all their feedback comes back at once.
    let mut refusals = Vec::new();
    let mut failures = Vec::new();
    for hook in applicable.iter().filter(|hook| hook.phase == Phase::Check) {
        match exchange(ctx, hook, store.as_ref(), &input) {
            Ok(Outcome::Declined) => {}
            Ok(Outcome::Accept(stdout)) if stdout.is_empty() => {}
            Ok(Outcome::Accept(_)) => failures.push(
                Error::new(format!("Hook {} is a check but printed to stdout", hook.id))
                    .with_hint(PROTOCOL_HINT),
            ),
            Ok(Outcome::Refuse(stderr)) => refusals.push((hook.id.as_str(), stderr)),
            Err(error) => failures.push(error),
        }
    }
    if let Some(first) = failures.first() {
        // A failure outranks refusals, whose reasons still come with it.
        let mut message = failures
            .iter()
            .map(Error::message)
            .collect::<Vec<_>>()
            .join("\n");
        if !refusals.is_empty() {
            message.push('\n');
            message.push_str(refusal(&refusals).message());
        }
        let error = Error::new(message);
        return Err(match first.hint() {
            Some(hint) => error.with_hint(hint),
            None => error,
        });
    }
    if !refusals.is_empty() {
        return Err(refusal(&refusals));
    }
    if args.dry_run {
        let pretty = serde_json::to_string_pretty(&input).expect("the envelope encodes");
        ctx.print(format!("{pretty}\n"))?;
        return Ok(None);
    }
    Ok(Some(Prepared(variables)))
}

enum Outcome {
    /// The user declined the hook, so it did not run.
    Declined,
    /// Exit status 0, with what it printed.
    Accept(Vec<u8>),
    /// Exit status 2, with what it wrote to stderr.
    Refuse(Vec<u8>),
}

/// Runs `hook` in the caller's directory and environment with `input` on
/// stdin, if it is trusted. Its trust is resolved now rather than up front:
/// an earlier hook may have run for a while, and changed its bundle.
fn exchange(
    ctx: &Ctx,
    hook: &Hook,
    store: Option<&trust::Store>,
    input: &Envelope,
) -> Result<Outcome> {
    let id = &hook.id;
    match trust::status(hook, store)? {
        Status::Trusted => {}
        Status::Declined => {
            ctx.eprint(format!(
                "Note: skipping hook {id}, which was declined. `linear hook trust {id}` decides again.\n"
            ))?;
            return Ok(Outcome::Declined);
        }
        Status::NeedsTrust => return Err(needs_trust(id)),
    }
    let input = serde_json::to_vec(input).expect("the envelope encodes");
    let mut command = tokio::process::Command::new(&hook.program);
    command.current_dir(ctx.cwd());
    let output =
        process::exchange(command, Some(&input), Some(OUTPUT_LIMIT), TIMEOUT).map_err(|error| {
            match error {
                ExchangeError::Spawn(error) => Error::new(format!(
                    "Could not run hook {id} ({}): {error}",
                    hook.program.display()
                )),
                ExchangeError::Runtime(error) | ExchangeError::Io(error) => {
                    Error::new(format!("Hook {id} failed: {error}"))
                }
                ExchangeError::Timeout => Error::new(format!(
                    "Hook {id} did not finish within {} seconds",
                    TIMEOUT.as_secs()
                )),
            }
        })?;
    if !output.complete {
        return Err(Error::new(format!(
            "Hook {id} exited, but a process it started kept its output open"
        ))
        .with_hint("Wait for background processes before the hook exits."));
    }
    if output.overflow {
        return Err(Error::new(format!(
            "Hook {id} printed more than {} MiB",
            OUTPUT_LIMIT / 1024 / 1024
        ))
        .with_hint(PROTOCOL_HINT));
    }
    match output.status.code() {
        Some(0) => Ok(Outcome::Accept(output.stdout)),
        Some(2) => Ok(Outcome::Refuse(output.stderr)),
        Some(_) | None => {
            let stderr = process::text(&output.stderr);
            let detail = if stderr.is_empty() {
                String::new()
            } else {
                format!(": {stderr}")
            };
            Err(
                Error::new(format!("Hook {id} failed ({}){detail}", output.status))
                    .with_hint(PROTOCOL_HINT),
            )
        }
    }
}

/// The refusal of the hooks in `refusals`, each line of their stderr
/// prefixed with their ID and stripped of control characters.
fn refusal(refusals: &[(&str, Vec<u8>)]) -> Error {
    let ids = refusals
        .iter()
        .map(|(id, _)| *id)
        .collect::<Vec<_>>()
        .join(", ");
    let noun = match refusals {
        [_] => "hook",
        _ => "hooks",
    };
    let mut message = format!("{noun} {ids} refused the write");
    for (id, stderr) in refusals {
        let text = String::from_utf8_lossy(stderr);
        let lines = text
            .lines()
            .map(|line| line.chars().filter(|c| !c.is_control()).collect::<String>())
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>();
        if lines.is_empty() {
            message.push_str(&format!("\n{id}: (no reason given)"));
        }
        for line in lines {
            message.push_str(&format!("\n{id}: {line}"));
        }
    }
    Error::refused(message)
}

/// The comment with the body a rewrite printed as `{"body": …}`: only the
/// body can change. The output is decoded straight from its bytes, so an
/// unknown or repeated key is an error. The body is normalized like
/// `--body-file` text, so a previewed body posted again from a file is the
/// same.
fn rewrite_comment(
    id: &str,
    original: &AddCommentVariables,
    stdout: &[u8],
) -> Result<AddCommentVariables> {
    let invalid =
        |message: String| Error::new(format!("Hook {id} {message}")).with_hint(PROTOCOL_HINT);
    // A derived struct also decodes from a JSON array, so the shape is
    // checked first.
    if stdout.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err(invalid("did not print a JSON object".to_owned()));
    }
    let CommentRewrite { body } = serde_json::from_slice(stdout)
        .map_err(|error| invalid(format!("printed an invalid rewrite: {error}")))?;
    let body = text_input::normalize(&body);
    if body.is_empty() {
        return Err(invalid("left the body empty".to_owned()));
    }
    Ok(AddCommentVariables {
        input: CommentCreateInput {
            body,
            ..original.input.clone()
        },
    })
}

impl Prepared<AddCommentVariables> {
    /// Appends the links of the files uploaded once the hooks passed: after
    /// a blank line, one per line, as `--attach` always has. With no links
    /// the approved body is sent as it is.
    pub fn append_links(mut self, links: &[String]) -> Self {
        let body = &mut self.0.input.body;
        if !links.is_empty() {
            let links = links.join("\n");
            *body = if body.is_empty() {
                links
            } else {
                format!("{body}\n\n{links}")
            };
        }
        self
    }
}
