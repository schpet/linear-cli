//! An OAuth login in use: the grant a command authenticates with, renewed
//! before any request would carry an access token that is about to expire.
//!
//! The grant is checked before every send. While it has more than five
//! minutes left and Linear has not rejected it, its access token is used as
//! it is, with no lock and no I/O. Otherwise the session takes the store
//! lock, reads the credential again bypassing every cache, and either adopts
//! a grant another process has already renewed or refreshes it with Linear,
//! saving the new grant before using it. Linear rotates the refresh token on
//! every refresh, so two processes refreshing the same grant at once would
//! leave one of them with a dead token; the lock and the re-read prevent
//! that.
//!
//! When Linear rejects an access token the session thought was fresh, the
//! client marks the session stale, so that the next request renews the grant.
//! That happens at most once per process: a second rejection after a renewal
//! is left to the user, with a hint to log in again.
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};

use super::OAuthEndpoints;
use super::token::{OAuthFailure, TokenClient};
use crate::auth::SlotRead;
use crate::auth::credential::{CredentialKind, OAuthGrant, StoredCredential};
use crate::auth::file::Reloaded;
use crate::auth::keyring::{Keyring, LookupFailureCategory};
use crate::auth::lock::StoreLock;
use crate::auth::mutation::{self, Credentials, Locked};
use crate::client::AuthHeader;
use crate::error::{Error, Failure, Result};

/// How long an access token must still be valid to be sent: a request made
/// with it, or a command that prints it for a script, should not outlive it.
pub const FRESH_MARGIN: TimeDelta = TimeDelta::minutes(5);

/// The current time; tests substitute their own.
pub type Clock = Box<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// What an [`OAuthSession`] is built from.
pub struct SessionInit {
    /// The stored workspace the grant belongs to.
    pub workspace: String,
    /// Whether that workspace is the default, so that a hint to log in again
    /// can leave out `--workspace`.
    pub is_default: bool,
    /// Whether the grant is in a plaintext credentials file, so that a hint
    /// to log in again includes `--plaintext`, without which the login is
    /// refused there.
    pub plaintext: bool,
    /// The credentials file the grant was read from.
    pub credentials_path: PathBuf,
    /// The keyring holding the credentials file's grants.
    pub keyring: Box<dyn Keyring>,
    pub endpoints: OAuthEndpoints,
    pub tokens: TokenClient,
    /// The grant as read when the command started.
    pub grant: OAuthGrant,
}

/// One workspace's OAuth login for the life of a command. Shared by every
/// request of the command's client.
pub struct OAuthSession {
    workspace: String,
    is_default: bool,
    plaintext: bool,
    credentials_path: PathBuf,
    /// Shared with the blocking tasks that read and save the grant.
    keyring: Arc<dyn Keyring>,
    endpoints: OAuthEndpoints,
    tokens: TokenClient,
    clock: Clock,
    lock_timeout: Duration,
    state: Mutex<State>,
}

struct State {
    grant: OAuthGrant,
    /// Linear rejected the current access token; renew before the next send.
    stale: bool,
    /// The grant was renewed after a stale mark, so a further rejection is
    /// not retried.
    renewed_after_stale: bool,
}

impl fmt::Debug for OAuthSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthSession")
            .field("workspace", &self.workspace)
            .field("credentials_path", &self.credentials_path)
            .finish_non_exhaustive()
    }
}

impl OAuthSession {
    pub fn new(init: SessionInit) -> Self {
        Self {
            workspace: init.workspace,
            is_default: init.is_default,
            plaintext: init.plaintext,
            credentials_path: init.credentials_path,
            keyring: Arc::from(init.keyring),
            endpoints: init.endpoints,
            tokens: init.tokens,
            clock: Box::new(Utc::now),
            lock_timeout: StoreLock::DEFAULT_TIMEOUT,
            state: Mutex::new(State {
                grant: init.grant,
                stale: false,
                renewed_after_stale: false,
            }),
        }
    }

    /// Where the session renews and revokes its grant.
    pub fn endpoints(&self) -> &OAuthEndpoints {
        &self.endpoints
    }

