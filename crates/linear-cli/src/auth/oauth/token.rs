//! Linear's OAuth token endpoint: exchanging an authorization code,
//! refreshing a grant, and revoking tokens.
//!
//! Requests are URL-encoded forms with no client secret and no Basic auth.
//! Redirects are never followed, responses are capped at 64 KiB, and nothing
//! from a response but its `error` code is ever shown: not the body, not
//! `error_description`, not the form, not a token.
use std::fmt;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue, RETRY_AFTER};
use reqwest::{StatusCode, Url};
use serde_json::Value;

use super::callback::AuthCode;
use super::pkce::Verifier;
use super::{OAuthEndpoints, REDIRECT_URI};
use crate::auth::credential::{
    ClientId, InvalidGrant, LoginId, MAX_SCOPE_LEN, MAX_SCOPES, MAX_TOKEN_LEN, OAuthGrant,
};
use crate::client::{
    ClientBuildError, ClientConfig, Deadline, ExchangeFailure, ResponseCap, SanitizedReqwestError,
    build_token_client, classify_network, collect,
};
use crate::config::ConfigSecret;
use crate::error::{Error, Failure};

/// The longest `expires_in` accepted: 20 years, past any token Linear
/// issues (older apps' tokens last 10 years, current ones a day).
const MAX_EXPIRES_IN_SECS: u64 = 20 * 366 * 24 * 60 * 60;
/// The longest unrecognized `error` code that is shown.
const MAX_SHOWN_ERROR_LEN: usize = 64;

/// The tokens from a successful exchange or refresh.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenSet {
    pub access_token: ConfigSecret,
    pub refresh_token: ConfigSecret,
    /// How long the access token lasts from when the request was made.
    pub expires_in: Duration,
    /// The scopes granted. Empty if the response named none.
    pub scope: Vec<String>,
}

impl TokenSet {
    /// The grant to store: issued to `client_id` for the login `login_id`
    /// (new at login, the renewed grant's on renewal), expiring
    /// `expires_in` after `requested_at`, the moment the request was
    /// started.
    pub fn into_grant(
        self,
        client_id: ClientId,
        login_id: LoginId,
        requested_at: DateTime<Utc>,
    ) -> Result<OAuthGrant, OAuthFailure> {
        let protocol = |category| OAuthFailure::Protocol { category };
        let expires_at = TimeDelta::from_std(self.expires_in)
            .ok()
            .and_then(|lifetime| requested_at.checked_add_signed(lifetime))
            .ok_or(protocol(ProtocolCategory::ExpiresIn))?;
        OAuthGrant::new(
            client_id,
            login_id,
            self.access_token,
            self.refresh_token,
            expires_at,
            self.scope,
        )
        .map_err(|error| protocol(ProtocolCategory::Grant(error)))
    }
}

/// Which token a revocation names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TokenHint {
    AccessToken,
    RefreshToken,
}

impl TokenHint {
    fn as_str(self) -> &'static str {
        match self {
            Self::AccessToken => "access_token",
            Self::RefreshToken => "refresh_token",
        }
    }
}

/// What a revocation request established.
#[derive(Debug)]
pub enum RevokeOutcome {
    /// 200: the token no longer works.
    Revoked,
    /// 401: the token was already expired, revoked or unknown.
    AlreadyInvalid,
    /// Anything else: the token may still work.
    Indeterminate(OAuthFailure),
}

/// What is wrong with a response that was not a failure Linear named.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProtocolCategory {
    /// Not a JSON object.
    Body,
    /// `access_token` is missing, not a string, empty, too long or not
    /// visible ASCII.
    AccessToken,
    RefreshToken,
    /// `token_type` is missing or not Bearer.
    TokenType,
    /// `expires_in` is missing, not a positive integer, or too large.
    ExpiresIn,
    /// `scope` is not a string or an array of strings, or a scope is not
    /// acceptable.
    Scope,
    /// The tokens do not make a grant that can be stored.
    Grant(InvalidGrant),
    /// The body is larger than 64 KiB.
    TooLarge,
    /// A status this protocol does not use, without an OAuth `error`.
    Status(StatusCode),
    /// An OAuth `error` code this CLI has no handling for, such as
    /// `unsupported_grant_type`. Only short `[a-z0-9_]` codes are kept.
    Error(String),
}

