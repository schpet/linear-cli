//! Changing stored credentials: keyring writes plus rewriting the credentials
//! file in one of its two layouts.
//!
//! Every change holds the store lock ([`StoreLock`]), reads the file again,
//! applies only its own edit and replaces the file atomically, so changes
//! made by other processes in the meantime are kept. [`Credentials`] takes
//! the lock for each change; [`Credentials::lock`] holds it across several
//! steps, such as reading a grant, refreshing it and storing the result.
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::auth::credential::{CredentialKind, InvalidGrant, OAuthGrant, StoredCredential};
use crate::auth::file::{self, Reloaded};
use crate::auth::keyring::{Keyring, Slot};
use crate::auth::lock::{StoreLock, credentials_target};
use crate::auth::oauth::SECURITY_SETTINGS;
use crate::auth::{CredentialFormat, FileParts, SlotRead};
use crate::error::{Error, Result, ResultExt};
use crate::platform::private_file;

/// Where [`Locked::add`] keeps a credential.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Storage {
    /// The system keyring; the file lists the workspace.
    Keyring,
    /// The credentials file, because it already holds plaintext credentials.
    MatchingPlaintext,
    /// The credentials file, as `--plaintext` asked. A keyring-layout file
    /// becomes a plaintext file, its API keys copied out of the keyring.
    Plaintext,
}

/// Where a `kind` credential for `workspace` would be kept in the file
/// `parts` describes, or why it is refused:
///
/// - an OAuth grant goes into a plaintext file only with `plaintext`;
/// - `plaintext` never moves another workspace's OAuth grant out of the
///   keyring.
///
/// - a workspace named like one of the plaintext layout's own keys (see
///   [`PLAINTEXT_RESERVED`]) never goes into a plaintext file, whether it
///   is the one logging in or one that `plaintext` would convert.
///
/// Without `workspace` (not known yet) the rules about it are checked only
/// as far as they hold for any workspace: two OAuth logins in the keyring
/// rule out `plaintext` whichever it is. [`Locked::add`] checks them all
/// again under the lock.
pub fn storage(
    parts: &FileParts,
    workspace: Option<&str>,
    kind: CredentialKind,
    plaintext: bool,
) -> Result<Storage> {
    let storage = storage_ignoring_names(parts, workspace, kind, plaintext)?;
    // Converting the keyring's logins to plaintext writes every workspace
    // the file lists into it.
    if storage == Storage::Plaintext
        && let Some(listed) = parts
            .workspaces
            .iter()
            .find(|name| PLAINTEXT_RESERVED.contains(&name.as_str()))
    {
        return Err(Error::invalid(format!(
            "Your logins include a workspace named \"{listed}\", which cannot be stored in a \
             plaintext credentials file"
        ))
        .with_hint(format!(
            "Log in without --plaintext, or log out of \"{listed}\" first."
        )));
    }
    let reserved = workspace.filter(|name| PLAINTEXT_RESERVED.contains(name));
    match (storage, reserved) {
        (Storage::Keyring, _) | (_, None) => Ok(storage),
        (Storage::MatchingPlaintext | Storage::Plaintext, Some(name)) => {
            let fix = match storage {
                Storage::MatchingPlaintext => {
                    "Run `linear auth migrate` to move your logins to the system keyring, then \
                     log in again."
                }
                Storage::Keyring | Storage::Plaintext => {
                    "Log in without --plaintext to store it in the system keyring."
                }
            };
            Err(Error::invalid(format!(
                "A workspace named \"{name}\" cannot be stored in a plaintext credentials file"
            ))
            .with_hint(fix))
        }
    }
}

/// The keys a plaintext credentials file uses for itself, which no
/// workspace stored in one may be named.
const PLAINTEXT_RESERVED: [&str; 2] = ["default", "workspaces"];