    /// The session with `clock` in place of the system time.
    #[cfg(test)]
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// The session with a shorter wait for the store lock.
    #[cfg(test)]
    pub fn with_lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    /// The `Authorization` header to send now: the current access token
    /// while it is fresh and accepted, otherwise one renewed first (see the
    /// module documentation).
    pub async fn header(&self) -> Result<AuthHeader> {
        let now = (self.clock)();
        let seen = {
            let state = self.state();
            if usable(&state, now) {
                return Ok(AuthHeader::bearer(&state.grant));
            }
            state.grant.clone()
        };
        let lock = Credentials::new(&self.credentials_path, self.keyring.as_ref())
            .with_lock_timeout(self.lock_timeout)
            .lock_async()
            .await?
            .into_lock();
        let grant = self.renew(lock, &seen).await?;
        Ok(AuthHeader::bearer(&grant))
    }

    /// Notes that Linear rejected `used`, a header from this session, as an
    /// authentication failure, so that the next [`OAuthSession::header`]
    /// renews the grant even if it has not expired. Ignored when the grant
    /// has already been replaced since `used` was handed out, and after one
    /// renewal for a stale mark: a token Linear rejects right after a
    /// renewal needs a new login, not another refresh.
    pub fn mark_stale(&self, used: &AuthHeader) {
        let mut state = self.state();
        if state.renewed_after_stale {
            return;
        }
        if state.grant.access_token() == used.secret() {
            state.stale = true;
        }
    }

    /// Under the store lock, held until it returns: the grant to use
    /// instead of `seen`, the one that was not usable.
    async fn renew(&self, lock: StoreLock, seen: &OAuthGrant) -> Result<OAuthGrant> {
        let now = (self.clock)();
        // Another request of this command may have renewed it while this
        // one waited for the lock.
        {
            let state = self.state();
            if state.grant != *seen && usable(&state, now) {
                return Ok(state.grant.clone());
            }
        }
        let workspace = self.workspace.clone();
        let (reloaded, lock) = self
            .with_locked(lock, move |locked| locked.reload(&workspace))
            .await?;
        let stored = self.reload(reloaded?)?;
        // A renewal keeps the client and login id a grant was issued with,
        // so a stored grant with another is a new login, perhaps by someone
        // else through the same app: never adopted or renewed in place of
        // the one this command started with.
        if stored.client_id() != seen.client_id() || stored.login_id() != seen.login_id() {
            return Err(mutation::changed());
        }
        // Another process renewed it.
        if stored.access_token() != seen.access_token() && stored.is_fresh(now, FRESH_MARGIN) {
            return Ok(self.adopt(stored));
        }
        let renewed = self.refresh(&stored).await?;
        self.persist(lock, &renewed).await?;
        Ok(self.adopt(renewed))
    }

    /// Runs `work` on the credentials under `lock`, on a blocking thread:
    /// reading or saving a grant may wait on a keyring helper, which must
    /// not stall the requests of other workspaces on the command's
    /// single-threaded runtime. Hands the lock back, still held.
    async fn with_locked<T: Send + 'static>(
        &self,
        lock: StoreLock,
        work: impl FnOnce(&Locked<'_>) -> T + Send + 'static,
    ) -> Result<(T, StoreLock)> {
        let path = self.credentials_path.clone();
        let keyring = Arc::clone(&self.keyring);
        let task = tokio::task::spawn_blocking(move || {
            let credentials = Credentials::new(&path, keyring.as_ref());
            let locked = credentials.locked_by(lock);
            let output = work(&locked);
            (output, locked.into_lock())
        });
        match task.await {
            Ok(done) => Ok(done),
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(error) => Err(Error::new(format!(
                "Using the stored OAuth login for workspace \"{}\" was cancelled",
                self.workspace
            ))
            .with_source(error)),
        }
    }

    /// The workspace's grant in `reloaded`, as stored now. A workspace that
    /// is gone or no longer an OAuth login means someone changed the
    /// credentials while this command ran.
    fn reload(&self, reloaded: Reloaded) -> Result<OAuthGrant> {
        let workspace = &self.workspace;
        let credential = match reloaded {
            Reloaded::Absent
            | Reloaded::Present {
                kind: CredentialKind::ApiKey,
                ..
            } => return Err(mutation::changed()),
            Reloaded::Present {
                kind: CredentialKind::OAuth,
                credential,
            } => credential,
        };
        match credential {
            SlotRead::Hit(StoredCredential::OAuth(grant)) => Ok(grant),
            SlotRead::Hit(StoredCredential::ApiKey(_)) => Err(mutation::changed()),
            SlotRead::Miss | SlotRead::Corrupt => Err(Error::auth(format!(
                "The stored OAuth login for workspace \"{workspace}\" is missing or unreadable"
            ))
            .with_hint(self.login_hint())),
            SlotRead::Failed(category) => Err(Error::new(format!(
                "Failed to read the OAuth login for workspace \"{workspace}\" from the system \
                 keyring: {}",
                keyring_reason(category)
            ))),
        }
    }