impl fmt::Display for ProtocolCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Body => f.write_str("the body is not a JSON object"),
            Self::AccessToken => f.write_str("the access token is missing or invalid"),
            Self::RefreshToken => f.write_str("the refresh token is missing or invalid"),
            Self::TokenType => f.write_str("the token type is not Bearer"),
            Self::ExpiresIn => f.write_str("the expiry is missing or invalid"),
            Self::Scope => f.write_str("the scope is invalid"),
            Self::Grant(error) => write!(f, "the login cannot be stored: {error}"),
            Self::TooLarge => write!(
                f,
                "the response is larger than {} bytes",
                ResponseCap::TOKEN.bytes()
            ),
            Self::Status(status) => write!(f, "unexpected HTTP status {}", status.as_u16()),
            Self::Error(code) => write!(f, "the error {code}"),
        }
    }
}

/// Why a token request failed.
#[derive(Debug)]
pub enum OAuthFailure {
    /// The code, verifier or refresh token was refused: expired, revoked,
    /// already used, or issued to another client.
    InvalidGrant,
    /// The client id is unknown or not allowed.
    InvalidClient,
    RateLimited {
        retry_after: Option<Duration>,
    },
    Server {
        status: StatusCode,
    },
    Network {
        source: SanitizedReqwestError,
    },
    /// No answer within [`Deadline::TOKEN`], or HTTP 408: the server gave
    /// up waiting for the request.
    Timeout,
    /// A 3xx answer, which is never followed.
    Redirected,
    Protocol {
        category: ProtocolCategory,
    },
}

const ENDPOINT: &str = "Linear's OAuth endpoint";

/// The exit statuses: an invalid grant or client is an authentication
/// failure (4); rate limits, server errors, network failures, timeouts and
/// redirects are unavailability (5); anything else is general (1). Callers
/// that know what should happen next (log in again, say) add their own
/// wording.
impl From<OAuthFailure> for Error {
    fn from(failure: OAuthFailure) -> Self {
        let unavailable = |message: String| Error::failed(Failure::Unavailable, message);
        match failure {
            OAuthFailure::InvalidGrant => {
                Error::auth("Linear refused the OAuth login: it has expired or was revoked")
            }
            OAuthFailure::InvalidClient => Error::failed(
                Failure::Auth,
                "Linear refused the OAuth client id this login uses",
            )
            .with_hint(format!(
                "If LINEAR_OAUTH_CLIENT_ID is set, check that it is the client id of an OAuth app \
                 registered with the redirect URI {REDIRECT_URI}, or unset it."
            )),
            OAuthFailure::RateLimited { retry_after } => unavailable(match retry_after {
                Some(wait) => format!(
                    "{ENDPOINT} rate limited the request; retry after {} seconds",
                    wait.as_secs()
                ),
                None => format!("{ENDPOINT} rate limited the request; try again later"),
            }),
            OAuthFailure::Server { status } => {
                unavailable(format!("{ENDPOINT} failed with HTTP {}", status.as_u16()))
            }
            OAuthFailure::Network { source } => unavailable(format!(
                "Could not reach {ENDPOINT}: {}",
                source.root_message()
            ))
            .with_source(source),
            OAuthFailure::Timeout => unavailable(format!(
                "{ENDPOINT} timed out (requests are given {} seconds)",
                Deadline::TOKEN.duration().as_secs()
            )),
            OAuthFailure::Redirected => unavailable(format!(
                "{ENDPOINT} answered with a redirect, which is not followed"
            )),
            OAuthFailure::Protocol { category } => {
                Error::new(format!("{ENDPOINT} sent an unusable response: {category}"))
            }
        }
    }
}

/// The HTTP client for the token and revocation endpoints.
#[derive(Clone, Debug)]
pub struct TokenClient {
    http: reqwest::Client,
}

