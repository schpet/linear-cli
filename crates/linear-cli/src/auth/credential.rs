//! What is stored for a workspace: an API key or an OAuth grant, and the two
//! ways an OAuth grant is written down (a keyring value and a table in a
//! plaintext credentials file).
use std::fmt;
use std::str::FromStr;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Datelike, SecondsFormat, SubsecRound, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::config::ConfigSecret;

/// The longest client id accepted, in bytes.
pub const MAX_CLIENT_ID_LEN: usize = 128;
/// The longest access or refresh token accepted, in characters.
pub const MAX_TOKEN_LEN: usize = 256;
/// The longest scope name accepted, in characters.
pub const MAX_SCOPE_LEN: usize = 64;
/// The most scopes a grant may carry.
pub const MAX_SCOPES: usize = 32;
/// The longest keyring value written. Windows stores a credential's secret
/// as UTF-16 in at most 2,560 bytes.
pub const MAX_KEYRING_VALUE_LEN: usize = 1280;
/// The version of the keyring value's JSON.
const KEYRING_VERSION: u64 = 1;

/// Which kind of credential a workspace has.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CredentialKind {
    ApiKey,
    OAuth,
}

impl CredentialKind {
    /// The credential's name in messages: "API key" or "OAuth login".
    pub fn label(self) -> &'static str {
        match self {
            Self::ApiKey => "API key",
            Self::OAuth => "OAuth login",
        }
    }
}

/// A workspace's stored credential.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StoredCredential {
    ApiKey(ConfigSecret),
    OAuth(OAuthGrant),
}

impl StoredCredential {
    pub fn kind(&self) -> CredentialKind {
        match self {
            Self::ApiKey(_) => CredentialKind::ApiKey,
            Self::OAuth(_) => CredentialKind::OAuth,
        }
    }

    /// The value kept in this credential's keyring slot: an API key as is,
    /// an OAuth grant encoded (see [`OAuthGrant::to_keyring_value`]).
    pub fn to_keyring_value(&self) -> Result<ConfigSecret, InvalidGrant> {
        match self {
            Self::ApiKey(secret) => Ok(secret.clone()),
            Self::OAuth(grant) => grant.to_keyring_value(),
        }
    }
}

/// A credential field that failed validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Field {
    ClientId,
    AccessToken,
    RefreshToken,
    Scope,
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Self::ClientId => "client id",
            Self::AccessToken => "access token",
            Self::RefreshToken => "refresh token",
            Self::Scope => "scope",
        }
    }
}

/// What is wrong with a field's value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Problem {
    Empty,
    TooLong,
    /// A character outside visible ASCII, such as whitespace.
    Character,
}

/// A field value that was refused. Never carries the value, which may be a
/// secret.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidValue {
    pub field: Field,
    pub problem: Problem,
}

impl fmt::Display for InvalidValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let field = self.field.label();
        match self.problem {
            Problem::Empty => write!(f, "the {field} is empty"),
            Problem::TooLong => write!(f, "the {field} is too long"),
            Problem::Character => write!(f, "the {field} has a character other than visible ASCII"),
        }
    }
}

impl std::error::Error for InvalidValue {}

/// Why an OAuth grant was refused or could not be read back. Never carries
/// token text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidGrant {
    Value(InvalidValue),
    TooManyScopes,
    /// The expiry is not an RFC 3339 time, or is outside the years 1 to
    /// 9999.
    ExpiresAt,
    /// The stored form has the wrong shape: not base64url JSON, a missing,
    /// unknown or mistyped field.
    Shape,
    /// The keyring value has a version this release does not read.
    Version,
    /// The keyring value would be longer than [`MAX_KEYRING_VALUE_LEN`].
    TooLarge,
    /// The login id is not [`LOGIN_ID_LEN`] lowercase hex digits.
    LoginId,
}

impl From<InvalidValue> for InvalidGrant {
    fn from(value: InvalidValue) -> Self {
        Self::Value(value)
    }
}

impl fmt::Display for InvalidGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(value) => value.fmt(f),
            Self::TooManyScopes => write!(f, "it has more than {MAX_SCOPES} scopes"),
            Self::ExpiresAt => f.write_str("its expiry is not a valid RFC 3339 time"),
            Self::Shape => f.write_str("it is not in the expected format"),
            Self::Version => f.write_str("it was written by a newer release"),
            Self::TooLarge => f.write_str("it is too large for the system keyring"),
            Self::LoginId => f.write_str("its login id is not valid"),
        }
    }
}

impl std::error::Error for InvalidGrant {}

