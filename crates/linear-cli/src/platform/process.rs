//! Running external programs (git, jj, gh, editors) and reading their results.
use std::io;
use std::num::NonZeroU8;
use std::path::Path;
use std::process::{Command, ExitStatus, Output, Stdio};
use std::time::Duration;

use crate::config::ChildEnvOverlay;
use crate::error::{Error, Failure, Result};

/// `program` run in `cwd` with the configured child environment on top of
/// this process's own, and with stdin closed.
pub fn command(program: &str, cwd: &Path, env: &ChildEnvOverlay) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(cwd)
        .envs(env.iter())
        .stdin(Stdio::null());
    command
}

/// Runs `command` and captures its stdout and stderr.
pub fn output(command: &mut Command) -> Result<Output> {
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| spawn_error(command, error))
}

/// Runs `command` with stdout and stderr on this process's own.
pub fn status(command: &mut Command) -> Result<ExitStatus> {
    command
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|error| spawn_error(command, error))
}

/// Captures `command`'s output, failing with its stderr unless it succeeds.
pub fn checked_output(command: &mut Command) -> Result<Output> {
    let output = output(command)?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(failed(command, output.status, &output.stderr))
    }
}

/// The error for `command` exiting unsuccessfully, quoting what it wrote to stderr.
pub fn failed(command: &Command, status: ExitStatus, stderr: &[u8]) -> Error {
    let program = name(command);
    let stderr = text(stderr);
    let message = if stderr.is_empty() {
        format!("`{program}` failed ({status})")
    } else {
        format!("`{program}` failed ({status}): {stderr}")
    };
    Error::new(message)
}

/// Fails quietly when a child attached to the terminal failed, since it
/// reported its own failure there: with status 1, or 128 plus the signal
/// number for a child killed by a signal (130 for Ctrl-C), as a child that
/// exits 130 itself was interrupted too.
pub fn check_attached(status: ExitStatus) -> Result<()> {
    if status.success() {
        return Ok(());
    }
    let interrupted = match status.code() {
        Some(130) => NonZeroU8::new(130),
        Some(_) => None,
        None => signal(status)
            .and_then(|signal| signal.checked_add(128))
            .and_then(|code| u8::try_from(code).ok())
            .and_then(NonZeroU8::new),
    };
    Err(interrupted.map_or_else(|| Error::reported(Failure::General), Error::exit))
}

#[cfg(unix)]
fn signal(status: ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

#[cfg(not(unix))]
fn signal(_status: ExitStatus) -> Option<i32> {
    None
}

/// Program output as text: invalid UTF-8 replaced, a leading byte-order mark
/// dropped, and surrounding whitespace trimmed.
pub fn text(bytes: &[u8]) -> String {
    let decoded = String::from_utf8_lossy(bytes);
    decoded
        .strip_prefix('\u{feff}')
        .unwrap_or(&decoded)
        .trim()
        .to_owned()
}

/// How long output may keep arriving after a child exits. A pipe stays open
/// past that only when another process inherited it, and that process never
/// writes the child's output.
const PIPE_GRACE: Duration = Duration::from_millis(500);

/// What [`exchange`] got back from a child that exited.
pub struct Exchange {
    pub status: ExitStatus,
    /// At most the retention limit.
    pub stdout: Vec<u8>,
    /// At most the retention limit.
    pub stderr: Vec<u8>,
    /// Both output pipes reached their end. False when a descendant kept one
    /// open past a short grace period after the child exited, so the output
    /// may be cut short.
    pub complete: bool,
    /// The child wrote more than the retention limit to stdout or stderr;
    /// the rest was read and dropped.
    pub overflow: bool,
    /// All of the input reached the child's stdin (true without input).
    /// False when the child closed it or exited first.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos", all(test, unix))),
        expect(dead_code, reason = "only the Linux and macOS keyring helpers read it")
    )]
    pub delivered: bool,
}