/// [`storage`] without the workspace name rule.
fn storage_ignoring_names(
    parts: &FileParts,
    workspace: Option<&str>,
    kind: CredentialKind,
    plaintext: bool,
) -> Result<Storage> {
    let holds_plaintext = parts.format == CredentialFormat::Inline && !parts.workspaces.is_empty();
    if !plaintext {
        return match (holds_plaintext, kind) {
            (false, _) => Ok(Storage::Keyring),
            (true, CredentialKind::ApiKey) => Ok(Storage::MatchingPlaintext),
            (true, CredentialKind::OAuth) => Err(Error::invalid(
                "Your credentials file stores logins as plaintext",
            )
            .with_hint(
                "Run `linear auth migrate` to move them to the keyring, or pass --plaintext.",
            )),
        };
    }
    match workspace {
        Some(workspace) => {
            if let Some(other) = parts.oauth.iter().find(|name| *name != workspace) {
                return Err(Error::invalid(format!(
                    "Would write the OAuth login for \"{other}\" to a plaintext file"
                ))
                .with_hint(format!(
                    "Log out of \"{other}\" first, or log in without --plaintext."
                )));
            }
        }
        // Whichever workspace the login turns out to be, all but one of
        // these would be copied out of the keyring.
        None if parts.oauth.len() > 1 => {
            let names = parts
                .oauth
                .iter()
                .map(|name| format!("\"{name}\""))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(Error::invalid(
                "Would write another workspace's OAuth login to a plaintext file",
            )
            .with_hint(format!(
                "Log out of all but one of {names} first, or log in without --plaintext."
            )));
        }
        None => {}
    }
    Ok(Storage::Plaintext)
}

/// The credentials file at a path and the keyring holding its credentials,
/// ready to change.
pub struct Credentials<'k> {
    path: PathBuf,
    keyring: &'k dyn Keyring,
    lock_timeout: Duration,
}

impl fmt::Debug for Credentials<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("path", &self.path)
            .field("lock_timeout", &self.lock_timeout)
            .finish_non_exhaustive()
    }
}

impl<'k> Credentials<'k> {
    pub fn new(path: &Path, keyring: &'k dyn Keyring) -> Self {
        Self {
            path: path.to_owned(),
            keyring,
            lock_timeout: StoreLock::DEFAULT_TIMEOUT,
        }
    }

    /// How long to wait for another process's lock before failing.
    pub fn with_lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    /// Takes the store lock, blocking the thread while another process
    /// holds it.
    pub fn lock(&self) -> Result<Locked<'_>> {
        let lock = StoreLock::acquire(&self.path, self.lock_timeout)?;
        Ok(self.locked_by(lock))
    }

    /// [`Credentials::lock`] for async code.
    pub async fn lock_async(&self) -> Result<Locked<'_>> {
        let lock = StoreLock::acquire_async(&self.path, self.lock_timeout).await?;
        Ok(self.locked_by(lock))
    }

    /// The credentials under `lock`, a store lock this process already
    /// holds, as taken by [`StoreLock::acquire`] for this file.
    pub fn locked_by(&self, lock: StoreLock) -> Locked<'_> {
        Locked {
            path: &self.path,
            keyring: self.keyring,
            lock,
        }
    }

    /// [`Locked::add`] under its own lock.
    pub fn add(
        &self,
        workspace: &str,
        credential: StoredCredential,
        plaintext: bool,
        expected: Storage,
    ) -> Result<Added, AddError> {
        self.lock()
            .map_err(AddError::not_installed)?
            .add(workspace, credential, plaintext, expected)
    }

    /// [`Locked::remove`] under its own lock.
    pub fn remove(&self, workspace: &str, expected: CredentialKind) -> Result<Removed> {
        self.lock()?.remove(workspace, expected)
    }

    /// [`Locked::set_default`] under its own lock.
    pub fn set_default(&self, workspace: &str) -> Result<()> {
        self.lock()?.set_default(workspace)
    }

    /// [`Locked::migrate`] under its own lock.
    pub fn migrate(&self) -> Result<Vec<String>> {
        self.lock()?.migrate()
    }
}

