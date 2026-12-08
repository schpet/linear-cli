//! Running a keyring command-line tool (`secret-tool`, `security`) with a
//! deadline.
use std::ffi::OsString;
use std::io;
use std::process::Output;
use std::time::Duration;

use tokio::process::Command;

use super::{LookupFailureCategory, LookupResult};
use crate::config::{ChildEnvOverlay, ConfigSecret};
use crate::error::Error;

/// How long one keyring command may run before it is killed.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

use crate::platform::process::{self, ExchangeError};

impl ExchangeError {
    pub fn category(&self) -> LookupFailureCategory {
        match self {
            Self::Spawn(error) if error.kind() == io::ErrorKind::NotFound => {
                LookupFailureCategory::Unavailable
            }
            Self::Spawn(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                LookupFailureCategory::Permission
            }
            Self::Runtime(_) | Self::Spawn(_) | Self::Io(_) | Self::Timeout => {
                LookupFailureCategory::Other
            }
        }
    }
}

/// A keyring tool: the executable and the environment it runs with.
pub struct Tool {
    pub name: &'static str,
    pub executable: OsString,
    pub overlay: ChildEnvOverlay,
    pub timeout: Duration,
}

impl Tool {
    pub fn new(name: &'static str, executable: &str, overlay: ChildEnvOverlay) -> Self {
        Self {
            name,
            executable: OsString::from(executable),
            overlay,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// Runs the tool to completion with `args`, feeding `input` on stdin.
    ///
    /// Callers may or may not be inside the command's async runtime, so the
    /// tool runs on a private runtime on its own thread. The child is killed
    /// if it outlives the timeout.
    pub fn run(&self, args: &[String], input: Option<&[u8]>) -> Result<Output, ExchangeError> {
        let mut command = Command::new(&self.executable);
        command.args(args).envs(self.overlay.iter());
        // Output is kept whole, so redaction sees every copy of a secret, and
        // output cut short by a descendant holding a pipe is used as it is.
        let exchange = process::exchange(command, input, None, self.timeout)?;
        if !exchange.delivered {
            // A tool that did not read the whole secret has not stored it.
            return Err(ExchangeError::Io(io::Error::from(
                io::ErrorKind::BrokenPipe,
            )));
        }
        Ok(Output {
            status: exchange.status,
            stdout: exchange.stdout,
            stderr: exchange.stderr,
        })
    }

    /// [`Tool::run`] for storing or deleting, with failures as user-facing
    /// errors.
    pub fn run_change(
        &self,
        args: &[String],
        input: Option<&[u8]>,
        install_hint: &str,
    ) -> Result<Output, Error> {
        if args.iter().any(|arg| arg.contains('\0')) {
            return Err(Error::new(
                "Keyring arguments cannot contain a NUL character",
            ));
        }
        self.run(args, input).map_err(|error| match error {
            ExchangeError::Spawn(error) => Error::new(format!(
                "Could not run {}: {error}",
                self.executable.to_string_lossy()
            ))
            .with_hint(install_hint)
            .with_source(error),
            ExchangeError::Runtime(error) | ExchangeError::Io(error) => {
                Error::new(format!("{} failed: {error}", self.name)).with_source(error)
            }
            ExchangeError::Timeout => Error::new(format!(
                "{} did not finish within {} seconds",
                self.name,
                self.timeout.as_secs()
            )),
        })
    }

    /// Fails unless the tool exited with one of `accepted`. The failure
    /// quotes the tool's stderr with every copy of `secret` (the value a
    /// store sent it) replaced, since a tool may echo its input.
    pub fn check(
        &self,
        output: &Output,
        action: &str,
        accepted: &[i32],
        secret: Option<&ConfigSecret>,
    ) -> Result<(), Error> {
        let code = output.status.code();
        if code.is_some_and(|code| accepted.contains(&code)) {
            return Ok(());
        }
        let status = code.map_or_else(|| output.status.to_string(), |code| format!("exit {code}"));
        let stderr = match secret {
            Some(secret) => redact(&output.stderr, secret.expose().as_bytes()),
            None => output.stderr.clone(),
        };
        let stderr = String::from_utf8_lossy(&stderr);
        Err(Error::new(format!(
            "{} {action} failed ({status}): {}",
            self.name,
            stderr.trim()
        )))
    }
}

/// `bytes` with every occurrence of `secret` replaced by `<redacted>`.
fn redact(bytes: &[u8], secret: &[u8]) -> Vec<u8> {
    if secret.is_empty() {
        return bytes.to_vec();
    }
    let mut redacted = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        if rest.starts_with(secret) {
            redacted.extend_from_slice(b"<redacted>");
            rest = rest.get(secret.len()..).unwrap_or_default();
        } else if let Some((first, tail)) = rest.split_first() {
            redacted.push(*first);
            rest = tail;
        }
    }
    redacted
}

/// The key a successful lookup printed. Surrounding whitespace (such as
/// `security -w`'s trailing newline) is dropped, and nothing left is a miss.
pub fn printed_key(stdout: Vec<u8>) -> LookupResult {
    let Ok(stdout) = String::from_utf8(stdout) else {
        return LookupResult::Failed(LookupFailureCategory::Other);
    };
    match stdout.trim() {
        "" => LookupResult::Miss,
        key => LookupResult::Hit(ConfigSecret::new(key.to_owned())),
    }
}

#[cfg(test)]
mod tests;