#[derive(Debug)]
pub enum ExchangeError {
    Runtime(io::Error),
    Spawn(io::Error),
    Io(io::Error),
    Timeout,
}

/// Runs an already configured `command` to completion, feeding `input` on
/// stdin while reading stdout and stderr, and keeping at most `limit` bytes
/// of each (`None` keeps everything). Once the child exits, its stdin is no
/// longer fed: a child that exits without reading all of `input` is not an
/// error, and its status decides.
///
/// Callers may or may not be inside an async runtime, so the child runs on a
/// private runtime on its own thread. It is killed and reaped if it
/// outlives `timeout`.
pub fn exchange(
    mut command: tokio::process::Command,
    input: Option<&[u8]>,
    limit: Option<usize>,
    timeout: Duration,
) -> std::result::Result<Exchange, ExchangeError> {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(ExchangeError::Runtime)?;
                runtime.block_on(run_exchange(&mut command, input, limit, timeout))
            })
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

async fn run_exchange(
    command: &mut tokio::process::Command,
    input: Option<&[u8]>,
    limit: Option<usize>,
    timeout: Duration,
) -> std::result::Result<Exchange, ExchangeError> {
    use tokio::io::AsyncWriteExt;
    command
        .kill_on_drop(true)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(ExchangeError::Spawn)?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let limit = limit.unwrap_or(usize::MAX);
    let exchange = async {
        let mut stdout_bytes = Vec::new();
        let mut stderr_bytes = Vec::new();
        let (status, read, delivered) = {
            let mut write = Box::pin(async {
                let (Some(input), Some(mut stdin)) = (input, stdin) else {
                    return Ok(true);
                };
                match stdin.write_all(input).await {
                    Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(false),
                    written => written.map(|()| true),
                }
                // Dropping `stdin` here closes it.
            });
            let reads = async {
                tokio::try_join!(
                    read_into(stdout, &mut stdout_bytes, limit),
                    read_into(stderr, &mut stderr_bytes, limit)
                )
            };
            tokio::pin!(reads);
            // With nothing to send, there is nothing that could fail to
            // arrive, however soon the child exits.
            let mut written = input.is_none().then_some(true);
            let mut read = None;
            let status = loop {
                tokio::select! {
                    status = child.wait() => break status.map_err(ExchangeError::Io)?,
                    result = &mut write, if written.is_none() => {
                        written = Some(result.map_err(ExchangeError::Io)?);
                    }
                    result = &mut reads, if read.is_none() => {
                        read = Some(result.map_err(ExchangeError::Io)?);
                    }
                }
            };
            // The child is gone: stop feeding a descendant that holds stdin.
            drop(write);
            if read.is_none()
                && let Ok(result) = tokio::time::timeout(PIPE_GRACE, &mut reads).await
            {
                read = Some(result.map_err(ExchangeError::Io)?);
            }
            (status, read, written == Some(true))
        };
        Ok(Exchange {
            status,
            stdout: stdout_bytes,
            stderr: stderr_bytes,
            complete: read.is_some(),
            overflow: read.is_some_and(|(out, err)| out || err),
            delivered,
        })
    };
    match tokio::time::timeout(timeout, exchange).await {
        Ok(result) => result,
        Err(_elapsed) => {
            // Kill and reap so no zombie outlives the exchange.
            let _ = child.start_kill();
            let _ = child.wait().await;
            Err(ExchangeError::Timeout)
        }
    }
}

/// Appends up to `limit` bytes read from `pipe` to `bytes` and drains the
/// rest; true when there was more. `bytes` keeps whatever arrived if this
/// future is dropped early.
async fn read_into(
    pipe: Option<impl tokio::io::AsyncRead + Unpin>,
    bytes: &mut Vec<u8>,
    limit: usize,
) -> io::Result<bool> {
    use tokio::io::AsyncReadExt;
    let Some(mut pipe) = pipe else {
        return Ok(false);
    };
    let mut overflow = false;
    let mut chunk = [0_u8; 4096];
    loop {
        let count = pipe.read(&mut chunk).await?;
        if count == 0 {
            return Ok(overflow);
        }
        let room = limit.saturating_sub(bytes.len()).min(count);
        overflow |= room < count;
        bytes.extend_from_slice(chunk.get(..room).unwrap_or_default());
    }
}

