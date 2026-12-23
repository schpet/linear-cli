//! Running a command's hooks: for each write it proposes, rewrites by ID,
//! then checks by ID against the final input; once every write passed,
//! `--dry-run` or the [`Prepared`] writes.
use std::time::Duration;

use super::protocol::{AttachmentProposal, Covered, Envelope, FileUploadInput, Write, rewrite};
use super::trust::{self, Status};
use super::{Hook, Op, Phase, Prepared};
use crate::cli::HookArgs;
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::graphql::operations::comment::AddComment;
use crate::graphql::operations::upload::{
    AttachmentCreate, AttachmentCreateInput, AttachmentCreateVariables,
};
use crate::platform::process::{self, ExchangeError};

/// How long one hook may run before it is killed.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The most a hook may print to stdout or to stderr.
const OUTPUT_LIMIT: usize = 1024 * 1024;

const PROTOCOL_HINT: &str = "A hook reads the write as JSON on stdin. It accepts by exiting 0 with no output and refuses by exiting 2 with its reasons on stderr; any other exit status is a failure. A rewrite may instead print the same JSON back with its `input` changed; `linear hook schema` describes it for each operation. See `docs/hooks.md`.";

/// Before any lookup, editor or prompt, so nothing typed is lost to it:
/// fails on a `--skip-hook` that names no hook on any operation the command
/// may send, or names one twice; and, for the operations it will certainly
/// send, on a hook definition that stops them and is not skipped, and on an
/// applicable hook that is not trusted yet. An operation the command may
/// find it has no need to send, such as the state change of `issue start`
/// on a started issue, is in `conditional`: its hooks are checked once the
/// write is proposed, by [`Batch::add`].
pub fn preflight(ctx: &Ctx, args: &HookArgs, certain: &[Op], conditional: &[Op]) -> Result<()> {
    let config = ctx.hook_config();
    // A problem that names no hook cannot be skipped, and hides which
    // hooks there are.
    for &op in certain {
        if let Some(problem) = config.problems_on(op).find(|problem| problem.id.is_none()) {
            return Err(problem.error());
        }
    }
    let possible = certain
        .iter()
        .chain(conditional)
        .copied()
        .collect::<Vec<_>>();
    check_skips(ctx, args, &possible)?;
    for &op in certain {
        ready(ctx, args, op)?;
    }
    Ok(())
}