    /// Refreshes `grant` with Linear, with the client id it was issued to.
    /// A network failure or timeout is retried once with the same refresh
    /// token: Linear answers a repeated refresh within 30 minutes with the
    /// same new tokens.
    async fn refresh(&self, grant: &OAuthGrant) -> Result<OAuthGrant> {
        let requested_at = (self.clock)();
        let refresh = || {
            self.tokens
                .refresh(&self.endpoints, grant.client_id(), grant.refresh_token())
        };
        let tokens = match refresh().await {
            Err(OAuthFailure::Network { .. } | OAuthFailure::Timeout) => refresh().await,
            other => other,
        };
        tokens
            .and_then(|tokens| {
                tokens.into_grant(
                    grant.client_id().clone(),
                    grant.login_id().clone(),
                    requested_at,
                )
            })
            .map_err(|failure| self.refresh_error(failure))
    }

    /// Saves `grant` under `lock`, trying twice, then releases the lock. The
    /// refresh already replaced the old tokens at Linear, so if it cannot be
    /// saved the stored login may no longer work.
    async fn persist(&self, lock: StoreLock, grant: &OAuthGrant) -> Result<()> {
        let workspace = self.workspace.clone();
        let renewed = grant.clone();
        let (saved, _lock) = self
            .with_locked(lock, move |locked| {
                locked
                    .update_oauth(&workspace, &renewed)
                    .or_else(|_| locked.update_oauth(&workspace, &renewed))
            })
            .await?;
        saved.map_err(|error| {
            Error::new(format!(
                "The OAuth login for workspace \"{}\" was renewed at Linear but could not be \
                 saved: {error}",
                self.workspace
            ))
            .with_hint(format!(
                "Fix the problem and run the command again within 30 minutes; otherwise the \
                 next command may need `{}`.",
                self.login_command()
            ))
        })
    }

    /// Makes `grant` current and returns it.
    fn adopt(&self, grant: OAuthGrant) -> OAuthGrant {
        let mut state = self.state();
        if state.stale {
            state.stale = false;
            state.renewed_after_stale = true;
        }
        state.grant = grant.clone();
        grant
    }

    fn refresh_error(&self, failure: OAuthFailure) -> Error {
        let workspace = &self.workspace;
        match failure {
            OAuthFailure::InvalidGrant => Error::failed(
                Failure::Auth,
                format!("The OAuth login for workspace \"{workspace}\" has expired or was revoked"),
            )
            .with_hint(self.login_hint()),
            OAuthFailure::InvalidClient => Error::failed(
                Failure::Auth,
                format!(
                    "Linear refused the OAuth client id of the login for workspace \"{workspace}\""
                ),
            )
            .with_hint(self.login_hint()),
            other @ (OAuthFailure::RateLimited { .. }
            | OAuthFailure::Server { .. }
            | OAuthFailure::Network { .. }
            | OAuthFailure::Timeout
            | OAuthFailure::Redirected
            | OAuthFailure::Protocol { .. }) => Error::from(other).context(format!(
                "Failed to renew the OAuth login for workspace \"{workspace}\""
            )),
        }
    }

    /// The command that logs in to this workspace again.
    pub fn login_command(&self) -> String {
        let mut command = "linear auth login --oauth".to_owned();
        if self.plaintext {
            command.push_str(" --plaintext");
        }
        if !self.is_default {
            command.push_str(&format!(" --workspace {}", self.workspace));
        }
        command
    }

    fn login_hint(&self) -> String {
        format!("Run `{}` to log in again.", self.login_command())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .expect("no code panics while holding the session state")
    }

    #[cfg(test)]
    fn current(&self) -> OAuthGrant {
        self.state().grant.clone()
    }
}

/// Whether the current access token may be sent as it is.
fn usable(state: &State, now: DateTime<Utc>) -> bool {
    !state.stale && state.grant.is_fresh(now, FRESH_MARGIN)
}

fn keyring_reason(category: LookupFailureCategory) -> &'static str {
    match category {
        LookupFailureCategory::Unavailable => "system keyring unavailable",
        #[cfg(any(target_os = "linux", target_os = "macos", all(test, unix)))]
        LookupFailureCategory::Permission => "permission denied",
        LookupFailureCategory::Other => "lookup failed",
    }
}

#[cfg(test)]
mod tests;
