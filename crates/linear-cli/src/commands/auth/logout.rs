//! `auth logout`: forget a workspace's credential, revoking an OAuth login
//! at Linear first.
use super::revoke::{self, Revocation, SECURITY_SETTINGS};
use crate::auth::file::Reloaded;
use crate::auth::mutation::{self, Credentials, Removed};
use crate::auth::oauth::{self, token::TokenClient};
use crate::auth::{CredentialKind, SlotRead, StoredCredential};
use crate::cli::auth::AuthLogout;
use crate::commands::outcome;
use crate::ctx::Ctx;
use crate::error::{Error, Failure, Result, ResultExt};
use crate::platform::prompt::Choice;
use crate::platform::style;

pub fn run(ctx: &Ctx, args: &AuthLogout) -> Result<()> {
    logout(ctx, args).context("Failed to logout")
}

fn logout(ctx: &Ctx, args: &AuthLogout) -> Result<()> {
    let credentials = super::credentials(ctx)?;
    let store = ctx.credentials()?;
    if store.workspaces().is_empty() {
        return Err(Error::auth("No workspaces configured"));
    }
    let named = super::named_workspace(ctx, args.workspace_name.as_deref())?;
    let workspace = match (named, store.workspaces()) {
        (Some(name), _) if store.kind(name).is_none() => {
            return Err(Error::invalid(format!("Workspace not found: {name}")));
        }
        (Some(name), _) => name.to_owned(),
        (None, [only]) => only.clone(),
        (None, workspaces) => {
            if !ctx.interactive() {
                return Err(Error::invalid("No workspace given")
                    .with_hint("Name it: `linear auth logout <workspace>`."));
            }
            pick(ctx, workspaces, store.default())?
        }
    };
    let kind = store
        .kind(&workspace)
        .expect("the workspace to log out of is one the store lists");
    let revoking = kind == CredentialKind::OAuth && !args.local_only;
    // Refused before asking: the login would never be sent there.
    let endpoints = if revoking {
        Some(oauth::endpoints(ctx.options().endpoint())?)
    } else {
        None
    };
    let question = format!("Remove credentials for workspace \"{workspace}\"?");
    if !args.confirm.yes && !ctx.confirm(&question, "--yes")? {
        return outcome::canceled(ctx);
    }
    let (removed, revocation) = match endpoints {
        Some(endpoints) => {
            let (removed, revocation) =
                revoke_and_remove(ctx, &credentials, &workspace, &endpoints)?;
            (removed, Some(revocation))
        }
        None => {
            let _spinner = ctx.spinner(true, "");
            // Removes nothing if the kind changed since the question: an
            // OAuth login that replaced an API key would not be revoked.
            (credentials.remove(&workspace, kind)?, None)
        }
    };
    let mut output = outcome::done("Removed", "credentials for workspace", &workspace, None);
    // Only a revocation Linear confirmed is reported as one; the access
    // token of one it did not may work until it expires (warned below).
    match &revocation {
        Some(Revocation::Ended) => output.push_str("  Revoked the OAuth login at Linear\n"),
        Some(Revocation::AccessMayLinger { .. }) => {
            output.push_str("  The OAuth login can no longer be renewed\n");
        }
        // A failed revocation keeps the login (see `revoke_and_remove`).
        Some(Revocation::Failed(_)) | None => {}
    }
    if let Some(default) = removed.default {
        output.push_str(&format!("  Default workspace is now: {default}\n"));
    }
    ctx.print(output)?;
    let warning = match (revocation, removed.kind) {
        (Some(Revocation::AccessMayLinger { until }), _) => Some(revoke::lingering_access(until)),
        (None, CredentialKind::OAuth) => Some(format!(
            "Warning: {workspace} stays authorized at Linear until you revoke it at \
             {SECURITY_SETTINGS}."
        )),
        (Some(Revocation::Ended | Revocation::Failed(_)), _) | (None, CredentialKind::ApiKey) => {
            None
        }
    };
    match warning {
        Some(warning) => ctx.eprint(format!(
            "{}\n",
            style::warning(&warning, ctx.terminal().stderr_color())
        )),
        None => Ok(()),
    }
}

/// Revokes `workspace`'s OAuth login at Linear and forgets it, holding the
/// store lock throughout so the login revoked is the one removed. When
/// Linear may not have revoked it, it is kept and the command fails.
fn revoke_and_remove(
    ctx: &Ctx,
    credentials: &Credentials,
    workspace: &str,
    endpoints: &oauth::OAuthEndpoints,
) -> Result<(Removed, Revocation)> {
    let tokens =
        TokenClient::new(&endpoints.client_config(ctx.config().network_env.client_config()))?;
    let _spinner = ctx.spinner(true, "");
    let locked = credentials.lock()?;
    let grant = match locked.reload(workspace)? {
        Reloaded::Present {
            kind: CredentialKind::OAuth,
            credential: SlotRead::Hit(StoredCredential::OAuth(grant)),
        } => grant,
        // `--local-only` would need the keyring as well, to delete the
        // entry: only access helps, and Linear can end the login meanwhile.
        Reloaded::Present {
            kind: CredentialKind::OAuth,
            credential: SlotRead::Failed(_),
        } => {
            return Err(Error::failed(
                Failure::Auth,
                format!(
                    "Cannot read the OAuth login for workspace \"{workspace}\" to revoke it: the \
                     system keyring could not be read"
                ),
            )
            .with_hint(format!(
                "Restore access to the system keyring and run the logout again. To end the login \
                 at Linear now, revoke it at {SECURITY_SETTINGS}."
            )));
        }
        Reloaded::Present {
            kind: CredentialKind::OAuth,
            credential:
                SlotRead::Hit(StoredCredential::ApiKey(_)) | SlotRead::Miss | SlotRead::Corrupt,
        } => {
            return Err(Error::failed(
                Failure::Auth,
                format!("Cannot read the OAuth login for workspace \"{workspace}\" to revoke it"),
            )
            .with_hint(format!(
                "Pass --local-only to forget it here without revoking it, then revoke it at \
                 {SECURITY_SETTINGS}."
            )));
        }
        Reloaded::Present {
            kind: CredentialKind::ApiKey,
            ..
        }
        | Reloaded::Absent => return Err(mutation::changed()),
    };
    match ctx.block_on(revoke::revoke(&tokens, endpoints, &grant)) {
        Revocation::Failed(failure) => {
            let reason = Error::from(failure);
            Err(Error::failed(
                Failure::Unavailable,
                format!(
                    "Could not revoke the OAuth login for workspace \"{workspace}\" at Linear: {}",
                    reason.message()
                ),
            )
            .with_hint(format!(
                "Try again, or pass --local-only to forget it here; it stays authorized until \
             revoked at {SECURITY_SETTINGS}."
            )))
        }
        revocation @ (Revocation::Ended | Revocation::AccessMayLinger { .. }) => {
            Ok((locked.remove(workspace, CredentialKind::OAuth)?, revocation))
        }
    }
}

fn pick(ctx: &Ctx, workspaces: &[String], default: Option<&str>) -> Result<String> {
    let choices = workspaces
        .iter()
        .map(|name| {
            let label = if default == Some(name.as_str()) {
                format!("{name} (default)")
            } else {
                name.clone()
            };
            Choice::new(label, name.clone())
        })
        .collect();
    ctx.prompter()?.select("Workspace to remove:", choices)
}
