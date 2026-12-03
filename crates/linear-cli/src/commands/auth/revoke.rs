//! Revoking an OAuth login at Linear: on logout, and for a grant that
//! nothing stored references any more.
use chrono::{DateTime, Utc};

use crate::auth::credential::OAuthGrant;
use crate::auth::oauth::token::{OAuthFailure, RevokeOutcome, TokenClient, TokenHint};
use crate::auth::oauth::{self, OAuthEndpoints};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::platform::style;

pub use crate::auth::oauth::SECURITY_SETTINGS;

/// What revoking both tokens of a grant established.
#[derive(Debug)]
pub enum Revocation {
    /// The grant no longer works.
    Ended,
    /// The refresh token is revoked, but whether the access token is could
    /// not be told: it may keep working until it expires.
    AccessMayLinger { until: DateTime<Utc> },
    /// The grant may still work.
    Failed(OAuthFailure),
}

/// Revokes the access token, then the refresh token, and classifies the
/// pair as of now. Revoking the access token ends the whole grant at
/// Linear; the refresh token is revoked too in case it did not.
pub async fn revoke(
    tokens: &TokenClient,
    endpoints: &OAuthEndpoints,
    grant: &OAuthGrant,
) -> Revocation {
    let access = tokens
        .revoke(endpoints, grant.access_token(), TokenHint::AccessToken)
        .await;
    let refresh = tokens
        .revoke(endpoints, grant.refresh_token(), TokenHint::RefreshToken)
        .await;
    classify(access, refresh, grant.expires_at(), Utc::now())
}

/// The logout table. Only an access token Linear revoked (200) proves the
/// grant ended. Otherwise, with the refresh token revoked or already
/// invalid, the grant cannot be renewed, but the access token may keep
/// working until `expires_at` if that is after `now`: Linear has answered
/// 401 to revoking an access token it still accepted, once the refresh
/// token was gone. With the refresh token's revocation indeterminate too,
/// the grant may still work.
fn classify(
    access: RevokeOutcome,
    refresh: RevokeOutcome,
    expires_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Revocation {
    match (access, refresh) {
        (RevokeOutcome::Revoked, _) => Revocation::Ended,
        (
            RevokeOutcome::AlreadyInvalid | RevokeOutcome::Indeterminate(_),
            RevokeOutcome::Revoked | RevokeOutcome::AlreadyInvalid,
        ) => {
            if expires_at > now {
                Revocation::AccessMayLinger { until: expires_at }
            } else {
                Revocation::Ended
            }
        }
        (
            RevokeOutcome::AlreadyInvalid | RevokeOutcome::Indeterminate(_),
            RevokeOutcome::Indeterminate(failure),
        ) => Revocation::Failed(failure),
    }
}

/// The warning for a revoked refresh token whose access token may still
/// work until `until`.
pub fn lingering_access(until: DateTime<Utc>) -> String {
    format!(
        "Warning: Linear did not confirm revoking the current access token; it may keep working \
         until {}.",
        until.format("%Y-%m-%d %H:%M UTC")
    )
}

/// Revokes `grant`, which nothing stored references any more (`what` names
/// it, as in "the new OAuth login"), and warns on stderr when it may still
/// work. Never fails the command for that: the caller has its own outcome.
pub fn discard(ctx: &Ctx, grant: &OAuthGrant, what: &str) -> Result<()> {
    match discard_quietly(ctx, grant, what) {
        Some(warning) => ctx.eprint(format!(
            "{}\n",
            style::warning(&warning, ctx.terminal().stderr_color())
        )),
        None => Ok(()),
    }
}

/// [`discard`], returning the warning instead of printing it, for a caller
/// that revokes before any output that could fail.
pub fn discard_quietly(ctx: &Ctx, grant: &OAuthGrant, what: &str) -> Option<String> {
    let revocation = oauth::endpoints(ctx.options().endpoint()).and_then(|endpoints| {
        let tokens =
            TokenClient::new(&endpoints.client_config(ctx.config().network_env.client_config()))?;
        Ok(ctx.spin(true, revoke(&tokens, &endpoints, grant)))
    });
    match revocation {
        Ok(Revocation::Ended) => None,
        Ok(Revocation::AccessMayLinger { until }) => Some(lingering_access(until)),
        Ok(Revocation::Failed(failure)) => {
            Some(could_not_revoke(what, Error::from(failure).message()))
        }
        Err(error) => Some(could_not_revoke(what, error.message())),
    }
}

fn could_not_revoke(what: &str, reason: &str) -> String {
    format!(
        "Warning: Could not revoke {what} at Linear ({reason}). Revoke it at {SECURITY_SETTINGS}."
    )
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use reqwest::StatusCode;

    use super::{Revocation, RevokeOutcome, classify};
    use crate::auth::oauth::token::OAuthFailure;

    fn indeterminate() -> RevokeOutcome {
        RevokeOutcome::Indeterminate(OAuthFailure::Server {
            status: StatusCode::INTERNAL_SERVER_ERROR,
        })
    }

    #[test]
    fn the_logout_table() {
        let until = Utc.with_ymd_and_hms(2030, 1, 2, 3, 4, 5).unwrap();
        let before = until - chrono::Duration::minutes(1);
        let after = until + chrono::Duration::minutes(1);
        let ended = |access, refresh, now| {
            matches!(classify(access, refresh, until, now), Revocation::Ended)
        };
        let lingers = |access, refresh| {
            matches!(
                classify(access, refresh, until, before),
                Revocation::AccessMayLinger { until: at } if at == until
            )
        };
        let failed = |access, refresh| {
            matches!(
                classify(access, refresh, until, before),
                Revocation::Failed(_)
            )
        };
        // A revoked access token ends the grant, whatever happens next.
        for now in [before, after] {
            assert!(ended(RevokeOutcome::Revoked, RevokeOutcome::Revoked, now));
            assert!(ended(
                RevokeOutcome::Revoked,
                RevokeOutcome::AlreadyInvalid,
                now
            ));
            assert!(ended(RevokeOutcome::Revoked, indeterminate(), now));
        }
        // Without that, an unexpired access token may still work, even when
        // its revocation answered 401.
        assert!(lingers(
            RevokeOutcome::AlreadyInvalid,
            RevokeOutcome::Revoked
        ));
        assert!(lingers(
            RevokeOutcome::AlreadyInvalid,
            RevokeOutcome::AlreadyInvalid
        ));
        assert!(lingers(indeterminate(), RevokeOutcome::Revoked));
        assert!(lingers(indeterminate(), RevokeOutcome::AlreadyInvalid));
        // An expired one cannot, and the refresh token is gone.
        assert!(ended(
            RevokeOutcome::AlreadyInvalid,
            RevokeOutcome::Revoked,
            after
        ));
        assert!(ended(
            RevokeOutcome::AlreadyInvalid,
            RevokeOutcome::AlreadyInvalid,
            after
        ));
        assert!(ended(indeterminate(), RevokeOutcome::Revoked, after));
        assert!(ended(indeterminate(), RevokeOutcome::AlreadyInvalid, after));
        // A refresh token whose revocation is indeterminate may still renew.
        assert!(failed(RevokeOutcome::AlreadyInvalid, indeterminate()));
        assert!(failed(indeterminate(), indeterminate()));
    }

    #[test]
    fn the_lingering_access_warning_names_the_expiry() {
        let until = Utc.with_ymd_and_hms(2030, 1, 2, 3, 4, 5).unwrap();
        assert_eq!(
            super::lingering_access(until),
            "Warning: Linear did not confirm revoking the current access token; it may keep \
             working until 2030-01-02 03:04 UTC."
        );
    }
}