/// The credentials while this process holds the store lock, released when
/// dropped. Each method reads the file again first.
pub struct Locked<'c> {
    path: &'c Path,
    keyring: &'c dyn Keyring,
    lock: StoreLock,
}

impl fmt::Debug for Locked<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Locked")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// What [`Locked::add`] did.
#[derive(Debug)]
pub struct Added {
    /// The workspace was stored before, so its credential was replaced.
    pub existed: bool,
    pub storage: Storage,
    /// A keyring-layout file became a plaintext file.
    pub converted: bool,
    /// The stored workspaces afterwards, in file order.
    pub workspaces: Vec<String>,
    /// The OAuth grant the new credential replaced. Nothing references it
    /// any more, so the caller revokes it.
    pub superseded: Option<OAuthGrant>,
    /// Problems that did not undo the change.
    pub warnings: Vec<ChangeWarning>,
}

/// A problem that did not undo a change.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChangeWarning {
    /// Saving the file reported `error`, but reading it back showed the
    /// change in place.
    SaveReported { error: String },
    /// The keyring entry the change left unreferenced could not be deleted.
    StaleEntry {
        workspace: String,
        kind: CredentialKind,
        error: String,
    },
    /// The OAuth grant a new credential replaced could not be read, so it
    /// cannot be revoked.
    UnreadableGrant { workspace: String },
}

impl fmt::Display for ChangeWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SaveReported { error } => write!(
                f,
                "Saving the credentials file reported an error, but the change is in place: {error}"
            ),
            Self::StaleEntry {
                workspace,
                kind,
                error,
            } => write!(
                f,
                "Could not delete the old {} for workspace \"{workspace}\" from the system keyring: {error}",
                kind.label()
            ),
            Self::UnreadableGrant { workspace } => write!(
                f,
                "Could not read the previous OAuth login for workspace \"{workspace}\" to revoke \
                 it; it stays authorized at Linear until you revoke it at {SECURITY_SETTINGS}."
            ),
        }
    }
}

/// Why [`Locked::add`] failed, and whether the new credential may be in
/// place anyway.
#[derive(Debug)]
pub struct AddError {
    pub error: Error,
    pub installed: Installed,
}

/// Whether a failed [`Locked::add`] left its credential stored.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Installed {
    /// Nothing references the new credential: a fresh OAuth grant can be
    /// revoked.
    No,
    /// The new credential may be stored and in use; it must not be revoked.
    Unknown,
}

impl AddError {
    fn not_installed(error: Error) -> Self {
        Self {
            error,
            installed: Installed::No,
        }
    }

    fn unknown(error: Error) -> Self {
        Self {
            error,
            installed: Installed::Unknown,
        }
    }
}

impl From<AddError> for Error {
    fn from(error: AddError) -> Self {
        error.error
    }
}

/// What [`Locked::remove`] did.
#[derive(Debug)]
pub struct Removed {
    /// The kind of credential removed.
    pub kind: CredentialKind,
    /// The default workspace afterwards; with one workspace left, that one.
    pub default: Option<String>,
}