/// Checks a client id, token or scope: non-empty, at most `max` bytes, and
/// only visible ASCII (so no whitespace, and bytes are characters).
fn check(field: Field, value: &str, max: usize) -> Result<(), InvalidValue> {
    let problem = if value.is_empty() {
        Some(Problem::Empty)
    } else if !value.bytes().all(|byte| byte.is_ascii_graphic()) {
        Some(Problem::Character)
    } else if value.len() > max {
        Some(Problem::TooLong)
    } else {
        None
    };
    match problem {
        Some(problem) => Err(InvalidValue { field, problem }),
        None => Ok(()),
    }
}

/// An OAuth application's public client id.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClientId(String);

impl ClientId {
    /// Non-empty, at most [`MAX_CLIENT_ID_LEN`] bytes, visible ASCII only.
    pub fn new(value: impl Into<String>) -> Result<Self, InvalidValue> {
        let value = value.into();
        check(Field::ClientId, &value, MAX_CLIENT_ID_LEN)?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for ClientId {
    type Err = InvalidValue;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(value)
    }
}

impl fmt::Display for ClientId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The length of a [`LoginId`]: 16 random bytes as lowercase hex.
pub const LOGIN_ID_LEN: usize = 32;

/// Names one login: made when the login exchanges its authorization code
/// and kept through every renewal, so a grant renewed from it is told
/// apart from a new login, through the same app perhaps by someone else.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoginId(String);

impl LoginId {
    /// A new id from the OS CSPRNG.
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = [0_u8; LOGIN_ID_LEN / 2];
        getrandom::fill(&mut bytes)?;
        Ok(Self(
            bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
        ))
    }