impl TokenClient {
    /// A client with `config`'s CA bundle and the system proxies, no
    /// redirects, and a 30-second deadline per request.
    pub fn new(config: &ClientConfig) -> Result<Self, ClientBuildError> {
        Ok(Self {
            http: build_token_client(config, Deadline::TOKEN)?,
        })
    }

    /// Exchanges an authorization code for tokens.
    pub async fn exchange(
        &self,
        endpoints: &OAuthEndpoints,
        client_id: &ClientId,
        code: &AuthCode,
        verifier: &Verifier,
    ) -> Result<TokenSet, OAuthFailure> {
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", REDIRECT_URI),
            ("client_id", client_id.as_str()),
            ("code_verifier", verifier.as_str()),
        ];
        self.request_tokens(endpoints.token(), &form).await
    }

    /// Renews a grant. The response's refresh token replaces this one.
    pub async fn refresh(
        &self,
        endpoints: &OAuthEndpoints,
        client_id: &ClientId,
        refresh_token: &ConfigSecret,
    ) -> Result<TokenSet, OAuthFailure> {
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.expose()),
            ("client_id", client_id.as_str()),
        ];
        self.request_tokens(endpoints.token(), &form).await
    }

    /// Revokes `token`. Revoking either token of a grant ends the grant.
    pub async fn revoke(
        &self,
        endpoints: &OAuthEndpoints,
        token: &ConfigSecret,
        hint: TokenHint,
    ) -> RevokeOutcome {
        let form = [
            ("token", token.expose()),
            ("token_type_hint", hint.as_str()),
        ];
        let response = match self.post(endpoints.revoke(), &form).await {
            Ok(response) => response,
            Err(failure) => return RevokeOutcome::Indeterminate(failure),
        };
        let status = response.status();
        match status {
            StatusCode::OK => RevokeOutcome::Revoked,
            // Revoking a token Linear already revoked answers 401. A 400 only
            // says the request failed, so the token may still work.
            StatusCode::UNAUTHORIZED => RevokeOutcome::AlreadyInvalid,
            _ => RevokeOutcome::Indeterminate(
                status_failure(status, response.headers()).unwrap_or(OAuthFailure::Protocol {
                    category: ProtocolCategory::Status(status),
                }),
            ),
        }
    }

    async fn post(
        &self,
        url: &Url,
        form: &[(&str, &str)],
    ) -> Result<reqwest::Response, OAuthFailure> {
        self.http
            .post(url.clone())
            .header(ACCEPT, HeaderValue::from_static("application/json"))
            .form(form)
            .send()
            .await
            .map_err(|error| exchange_failure(classify_network(error)))
    }

    async fn request_tokens(
        &self,
        url: &Url,
        form: &[(&str, &str)],
    ) -> Result<TokenSet, OAuthFailure> {
        let response = self.post(url, form).await?;
        if let Some(failure) = status_failure(response.status(), response.headers()) {
            return Err(failure);
        }
        let response = collect(response, ResponseCap::TOKEN)
            .await
            .map_err(exchange_failure)?;
        match response.status {
            StatusCode::OK => {
                parse_tokens(&response.body).map_err(|category| OAuthFailure::Protocol { category })
            }
            status => Err(error_failure(status, &response.body)),
        }
    }
}

fn exchange_failure(failure: ExchangeFailure) -> OAuthFailure {
    match failure {
        ExchangeFailure::ResponseTooLarge { .. } => OAuthFailure::Protocol {
            category: ProtocolCategory::TooLarge,
        },
        ExchangeFailure::Timeout => OAuthFailure::Timeout,
        ExchangeFailure::Network { source, .. } => OAuthFailure::Network { source },
    }
}

/// The failure a status means without looking at the body: a redirect, a
/// timeout, a rate limit or a server error.
fn status_failure(status: StatusCode, headers: &HeaderMap) -> Option<OAuthFailure> {
    if status.is_redirection() {
        Some(OAuthFailure::Redirected)
    } else if status == StatusCode::REQUEST_TIMEOUT {
        // The server gave up waiting: transient, like a client-side timeout.
        Some(OAuthFailure::Timeout)
    } else if status == StatusCode::TOO_MANY_REQUESTS {
        Some(OAuthFailure::RateLimited {
            retry_after: retry_after(headers),
        })
    } else if status.is_server_error() {
        Some(OAuthFailure::Server { status })
    } else {
        None
    }
}