impl Locked<'_> {
    /// Gives up the credentials, keeping the store lock.
    pub fn into_lock(self) -> StoreLock {
        self.lock
    }

    /// `workspace` as the file and keyring hold it now; see [`file::reload`].
    pub fn reload(&self, workspace: &str) -> Result<Reloaded> {
        file::reload(self.path, self.keyring, workspace)
    }

    /// Adds or replaces `workspace`'s credential, kept where
    /// [`storage`] decides. That decision is made again on the file as it is
    /// now; if it is no longer `expected` (the one made before asking for
    /// the credential), nothing is changed.
    ///
    /// In the keyring layout, replacing a credential of the same kind is one
    /// keyring write. Switching kinds writes the new slot, saves the file,
    /// then deletes the old slot (a failure there is a warning). If saving
    /// fails, the file is read back: when it references the new credential
    /// the add succeeds with a warning; otherwise the new slot is deleted
    /// and the error says the credential is [`Installed::No`].
    ///
    /// A plaintext add to a keyring-layout file copies every other
    /// workspace's API key from the keyring into the file.
    pub fn add(
        &self,
        workspace: &str,
        credential: StoredCredential,
        plaintext: bool,
        expected: Storage,
    ) -> Result<Added, AddError> {
        let before = self.read().map_err(AddError::not_installed)?;
        let storage = storage(&before, Some(workspace), credential.kind(), plaintext)
            .map_err(AddError::not_installed)?;
        if storage != expected {
            return Err(AddError::not_installed(changed()));
        }
        match storage {
            Storage::Keyring => self.add_to_keyring(before, workspace, credential),
            Storage::MatchingPlaintext | Storage::Plaintext => {
                self.add_to_file(before, workspace, credential, storage)
            }
        }
    }

    fn add_to_keyring(
        &self,
        before: FileParts,
        workspace: &str,
        credential: StoredCredential,
    ) -> Result<Added, AddError> {
        assert!(
            before.format == CredentialFormat::Metadata || before.workspaces.is_empty(),
            "only a file without plaintext credentials stores them in the keyring"
        );
        let kind = credential.kind();
        let old = before.kind(workspace);
        let value = credential
            .to_keyring_value()
            .map_err(|error| AddError::not_installed(too_large(workspace, error)))?;
        let mut warnings = Vec::new();
        let superseded = match old {
            Some(CredentialKind::OAuth) => superseded_grant(self.keyring, workspace, &mut warnings),
            Some(CredentialKind::ApiKey) | None => None,
        };
        self.keyring
            .set(Slot::from(kind), workspace, &value)
            .context(format!(
                "Failed to store {} in system keyring for workspace \"{workspace}\"",
                kind.label()
            ))
            .map_err(|error| {
                // Rewriting the slot the file already references may have
                // happened despite the error.
                if old == Some(kind) {
                    AddError::unknown(error)
                } else {
                    AddError::not_installed(error)
                }
            })?;
        let mut after = before.clone();
        after.format = CredentialFormat::Metadata;
        list(&mut after, workspace);
        match kind {
            CredentialKind::OAuth => after.oauth.insert(workspace.to_owned()),
            CredentialKind::ApiKey => after.oauth.remove(workspace),
        };
        if after != before
            && let Err(error) = self.save(&after)
        {
            let referenced = |actual: &FileParts| {
                actual.format == CredentialFormat::Metadata && actual.kind(workspace) == Some(kind)
            };
            match self.read() {
                Ok(actual) if referenced(&actual) => warnings.push(ChangeWarning::SaveReported {
                    error: error.to_string(),
                }),
                Ok(_) => {
                    let mut error = error;
                    error.push_message(&format!("; the new {} was not stored", kind.label()));
                    if let Err(cleanup) = self.keyring.delete(Slot::from(kind), workspace) {
                        error.push_message(&format!(
                            "; could not remove its keyring entry: {cleanup}"
                        ));
                    }
                    return Err(AddError::not_installed(error));
                }
                Err(reread) => return Err(AddError::unknown(unverified(error, &reread))),
            }
        }
        if let Some(old) = old.filter(|old| *old != kind)
            && let Err(error) = self.keyring.delete(Slot::from(old), workspace)
        {
            warnings.push(ChangeWarning::StaleEntry {
                workspace: workspace.to_owned(),
                kind: old,
                error: error.to_string(),
            });
        }
        Ok(Added {
            existed: old.is_some(),
            storage: Storage::Keyring,
            converted: false,
            workspaces: after.workspaces,
            superseded,
            warnings,
        })
    }

    fn add_to_file(
        &self,
        before: FileParts,
        workspace: &str,
        credential: StoredCredential,
        storage: Storage,
    ) -> Result<Added, AddError> {
        let old = before.kind(workspace);
        let converted = before.format == CredentialFormat::Metadata;
        let mut after = before.clone();
        let mut superseded = None;
        let mut stale = None;
        let mut warnings = Vec::new();
        if converted {
            for name in before.workspaces.iter().filter(|name| *name != workspace) {
                // `storage` refused files holding another workspace's grant.
                let key = SlotRead::read(self.keyring, CredentialKind::ApiKey, name)
                    .into_credential()
                    .ok_or_else(|| AddError::not_installed(unreadable_key(name)))?;
                after.inline.insert(name.clone(), key);
            }
            if old == Some(CredentialKind::OAuth) {
                superseded = superseded_grant(self.keyring, workspace, &mut warnings);
            }
            // The file holds the credential now; its keyring slot is unused.
            stale = old;
            after.format = CredentialFormat::Inline;
            after.oauth.clear();
        } else if let Some(StoredCredential::OAuth(grant)) = before.inline.get(workspace) {
            superseded = Some(grant.clone());
        }
        after
            .inline
            .insert(workspace.to_owned(), credential.clone());
        list(&mut after, workspace);
        if let Err(error) = self.save(&after) {
            match self.read() {
                Ok(actual) if actual.inline.get(workspace) == Some(&credential) => {
                    warnings.push(ChangeWarning::SaveReported {
                        error: error.to_string(),
                    });
                }
                Ok(_) => return Err(AddError::not_installed(error)),
                Err(reread) => return Err(AddError::unknown(unverified(error, &reread))),
            }
        }
        if let Some(stale) = stale
            && let Err(error) = self.keyring.delete(Slot::from(stale), workspace)
        {
            warnings.push(ChangeWarning::StaleEntry {
                workspace: workspace.to_owned(),
                kind: stale,
                error: error.to_string(),
            });
        }
        Ok(Added {
            existed: old.is_some(),
            storage,
            converted,
            workspaces: after.workspaces,
            superseded,
            warnings,
        })
    }

    /// Removes `workspace`, deleting its keyring entry first. The next
    /// workspace becomes the default when the default is removed. Nothing
    /// is removed if its credential is no longer of the `expected` kind, the
    /// one the caller decided on: an OAuth login that replaced an API key
    /// since is not forgotten without being revoked.
    pub fn remove(&self, workspace: &str, expected: CredentialKind) -> Result<Removed> {
        let mut parts = self.read()?;
        let Some(kind) = parts.kind(workspace) else {
            return Err(no_longer_stored(workspace));
        };
        if kind != expected {
            return Err(changed());
        }
        if parts.format == CredentialFormat::Metadata {
            self.keyring
                .delete(Slot::from(kind), workspace)
                .context(format!(
                    "Failed to remove {} from system keyring for workspace \"{workspace}\"",
                    kind.label()
                ))?;
        }
        parts.workspaces.retain(|name| name != workspace);
        parts.oauth.remove(workspace);
        parts.inline.remove(workspace);
        if parts.default.as_deref() == Some(workspace) {
            parts.default = parts.workspaces.first().cloned();
        }
        self.save(&parts)?;
        Ok(Removed {
            kind,
            default: parts.effective_default().map(str::to_owned),
        })
    }

    /// Makes `workspace` the default. It must still be stored.
    pub fn set_default(&self, workspace: &str) -> Result<()> {
        let mut parts = self.read()?;
        if !parts.has(workspace) {
            return Err(no_longer_stored(workspace));
        }
        parts.default = Some(workspace.to_owned());
        self.save(&parts)
    }

    /// Moves every plaintext credential to its keyring slot and returns the
    /// migrated workspaces; nothing to move is an empty list. If one store
    /// fails, the entries this call wrote are deleted again and the file is
    /// left as it was.
    pub fn migrate(&self) -> Result<Vec<String>> {
        let parts = self.read()?;
        if parts.format != CredentialFormat::Inline {
            return Ok(Vec::new());
        }
        let mut written: Vec<(&str, Slot)> = Vec::new();
        for name in &parts.workspaces {
            let credential = parts
                .inline
                .get(name)
                .expect("a plaintext credentials file has a credential for every workspace");
            let kind = credential.kind();
            let stored = credential
                .to_keyring_value()
                .map_err(|error| too_large(name, error))
                .and_then(|value| {
                    self.keyring
                        .set(Slot::from(kind), name, &value)
                        .context(format!(
                            "Failed to store {} in system keyring for workspace \"{name}\"",
                            kind.label()
                        ))
                });
            if let Err(mut error) = stored {
                for (written, slot) in &written {
                    if let Err(cleanup) = self.keyring.delete(*slot, written) {
                        error.push_message(&format!(
                            "; could not remove the new keyring entry for \"{written}\": {cleanup}"
                        ));
                    }
                }
                return Err(error);
            }
            written.push((name, Slot::from(kind)));
        }
        let after = FileParts {
            format: CredentialFormat::Metadata,
            workspaces: parts.workspaces.clone(),
            default: parts.default.clone(),
            oauth: parts
                .inline
                .iter()
                .filter(|(_, credential)| credential.kind() == CredentialKind::OAuth)
                .map(|(name, _)| name.clone())
                .collect(),
            inline: std::collections::BTreeMap::new(),
        };
        // If saving fails, the credentials already stored in the keyring stay
        // there.
        self.save(&after)?;
        Ok(parts.workspaces)
    }

    /// Replaces `workspace`'s OAuth grant with `grant`, a refreshed one: one
    /// keyring write, or a file rewrite for a plaintext file. Fails if the
    /// workspace is gone or no longer has an OAuth grant.
    pub fn update_oauth(&self, workspace: &str, grant: &OAuthGrant) -> Result<()> {
        let mut parts = self.read()?;
        if parts.kind(workspace) != Some(CredentialKind::OAuth) {
            return Err(changed());
        }
        match parts.format {
            CredentialFormat::Metadata => {
                let value = grant
                    .to_keyring_value()
                    .map_err(|error| too_large(workspace, error))?;
                self.keyring
                    .set(Slot::OAuth, workspace, &value)
                    .context(format!(
                        "Failed to store the refreshed OAuth login in system keyring for workspace \"{workspace}\""
                    ))
            }
            CredentialFormat::Inline => {
                parts
                    .inline
                    .insert(workspace.to_owned(), StoredCredential::OAuth(grant.clone()));
                self.save(&parts)
            }
        }
    }

    fn read(&self) -> Result<FileParts> {
        file::read_parts(self.path)
    }

    fn save(&self, parts: &FileParts) -> Result<()> {
        let contents = render(parts)?;
        write_private(self.path, contents.as_bytes()).map_err(|error| {
            Error::new(format!(
                "Failed to write credentials file at {}: {error}",
                self.path.display()
            ))
            .with_source(error)
        })
    }
}

