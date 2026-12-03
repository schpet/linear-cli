//! The system keyring, which holds each workspace's credential when the
//! credentials file lists workspaces without them.
//!
//! Each workspace has two slots. API keys use service `linear-cli` and the
//! workspace as account (on Windows, target `linear-cli:<workspace>`), so
//! keys stored by earlier releases stay readable. OAuth grants use service
//! `linear-cli-oauth` (target `linear-cli-oauth:<workspace>`), so an earlier
//! release never reads a grant as a key.
#[cfg(any(target_os = "linux", target_os = "macos", all(test, unix)))]
mod process;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod secret_tool;
#[cfg(any(target_os = "macos", all(test, unix)))]
mod security;
#[cfg(windows)]
mod windows;

use crate::auth::credential::CredentialKind;
use crate::config::{ChildEnvOverlay, ConfigSecret};
use crate::error::Result;

/// Which of a workspace's keyring entries to use.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    ApiKey,
    OAuth,
}

impl Slot {
    /// The keyring service that names this slot's entries.
    pub fn service(self) -> &'static str {
        match self {
            Self::ApiKey => "linear-cli",
            Self::OAuth => "linear-cli-oauth",
        }
    }
}

impl From<CredentialKind> for Slot {
    fn from(kind: CredentialKind) -> Self {
        match kind {
            CredentialKind::ApiKey => Self::ApiKey,
            CredentialKind::OAuth => Self::OAuth,
        }
    }
}

/// A workspace's entry in the keyring.
#[derive(Clone, Debug)]
pub enum LookupResult {
    Hit(ConfigSecret),
    Miss,
    Failed(LookupFailureCategory),
}

/// Why a keyring entry could not be read. Never carries the keyring's
/// output, which may include the secret.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LookupFailureCategory {
    /// There is no keyring to ask: the tool is missing, no keyring session
    /// exists, or the platform has none.
    Unavailable,
    /// The keyring tool could not be run.
    #[cfg(any(target_os = "linux", target_os = "macos", all(test, unix)))]
    Permission,
    Other,
}

/// Reads, stores and deletes credentials by slot and workspace. `Send` and
/// `Sync` so that an OAuth session (`auth::oauth::session`) can hold one
/// across the requests of a client that is shared between tasks.
pub trait Keyring: Send + Sync {
    /// The value stored in `workspace`'s `slot`. A missing or empty entry is
    /// a miss.
    fn get(&self, slot: Slot, workspace: &str) -> LookupResult;
    /// Stores `secret` in `workspace`'s `slot`, replacing any existing entry.
    fn set(&self, slot: Slot, workspace: &str, secret: &ConfigSecret) -> Result<()>;
    /// Deletes `workspace`'s `slot` entry; deleting a missing entry succeeds.
    fn delete(&self, slot: Slot, workspace: &str) -> Result<()>;
    /// Whether a keyring is there to use, checked before asking for a key
    /// so a missing keyring is reported before any other work.
    fn available(&self) -> bool {
        true
    }
    /// How to get this keyring when it is not [`Keyring::available`], as a
    /// sentence. `None` when there is nothing to install.
    fn install_hint(&self) -> Option<&'static str> {
        None
    }
}

/// The keyring for this platform. Keyring tools run with the `.env`
/// overlay, like every other subprocess.
pub fn native(overlay: &ChildEnvOverlay) -> Box<dyn Keyring> {
    #[cfg(target_os = "linux")]
    {
        Box::new(secret_tool::SecretTool::new(overlay.clone()))
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(security::Security::new(overlay.clone()))
    }
    #[cfg(windows)]
    {
        let _ = overlay;
        Box::new(windows::CredentialManager)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = overlay;
        Box::new(Unsupported)
    }
}

/// No system keyring on this platform.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
struct Unsupported;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
impl Keyring for Unsupported {
    fn get(&self, _: Slot, _: &str) -> LookupResult {
        LookupResult::Failed(LookupFailureCategory::Unavailable)
    }
    fn set(&self, _: Slot, _: &str, _: &ConfigSecret) -> Result<()> {
        Err(unsupported())
    }
    fn delete(&self, _: Slot, _: &str) -> Result<()> {
        Err(unsupported())
    }
    fn available(&self) -> bool {
        false
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn unsupported() -> crate::error::Error {
    crate::error::Error::new("System keyring is unsupported on this platform")
        .with_hint("Pass --plaintext to store the key in the credentials file.")
}

#[cfg(test)]
mod tests;