fn name(command: &Command) -> String {
    command.get_program().to_string_lossy().into_owned()
}

fn spawn_error(command: &Command, error: io::Error) -> Error {
    let program = name(command);
    if error.kind() == io::ErrorKind::NotFound {
        let hint = match program.as_str() {
            "gh" => "Install the GitHub CLI from https://cli.github.com.".to_owned(),
            "jj" => "Install jj from https://jj-vcs.github.io/jj.".to_owned(),
            _ => format!("Install {program} or add it to PATH."),
        };
        Error::new(format!("Could not find `{program}`"))
            .with_hint(hint)
            .with_source(error)
    } else {
        Error::new(format!("Failed to run `{program}`: {error}")).with_source(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_drops_a_bom_replaces_invalid_bytes_and_trims() {
        assert_eq!(text(b"\xef\xbb\xbf  ENG-7 \n"), "ENG-7");
        assert_eq!(text(b"\xef\xbb\xbf \xff \xc2\x85"), "\u{fffd}");
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_attached_child_fails_with_status_1_unless_interrupted() {
        use std::os::unix::process::ExitStatusExt;
        for (raw, expected) in [
            (0, 0),
            (7 << 8, 1),
            (255 << 8, 1),
            (130 << 8, 130),
            (2, 130),
            (15, 143),
        ] {
            let status = ExitStatus::from_raw(raw);
            let code = check_attached(status).map_or_else(|error| error.exit_code(), |()| 0);
            assert_eq!(code, expected, "{status:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn failures_quote_stderr() {
        use std::os::unix::process::ExitStatusExt;
        let command = Command::new("git");
        let status = ExitStatus::from_raw(1 << 8);
        assert_eq!(
            failed(&command, status, b" fatal: not a branch\n").message(),
            "`git` failed (exit status: 1): fatal: not a branch"
        );
        assert_eq!(
            failed(&command, status, b"").message(),
            "`git` failed (exit status: 1)"
        );
    }

    #[cfg(unix)]
    fn shell(script: &str) -> tokio::process::Command {
        let mut command = tokio::process::Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[cfg(unix)]
    #[test]
    fn a_child_may_refuse_without_reading_a_large_input() {
        let input = vec![b'x'; 4 * 1024 * 1024];
        let exchange = exchange(
            shell("echo no >&2; exit 2"),
            Some(&input),
            None,
            Duration::from_secs(30),
        )
        .expect("exchange");
        assert_eq!(exchange.status.code(), Some(2));
        assert_eq!(exchange.stderr, b"no\n");
        assert!(exchange.complete);
        assert!(!exchange.delivered);
    }

    #[cfg(unix)]
    #[test]
    fn output_larger_than_a_pipe_is_read_while_input_is_written() {
        let input = vec![b'x'; 1024 * 1024];
        let exchange = exchange(
            shell("/bin/cat"),
            Some(&input),
            None,
            Duration::from_secs(30),
        )
        .expect("exchange");
        assert_eq!(exchange.stdout, input);
        assert!(exchange.delivered);
    }

    #[cfg(unix)]
    #[test]
    fn a_child_past_its_deadline_is_killed() {
        let started = std::time::Instant::now();
        let result = exchange(
            shell("exec /bin/sleep 60"),
            Some(b"{}"),
            None,
            Duration::from_millis(200),
        );
        assert!(matches!(result, Err(ExchangeError::Timeout)));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_missing_program_is_named() {
        let error = output(&mut Command::new("linear-cli-test-missing-program"))
            .expect_err("missing program");
        assert_eq!(
            error.message(),
            "Could not find `linear-cli-test-missing-program`"
        );
    }
}