/// Lists `workspace` if it is not yet; a first workspace becomes the
/// default.
fn list(parts: &mut FileParts, workspace: &str) {
    if !parts.has(workspace) {
        parts.workspaces.push(workspace.to_owned());
    }
    if parts.workspaces.len() == 1 {
        parts.default = Some(workspace.to_owned());
    }
}

/// The OAuth grant in `workspace`'s keyring slot, which a new credential
/// is replacing. Every login is a grant of its own, which stays authorized
/// until revoked whatever replaces it locally (another key, another app's
/// grant, or another user's grant through the same app), so the caller
/// revokes it. When it cannot be read, a warning says it stays authorized:
/// the replacement goes ahead, but nothing can revoke the grant.
fn superseded_grant(
    keyring: &dyn Keyring,
    workspace: &str,
    warnings: &mut Vec<ChangeWarning>,
) -> Option<OAuthGrant> {
    match SlotRead::read(keyring, CredentialKind::OAuth, workspace).into_credential() {
        Some(StoredCredential::OAuth(grant)) => Some(grant),
        Some(StoredCredential::ApiKey(_)) | None => {
            warnings.push(ChangeWarning::UnreadableGrant {
                workspace: workspace.to_owned(),
            });
            None
        }
    }
}

/// The error when the stored credentials changed under a command: a
/// workspace it was using was removed, or switched to another kind of
/// credential.
pub(crate) fn changed() -> Error {
    Error::new("Credentials changed while this command ran").with_hint("Run the command again.")
}

