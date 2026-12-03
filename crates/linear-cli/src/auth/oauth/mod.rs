//! OAuth login with Linear: the public client id, the authorize URL, PKCE,
//! the loopback callback, the token endpoint, and which endpoints may ever
//! receive an OAuth token.
//!
//! The CLI is a public client: PKCE (S256) proves each login, and no client
//! secret exists anywhere.
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

use reqwest::Url;

use crate::auth::credential::ClientId;
use crate::client::ClientConfig;
use crate::config::{EndpointSource, ResolvedEndpoint};
use crate::error::{Error, Result};

pub mod callback;
pub mod pkce;
pub mod session;
pub mod token;

/// Where the browser asks the user to approve the CLI.
pub const AUTHORIZE_URL: &str = "https://linear.app/oauth/authorize";
/// The only address the callback listener binds.
pub const CALLBACK_ADDR: SocketAddr =
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, CALLBACK_PORT));
/// The callback listener's port, registered as part of [`REDIRECT_URI`].
pub const CALLBACK_PORT: u16 = 47653;
/// The callback's path on [`CALLBACK_ADDR`].
pub const CALLBACK_PATH: &str = "/oauth/callback";
/// The redirect URI registered with the OAuth app. Linear matches it
/// exactly, port included.
pub const REDIRECT_URI: &str = "http://127.0.0.1:47653/oauth/callback";
/// The scopes asked for, comma-separated as Linear documents.
pub const SCOPE: &str = "read,write";
/// Where a user revokes an OAuth login by hand.
pub const SECURITY_SETTINGS: &str = "https://linear.app/settings/account/security";

/// The client id of the upstream project's public OAuth app ("schpet cli").
///
/// It is a public identifier, not a secret: the app has no client secret in
/// use, and each login is proven with PKCE. Tokens only ever reach the
/// machine that logged in, so forks can keep using it. A fork that
/// distributes its own builds should register its own app (redirect URI
/// [`REDIRECT_URI`]) and change this constant, or set it to `None` so that
/// users must set `LINEAR_OAUTH_CLIENT_ID`, which overrides it either way.
pub const BUILTIN_CLIENT_ID: Option<&str> = Some("5d64302bcae7821bc4bd1e8f1b07e8ec");

/// The client id a new login uses: `LINEAR_OAUTH_CLIENT_ID` from the process
/// environment when set, else the built-in id, else none.
pub fn client_id(env_override: Option<&ClientId>) -> Option<ClientId> {
    match env_override {
        Some(client_id) => Some(client_id.clone()),
        None => BUILTIN_CLIENT_ID
            .map(|text| ClientId::new(text).expect("the built-in client id is a valid client id")),
    }
}

/// The URL that asks the user to approve the CLI. `prompt=consent` always
/// shows the workspace chooser, and `actor=user` makes actions the user's.
pub fn authorize_url(
    client_id: &ClientId,
    state: &pkce::State,
    challenge: &pkce::Challenge,
) -> Url {
    let mut url = Url::parse(AUTHORIZE_URL).expect("AUTHORIZE_URL is a valid URL");
    url.query_pairs_mut()
        .append_pair("client_id", client_id.as_str())
        .append_pair("redirect_uri", REDIRECT_URI)
        .append_pair("response_type", "code")
        .append_pair("scope", SCOPE)
        .append_pair("actor", "user")
        .append_pair("prompt", "consent")
        .append_pair("state", state.as_str())
        .append_pair("code_challenge", challenge.as_str())
        .append_pair("code_challenge_method", "S256");
    url
}

/// Linear's token and revocation URLs for an endpoint that passed the
/// endpoint policy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OAuthEndpoints {
    token: Url,
    revoke: Url,
}

impl OAuthEndpoints {
    pub fn token(&self) -> &Url {
        &self.token
    }

    pub fn revoke(&self) -> &Url {
        &self.revoke
    }

    /// `config` for a client that carries OAuth credentials to these
    /// endpoints or to the GraphQL endpoint of the same origin. A loopback
    /// origin (only ever the process environment's test endpoint) is
    /// reached directly: a proxy from the environment would otherwise see
    /// the tokens. Linear's own endpoints keep the configured proxies.
    pub fn client_config(&self, config: ClientConfig) -> ClientConfig {
        ClientConfig {
            direct: config.direct || is_loopback(&self.token),
            ..config
        }
    }
}

/// The origin that OAuth tokens go to when it is `https://api.linear.app`.
const LINEAR_API_ORIGIN: &str = "https://api.linear.app";

/// The token and revocation URLs to use with `endpoint`, the configured
/// GraphQL endpoint: Linear's own, or the same origin as a loopback
/// endpoint set in the process environment. Anything else is refused (exit
/// 2), before anything is sent.
pub fn endpoints(endpoint: &ResolvedEndpoint) -> Result<OAuthEndpoints> {
    let origin = oauth_origin(endpoint)?;
    let join = |path: &str| {
        origin
            .join(path)
            .expect("an absolute path joins onto an http(s) origin")
    };
    Ok(OAuthEndpoints {
        token: join("/oauth/token"),
        revoke: join("/oauth/revoke"),
    })
}

/// The policy behind [`endpoints`].
fn oauth_origin(endpoint: &ResolvedEndpoint) -> Result<Url> {
    let linear = || Url::parse(LINEAR_API_ORIGIN).expect("LINEAR_API_ORIGIN is a valid URL");
    let url = endpoint.value().url();
    match endpoint.source() {
        EndpointSource::Default => Ok(linear()),
        EndpointSource::Env if is_linear_api(url) => Ok(linear()),
        EndpointSource::Env if is_loopback(url) => {
            let mut origin = url.clone();
            origin.set_query(None);
            origin.set_path("/");
            Ok(origin)
        }
        EndpointSource::Env => Err(refused(endpoint, "the process environment")),
        EndpointSource::ProjectEnv { path } => Err(refused(
            endpoint,
            &format!("the .env file {}", path.display()),
        )),
    }
}

fn refused(endpoint: &ResolvedEndpoint, source: &str) -> Error {
    Error::invalid(format!(
        "OAuth logins are not sent to {} (LINEAR_GRAPHQL_ENDPOINT from {source})",
        endpoint.value()
    ))
    .with_hint(
        "OAuth tokens only go to api.linear.app, or to a loopback address set in the process \
         environment. Unset LINEAR_GRAPHQL_ENDPOINT, or use an API key.",
    )
}

/// `https://api.linear.app` on its default port, any path.
fn is_linear_api(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("api.linear.app")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

/// `127.0.0.1`, `::1` or `localhost`, any port, http or https. The URL
/// parser has already normalized the host (`127.1` is `127.0.0.1`).
fn is_loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"))
        && url.username().is_empty()
        && url.password().is_none()
}

#[cfg(test)]
mod tests;