/// Fails on a definition that stops writes of `op` and is not skipped, and
/// on an applicable hook that is not trusted yet.
fn ready(ctx: &Ctx, args: &HookArgs, op: Op) -> Result<()> {
    let config = ctx.hook_config();
    if let Some(problem) = config.problems_on(op).find(|problem| {
        problem
            .id
            .as_ref()
            .is_none_or(|id| !args.skip_hook.contains(id))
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

/// Fails on a `--skip-hook` that names no hook on any of `ops`, or names one
/// twice.
fn check_skips(ctx: &Ctx, args: &HookArgs, ops: &[Op]) -> Result<()> {
    let config = ctx.hook_config();
    let mut applicable = ctx
        .hooks()
        .iter()
        .filter(|hook| ops.iter().any(|op| hook.on.contains(op)))
        .map(|hook| hook.id.as_str())
        .chain(ops.iter().flat_map(|&op| {
            config
                .problems_on(op)
                .filter_map(|problem| problem.id.as_deref())
        }))
        .collect::<Vec<_>>();
    applicable.sort_unstable();
    applicable.dedup();
    let named = ops
        .iter()
        .map(|op| op.name())
        .collect::<Vec<_>>()
        .join(" or ");
    for (index, id) in args.skip_hook.iter().enumerate() {
        if args.skip_hook.iter().take(index).any(|other| other == id) {
            return Err(Error::invalid(format!("--skip-hook {id} is given twice")));
        }
        if !applicable.contains(&id.as_str()) {
            let hint = if applicable.is_empty() {
                format!("No hook applies to {named}; remove --skip-hook.")
            } else {
                // IDs of broken hooks come straight from the config file.
                let ids = applicable
                    .iter()
                    .map(|id| super::config::key(id))
                    .collect::<Vec<_>>();
                format!("Hooks on {named}: {}.", ids.join(", "))
            };
            return Err(Error::invalid(format!(
                "No hook {} applies to {named}",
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

/// Runs the hooks of one write and, unless `--dry-run` printed it instead,
/// returns it ready to send.
pub fn prepare<M: Covered>(
    ctx: &Ctx,
    args: &HookArgs,
    variables: M::Variables,
) -> Result<Option<Prepared<M>>> {
    let mut batch = Batch::new(ctx, args)?;
    let pending = batch.add::<M>(variables)?;
    Ok(batch.finish()?.map(|approval| pending.approve(&approval)))
}

/// The writes a command proposes, each through its hooks as it is added.
/// None can be sent until [`Batch::finish`] approves them all, so a refusal
/// of the last write leaves the first unsent, and `--dry-run` sends none.
pub struct Batch<'a> {
    ctx: &'a Ctx,
    args: &'a HookArgs,
    /// Looked up on the first write that runs a hook or is printed.
    workspace: Option<Option<String>>,
    /// Each write as `--dry-run` prints it, in the order they were added.
    previews: Vec<String>,
}

/// A write that passed its hooks, waiting for the rest of its command's.
pub struct Pending<M: Covered>(M::Variables);

/// Proof that every write of a command passed its hooks and is to be sent:
/// only [`Batch::finish`] makes one, and not under `--dry-run`.
pub struct Approval(());

impl<M: Covered> Pending<M> {
    pub fn approve(self, _: &Approval) -> Prepared<M> {
        Prepared(self.0)
    }

    pub fn variables(&self) -> &M::Variables {
        &self.0
    }
}

impl<'a> Batch<'a> {
    pub fn new(ctx: &'a Ctx, args: &'a HookArgs) -> Result<Self> {
        for id in &args.skip_hook {
            ctx.eprint(format!("Skipping hook {id}\n"))?;
        }
        Ok(Self {
            ctx,
            args,
            workspace: None,
            previews: Vec::new(),
        })
    }

    /// Runs the hooks of a write: its rewrites, then its checks against
    /// the final input.
    pub fn add<M: Covered>(&mut self, variables: M::Variables) -> Result<Pending<M>> {
        self.run::<M>(variables, M::write).map(Pending)
    }

    /// Runs the hooks of an attachment whose URL is the asset URL Linear
    /// gives `upload`, a file uploaded once the command's writes all pass.
    /// Its URL is set by [`Prepared::with_url`].
    pub fn add_uploaded_attachment(
        &mut self,
        issue_id: String,
        title: String,
        comment_body: Option<String>,
        upload: FileUploadInput,
    ) -> Result<Pending<AttachmentCreate>> {
        let variables = AttachmentCreateVariables {
            input: AttachmentCreateInput {
                issue_id,
                title,
                url: String::new(),
                comment_body,
            },
        };
        self.run::<AttachmentCreate>(variables, move |variables, workspace| {
            let input = &variables.input;
            Write::AttachmentCreate {
                workspace,
                input: AttachmentProposal {
                    issue_id: input.issue_id.clone(),
                    title: input.title.clone(),
                    url: None,
                    url_from_upload: Some(upload.clone()),
                    comment_body: input.comment_body.clone(),
                },
            }
        })
        .map(Pending)
    }

    fn run<M: Covered>(
        &mut self,
        mut variables: M::Variables,
        project: impl Fn(&M::Variables, Option<String>) -> Write,
    ) -> Result<M::Variables> {
        let (ctx, args) = (self.ctx, self.args);
        ready(ctx, args, M::OP)?;
        let applicable = applicable_hooks(ctx, args, M::OP).collect::<Vec<_>>();
        if applicable.is_empty() && !args.dry_run {
            return Ok(variables);
        }
        let workspace = match &self.workspace {
            Some(workspace) => workspace.clone(),
            None => {
                let workspace = ctx.credential()?.workspace().map(str::to_owned);
                self.workspace = Some(workspace.clone());
                workspace
            }
        };
        let envelope = |variables: &M::Variables| {
            let write = project(variables, workspace.clone());
            assert_eq!(
                write.op(),
                M::OP,
                "a write is projected as its own operation"
            );
            Envelope::new(write)
        };
        let store = ctx.hook_store();
        for hook in applicable
            .iter()
            .filter(|hook| hook.phase == Phase::Rewrite)
        {
            // Built again for each rewrite, from the input the last one printed.
            let input = envelope(&variables);
            match exchange(ctx, hook, store.as_ref(), &input)? {
                Outcome::Declined => {}
                Outcome::Accept(stdout) if stdout.is_empty() => {}
                Outcome::Accept(stdout) => {
                    variables = rewrite::<M>(&variables, &input, &stdout).map_err(|message| {
                        Error::new(format!("Hook {} {message}", hook.id)).with_hint(PROTOCOL_HINT)
                    })?;
                }
                Outcome::Refuse(stderr) => return Err(refusal(&[(&hook.id, stderr)])),
            }
        }
        let input = envelope(&variables);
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
            self.previews
                .push(serde_json::to_string_pretty(&input).expect("the envelope encodes"));
        }
        Ok(variables)
    }

    /// Approves every write added, once they all passed; under `--dry-run`
    /// prints them instead, one JSON object each in the order they were
    /// added, and approves none.
    pub fn finish(self) -> Result<Option<Approval>> {
        if !self.args.dry_run {
            return Ok(Some(Approval(())));
        }
        for preview in &self.previews {
            self.ctx.print(format!("{preview}\n"))?;
        }
        Ok(None)
    }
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
    let (mut command, interpreter) = launch(hook)?;
    command.current_dir(ctx.cwd());
    let output =
        process::exchange(command, Some(&input), Some(OUTPUT_LIMIT), TIMEOUT).map_err(|error| {
            match error {
                ExchangeError::Spawn(error) => spawn_error(hook, interpreter.as_deref(), &error),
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

/// Windows' error for a file it cannot run: `ERROR_BAD_EXE_FORMAT`.
const BAD_EXE_FORMAT: i32 = 193;

const WINDOWS_HINT: &str = "On Windows, a hook's program must be a .exe, .cmd or .bat file, or a script whose first line names its interpreter, such as `#!/usr/bin/env node`, or `#!/usr/bin/env -S deno run` to pass arguments. The interpreter is looked up on PATH.";

/// The command that runs `hook`'s program, and the interpreter it starts
/// in its place, if any. Unix reads a `#!` line itself.
#[cfg(not(windows))]
fn launch(hook: &Hook) -> Result<(tokio::process::Command, Option<std::path::PathBuf>)> {
    Ok((tokio::process::Command::new(&hook.program), None))
}

/// The command that runs `hook`'s program, and the interpreter it starts
/// in its place, if any: Windows does not read a `#!` line, so the
/// interpreter it names is started with the program's path.
#[cfg(windows)]
fn launch(hook: &Hook) -> Result<(tokio::process::Command, Option<std::path::PathBuf>)> {
    use super::windows::{self, Launch};
    let program = hook.program.display();
    let fail = |detail: String| {
        Error::new(format!(
            "Could not run hook {} ({program}): {detail}",
            hook.id
        ))
        .with_hint(WINDOWS_HINT)
    };
    match windows::classify(&hook.program).map_err(fail)? {
        Launch::Direct => Ok((tokio::process::Command::new(&hook.program), None)),
        Launch::Interpreter(interpreter) => {
            let name = interpreter.file_name();
            let path = std::env::var_os("PATH");
            let Some(exe) = windows::resolve(&name, path.as_deref()).map_err(fail)? else {
                return Err(Error::new(format!(
                    "Could not run hook {} ({program}): its `#!` line runs `{}`, and {name} is not on PATH",
                    hook.id, interpreter.tool
                ))
                .with_hint(format!(
                    "Install {}, or add the directory that holds {name} to PATH.",
                    interpreter.tool
                )));
            };
            let mut command = tokio::process::Command::new(&exe);
            command.args(&interpreter.args).arg(&hook.program);
            Ok((command, Some(exe)))
        }
    }
}

/// The error for `hook`'s program, or the `interpreter` started in its
/// place, failing to start.
fn spawn_error(
    hook: &Hook,
    interpreter: Option<&std::path::Path>,
    error: &std::io::Error,
) -> Error {
    let (id, program) = (&hook.id, hook.program.display());
    match interpreter {
        Some(interpreter) => Error::new(format!(
            "Could not run hook {id} ({program}) with {}: {error}",
            interpreter.display()
        )),
        None => {
            let failure = Error::new(format!("Could not run hook {id} ({program}): {error}"));
            if cfg!(windows) && error.raw_os_error() == Some(BAD_EXE_FORMAT) {
                failure.with_hint(WINDOWS_HINT)
            } else {
                failure
            }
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

impl Prepared<AttachmentCreate> {
    /// The attachment with the asset URL of the upload it was approved for.
    pub fn with_url(mut self, url: String) -> Self {
        assert!(
            self.0.input.url.is_empty(),
            "an attachment's URL is set once, from its upload"
        );
        self.0.input.url = url;
        self
    }
}

impl Prepared<AddComment> {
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