    /// An id as stored: exactly [`LOGIN_ID_LEN`] lowercase hex digits.
    pub fn parse(value: String) -> Result<Self, InvalidGrant> {
        let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        if value.len() == LOGIN_ID_LEN && value.bytes().all(hex) {
            Ok(Self(value))
        } else {
            Err(InvalidGrant::LoginId)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An OAuth grant: the token pair, when the access token expires, and the
/// client, login and scopes it was issued for. Every value is checked when the
/// grant is built, so a grant always encodes. `Debug` never shows a token.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OAuthGrant {
    client_id: ClientId,
    login_id: LoginId,
    access_token: ConfigSecret,
    refresh_token: ConfigSecret,
    expires_at: DateTime<Utc>,
    scope: Vec<String>,
}

impl OAuthGrant {
    /// A grant from its parts. Tokens must be non-empty visible ASCII of at
    /// most [`MAX_TOKEN_LEN`] characters; scopes likewise, at most
    /// [`MAX_SCOPES`] of them of [`MAX_SCOPE_LEN`]. The expiry is kept to
    /// the second and must fall in the years 1 to 9999.
    pub fn new(
        client_id: ClientId,
        login_id: LoginId,
        access_token: ConfigSecret,
        refresh_token: ConfigSecret,
        expires_at: DateTime<Utc>,
        scope: Vec<String>,
    ) -> Result<Self, InvalidGrant> {
        check(Field::AccessToken, access_token.expose(), MAX_TOKEN_LEN)?;
        check(Field::RefreshToken, refresh_token.expose(), MAX_TOKEN_LEN)?;
        if scope.len() > MAX_SCOPES {
            return Err(InvalidGrant::TooManyScopes);
        }
        for name in &scope {
            check(Field::Scope, name, MAX_SCOPE_LEN)?;
        }
        if !(1..=9999).contains(&expires_at.year()) {
            return Err(InvalidGrant::ExpiresAt);
        }
        Ok(Self {
            client_id,
            login_id,
            access_token,
            refresh_token,
            expires_at: expires_at.trunc_subsecs(0),
            scope,
        })
    }

    pub fn client_id(&self) -> &ClientId {
        &self.client_id
    }

    pub fn login_id(&self) -> &LoginId {
        &self.login_id
    }

    pub fn access_token(&self) -> &ConfigSecret {
        &self.access_token
    }

    pub fn refresh_token(&self) -> &ConfigSecret {
        &self.refresh_token
    }

    pub fn expires_at(&self) -> DateTime<Utc> {
        self.expires_at
    }

    pub fn scope(&self) -> &[String] {
        &self.scope
    }

    /// Whether the access token is still good `margin` after `now`. A time
    /// too far out to compute counts as not fresh.
    pub fn is_fresh(&self, now: DateTime<Utc>, margin: TimeDelta) -> bool {
        now.checked_add_signed(margin)
            .is_some_and(|limit| self.expires_at > limit)
    }

    fn expires_at_text(&self) -> String {
        self.expires_at.to_rfc3339_opts(SecondsFormat::Secs, true)
    }

    /// The grant's keyring value: unpadded base64url of compact JSON
    /// `{"v":1,"client_id":…,"login_id":…,"access_token":…,"refresh_token":…,
    /// "expires_at":"<RFC 3339>","scope":[…]}`. Its characters are all in
    /// `[A-Za-z0-9_-]`, which the macOS `security -i` command line takes
    /// unquoted. Fails when the value would exceed
    /// [`MAX_KEYRING_VALUE_LEN`].
    pub fn to_keyring_value(&self) -> Result<ConfigSecret, InvalidGrant> {
        let json = serde_json::to_vec(&KeyringValueOut {
            v: KEYRING_VERSION,
            client_id: self.client_id.as_str(),
            login_id: self.login_id.as_str(),
            access_token: self.access_token.expose(),
            refresh_token: self.refresh_token.expose(),
            expires_at: self.expires_at_text(),
            scope: &self.scope,
        })
        .expect("a grant always serializes as JSON");
        let encoded = URL_SAFE_NO_PAD.encode(json);
        if encoded.len() > MAX_KEYRING_VALUE_LEN {
            return Err(InvalidGrant::TooLarge);
        }
        Ok(ConfigSecret::new(encoded))
    }

    /// Reads a value written by [`OAuthGrant::to_keyring_value`]. Unknown
    /// fields, another version and any value [`OAuthGrant::new`] refuses
    /// are errors.
    pub fn from_keyring_value(value: &str) -> Result<Self, InvalidGrant> {
        let json = URL_SAFE_NO_PAD
            .decode(value)
            .map_err(|_| InvalidGrant::Shape)?;
        let parsed: KeyringValueIn =
            serde_json::from_slice(&json).map_err(|_| InvalidGrant::Shape)?;
        if parsed.v != KEYRING_VERSION {
            return Err(InvalidGrant::Version);
        }
        Self::from_fields(
            parsed.client_id,
            parsed.login_id,
            parsed.access_token,
            parsed.refresh_token,
            &parsed.expires_at,
            parsed.scope,
        )
    }

    /// The grant as a table in a plaintext credentials file: `client_id`,
    /// `login_id`, `access_token`, `refresh_token`, `expires_at` (an RFC 3339 string)
    /// and `scope` (an array of strings).
    pub fn to_table(&self) -> toml::Table {
        let mut table = toml::Table::new();
        table.insert(
            "client_id".to_owned(),
            toml::Value::String(self.client_id.as_str().to_owned()),
        );
        table.insert(
            "login_id".to_owned(),
            toml::Value::String(self.login_id.as_str().to_owned()),
        );
        table.insert(
            "access_token".to_owned(),
            toml::Value::String(self.access_token.expose().to_owned()),
        );
        table.insert(
            "refresh_token".to_owned(),
            toml::Value::String(self.refresh_token.expose().to_owned()),
        );
        table.insert(
            "expires_at".to_owned(),
            toml::Value::String(self.expires_at_text()),
        );
        table.insert(
            "scope".to_owned(),
            toml::Value::Array(
                self.scope
                    .iter()
                    .map(|name| toml::Value::String(name.clone()))
                    .collect(),
            ),
        );
        table
    }

    /// Reads a table written by [`OAuthGrant::to_table`]. Unknown fields, an
    /// expiry that is not a string and any value [`OAuthGrant::new`] refuses
    /// are errors.
    pub fn from_table(table: toml::Table) -> Result<Self, InvalidGrant> {
        // A TOML datetime would deserialize as a string; only a string is
        // the stored form.
        if table.get("expires_at").is_some_and(|value| !value.is_str()) {
            return Err(InvalidGrant::Shape);
        }
        let parsed =
            TableIn::deserialize(toml::Value::Table(table)).map_err(|_| InvalidGrant::Shape)?;
        Self::from_fields(
            parsed.client_id,
            parsed.login_id,
            parsed.access_token,
            parsed.refresh_token,
            &parsed.expires_at,
            parsed.scope,
        )
    }

    fn from_fields(
        client_id: String,
        login_id: String,
        access_token: String,
        refresh_token: String,
        expires_at: &str,
        scope: Vec<String>,
    ) -> Result<Self, InvalidGrant> {
        let expires_at = DateTime::parse_from_rfc3339(expires_at)
            .map_err(|_| InvalidGrant::ExpiresAt)?
            .with_timezone(&Utc);
        Self::new(
            ClientId::new(client_id)?,
            LoginId::parse(login_id)?,
            ConfigSecret::new(access_token),
            ConfigSecret::new(refresh_token),
            expires_at,
            scope,
        )
    }
}

/// The keyring value's JSON, written in this field order.
#[derive(Serialize)]
struct KeyringValueOut<'a> {
    v: u64,
    client_id: &'a str,
    login_id: &'a str,
    access_token: &'a str,
    refresh_token: &'a str,
    expires_at: String,
    scope: &'a [String],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyringValueIn {
    v: u64,
    client_id: String,
    login_id: String,
    access_token: String,
    refresh_token: String,
    expires_at: String,
    scope: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TableIn {
    client_id: String,
    login_id: String,
    access_token: String,
    refresh_token: String,
    expires_at: String,
    scope: Vec<String>,
}

#[cfg(test)]
mod tests;
