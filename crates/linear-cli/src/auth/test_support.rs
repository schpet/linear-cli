//! Credential stores built from TOML text with a canned, read-only keyring.
use std::path::PathBuf;

use chrono::{DateTime, Utc};

use super::format::CredentialFormatError;
use crate::auth::credential::{ClientId, LoginId, OAuthGrant};
use crate::auth::keyring::{Keyring, LookupResult, Slot};
use crate::auth::{CredentialManifest, CredentialStore, parse_credentials};
use crate::config::{ConfigSecret, RawConfigFile, parse_config_tier};
use crate::error::Result;

/// A credentials file parsed from `text`.
pub(crate) fn manifest(text: &str) -> Result<CredentialManifest, CredentialFormatError> {
    let tier = parse_config_tier(RawConfigFile {
        path: PathBuf::from("/fake/credentials.toml"),
        bytes: text.as_bytes().to_vec(),
    })
    .expect("valid TOML fixture");
    parse_credentials(tier)
}

/// A store whose keyring answers each listed workspace's API key slot and
/// misses the rest.
pub(crate) fn store(
    manifest: CredentialManifest,
    replies: &[(&str, LookupResult)],
) -> CredentialStore {
    CredentialStore::new(manifest, keyring(replies))
}

/// A keyring that answers each listed workspace's API key slot and misses
/// the rest.
pub(crate) fn keyring(replies: &[(&str, LookupResult)]) -> Box<dyn Keyring> {
    let replies: Vec<(Slot, &str, LookupResult)> = replies
        .iter()
        .map(|(workspace, result)| (Slot::ApiKey, *workspace, result.clone()))
        .collect();
    keyring_with(&replies)
}

/// A keyring that answers each listed slot and workspace and misses the
/// rest.
pub(crate) fn keyring_with(replies: &[(Slot, &str, LookupResult)]) -> Box<dyn Keyring> {
    let replies = replies
        .iter()
        .map(|(slot, workspace, result)| (*slot, (*workspace).to_owned(), result.clone()))
        .collect();
    Box::new(CannedKeyring(replies))
}

pub(crate) fn hit(key: &str) -> LookupResult {
    LookupResult::Hit(ConfigSecret::new(key.to_owned()))
}

/// The login id of the grants built here.
pub(crate) const LOGIN_ID: &str = "0123456789abcdef0123456789abcdef";

pub(crate) fn login_id() -> LoginId {
    LoginId::parse(LOGIN_ID.to_owned()).expect("valid login id")
}

/// A grant for client `client-1` and login [`LOGIN_ID`] whose access token
/// is `access`, expiring at the start of 2030.
pub(crate) fn grant(access: &str) -> OAuthGrant {
    OAuthGrant::new(
        ClientId::new("client-1").expect("client id"),
        login_id(),
        ConfigSecret::new(access.to_owned()),
        ConfigSecret::new(format!("{access}-refresh")),
        DateTime::parse_from_rfc3339("2030-01-01T00:00:00Z")
            .expect("valid time")
            .with_timezone(&Utc),
        vec!["read".to_owned(), "write".to_owned()],
    )
    .expect("valid grant")
}

/// A keyring lookup that finds `grant`.
pub(crate) fn grant_hit(grant: &OAuthGrant) -> LookupResult {
    LookupResult::Hit(grant.to_keyring_value().expect("grant encodes"))
}

struct CannedKeyring(Vec<(Slot, String, LookupResult)>);

impl Keyring for CannedKeyring {
    fn get(&self, slot: Slot, workspace: &str) -> LookupResult {
        self.0
            .iter()
            .find(|(entry_slot, name, _)| *entry_slot == slot && name == workspace)
            .map_or(LookupResult::Miss, |(_, _, result)| result.clone())
    }
    fn set(&self, _: Slot, _: &str, _: &ConfigSecret) -> Result<()> {
        unreachable!("a canned keyring is only read")
    }
    fn delete(&self, _: Slot, _: &str) -> Result<()> {
        unreachable!("a canned keyring is only read")
    }
}