fn no_longer_stored(workspace: &str) -> Error {
    Error::new(format!("Workspace \"{workspace}\" is no longer stored"))
        .with_hint("Run `linear auth list` to see the stored workspaces.")
}

fn unreadable_key(workspace: &str) -> Error {
    Error::new(format!(
        "Could not read the API key for workspace \"{workspace}\" from the system keyring"
    ))
    .with_hint(format!(
        "Log in without --plaintext, or run `linear auth logout {workspace}` first."
    ))
}

fn too_large(workspace: &str, error: InvalidGrant) -> Error {
    Error::new(format!(
        "Cannot store the OAuth login for workspace \"{workspace}\" in the system keyring: {error}"
    ))
    .with_source(error)
}

/// A save error after which the file could not be read to see whether the
/// change happened.
fn unverified(mut error: Error, reread: &Error) -> Error {
    error.push_message(&format!(
        "; reading the file back to check the change failed too: {reread}"
    ));
    error
}

/// The file's TOML: `default` first, then either the workspace list (and
/// the OAuth list, when any workspace has a grant) or one entry per
/// workspace, sorted by name: `<workspace> = "<key>"` for an API key, a
/// `[<workspace>]` table for an OAuth grant.
fn render(parts: &FileParts) -> Result<String> {
    let mut names: Vec<&str> = parts.workspaces.iter().map(String::as_str).collect();
    names.sort_unstable();
    let rendered = match parts.format {
        CredentialFormat::Metadata => {
            assert!(
                parts.inline.is_empty() && parts.oauth.iter().all(|name| parts.has(name)),
                "a keyring credentials file holds no secrets and lists every OAuth workspace"
            );
            toml::to_string(&KeyringFile {
                default: parts.default.as_deref(),
                workspaces: names,
                oauth: parts.oauth.iter().map(String::as_str).collect(),
            })
        }
        CredentialFormat::Inline => {
            if let Some(reserved) = names.iter().find(|name| PLAINTEXT_RESERVED.contains(name)) {
                return Err(Error::new(format!(
                    "A workspace named \"{reserved}\" cannot be stored in a plaintext credentials file"
                )));
            }
            let mut table = toml::Table::new();
            if let Some(default) = &parts.default {
                table.insert("default".to_owned(), toml::Value::String(default.clone()));
            }
            // TOML writes the plain values before the tables.
            for name in names {
                let credential = parts
                    .inline
                    .get(name)
                    .expect("a plaintext credentials file has a credential for every workspace");
                let value = match credential {
                    StoredCredential::ApiKey(key) => toml::Value::String(key.expose().to_owned()),
                    StoredCredential::OAuth(grant) => toml::Value::Table(grant.to_table()),
                };
                table.insert(name.to_owned(), value);
            }
            toml::to_string(&table)
        }
    };
    Ok(rendered.expect("credentials always serialize as TOML"))
}

#[derive(Serialize)]
struct KeyringFile<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    default: Option<&'a str>,
    workspaces: Vec<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    oauth: Vec<&'a str>,
}

/// Replaces the file at `path` with `contents` atomically, readable only by
/// its owner, creating its directory if needed. A symlinked credentials file
/// (as dotfile managers make) keeps its link: the file it points to is
/// replaced.
fn write_private(path: &Path, contents: &[u8]) -> io::Result<()> {
    let target = credentials_target(path)?;
    if let Some(parent) = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        private_file::create_dir_all(parent)?;
    }
    private_file::write_atomic(&target, contents)
}

#[cfg(test)]
mod tests;