/// `Retry-After` in seconds; an HTTP date is not used.
fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?;
    value.trim().parse::<u64>().ok().map(Duration::from_secs)
}

/// The failure an error response names in its `error` field.
fn error_failure(status: StatusCode, body: &[u8]) -> OAuthFailure {
    let fields = match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(fields)) => fields,
        _ => {
            return OAuthFailure::Protocol {
                category: ProtocolCategory::Status(status),
            };
        }
    };
    let text = |name: &str| fields.get(name).and_then(Value::as_str);
    match text("error") {
        Some("invalid_grant") => OAuthFailure::InvalidGrant,
        Some("invalid_client") => OAuthFailure::InvalidClient,
        // Before 2026-10-22 Linear answered an expired or revoked refresh
        // token this way. The description is matched, never shown.
        Some("invalid_request") if text("error_description").is_some_and(refresh_token_ended) => {
            OAuthFailure::InvalidGrant
        }
        Some(code) if shown_error(code) => OAuthFailure::Protocol {
            category: ProtocolCategory::Error(code.to_owned()),
        },
        _ => OAuthFailure::Protocol {
            category: ProtocolCategory::Status(status),
        },
    }
}

fn refresh_token_ended(description: &str) -> bool {
    let description = description.to_ascii_lowercase();
    description.contains("refresh token")
        && (description.contains("expired") || description.contains("revoked"))
}

/// Whether an unrecognized `error` code is safe to show: short, lowercase
/// letters, digits and underscores, as the OAuth codes are.
fn shown_error(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= MAX_SHOWN_ERROR_LEN
        && code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// Non-empty visible ASCII of at most `max` characters: the rule
/// [`OAuthGrant::new`] applies to tokens and scopes.
fn acceptable(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && value.bytes().all(|byte| byte.is_ascii_graphic())
}

/// Parses a token response strictly; extra fields are ignored.
fn parse_tokens(body: &[u8]) -> Result<TokenSet, ProtocolCategory> {
    let Ok(Value::Object(fields)) = serde_json::from_slice::<Value>(body) else {
        return Err(ProtocolCategory::Body);
    };
    let token = |name: &str, category: ProtocolCategory| match fields.get(name) {
        Some(Value::String(token)) if acceptable(token, MAX_TOKEN_LEN) => {
            Ok(ConfigSecret::new(token.clone()))
        }
        _ => Err(category),
    };
    let access_token = token("access_token", ProtocolCategory::AccessToken)?;
    let refresh_token = token("refresh_token", ProtocolCategory::RefreshToken)?;
    match fields.get("token_type") {
        Some(Value::String(kind)) if kind.eq_ignore_ascii_case("bearer") => {}
        _ => return Err(ProtocolCategory::TokenType),
    }
    let expires_in = fields
        .get("expires_in")
        .and_then(Value::as_u64)
        .filter(|seconds| (1..=MAX_EXPIRES_IN_SECS).contains(seconds))
        .map(Duration::from_secs)
        .ok_or(ProtocolCategory::ExpiresIn)?;
    let scope: Vec<String> = match fields.get("scope") {
        None | Some(Value::Null) => Vec::new(),
        // Space-separated, as RFC 6749 has it. Never split on commas.
        Some(Value::String(text)) => text.split_ascii_whitespace().map(str::to_owned).collect(),
        // Apps from before 2023 get an array.
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(name) => Ok(name.clone()),
                _ => Err(ProtocolCategory::Scope),
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(ProtocolCategory::Scope),
    };
    if scope.len() > MAX_SCOPES || !scope.iter().all(|name| acceptable(name, MAX_SCOPE_LEN)) {
        return Err(ProtocolCategory::Scope);
    }
    Ok(TokenSet {
        access_token,
        refresh_token,
        expires_in,
        scope,
    })
}

#[cfg(test)]
mod tests;
