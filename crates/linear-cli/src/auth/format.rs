use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error as StdError;
use std::fmt;
use std::path::PathBuf;

use serde::Deserialize;

use crate::auth::credential::{CredentialKind, OAuthGrant, StoredCredential};
use crate::auth::keyring::{Keyring, LookupFailureCategory, LookupResult, Slot};
use crate::config::{ConfigSecret, ConfigTier};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CredentialFormat {
    Inline,
    Metadata,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CredentialFormatErrorKind {
    MixedFormat,
    WrongType,
    EmptyWorkspace,
    TooManyWorkspaces,
    /// The keyring layout's `oauth` list names a workspace that `workspaces`
    /// does not.
    OAuthNotListed,
    /// A plaintext file's OAuth table is not a valid grant.
    InvalidOAuthGrant,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CredentialFormatError {
    pub path: PathBuf,
    pub kind: CredentialFormatErrorKind,
}
impl fmt::Display for CredentialFormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid credentials file at {}: {:?}",
            self.path.display(),
            self.kind
        )
    }
}
impl StdError for CredentialFormatError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CredentialWarning {
    InvalidDefault {
        workspace: String,
    },
    LookupMiss {
        workspace: String,
    },
    LookupFailed {
        workspace: String,
        category: LookupFailureCategory,
    },
    /// The workspace's OAuth keyring entry is not a grant this release can
    /// read.
    CorruptOAuth {
        workspace: String,
    },
}

/// What reading one workspace's keyring slot found.
#[derive(Clone, Debug)]
pub enum SlotRead {
    Hit(StoredCredential),
    Miss,
    Failed(LookupFailureCategory),
    /// An OAuth entry that does not decode as a grant.
    Corrupt,
}

impl SlotRead {
    /// Reads `workspace`'s entry in the slot for `kind`, decoding an OAuth
    /// grant.
    pub fn read(keyring: &dyn Keyring, kind: CredentialKind, workspace: &str) -> Self {
        match keyring.get(Slot::from(kind), workspace) {
            LookupResult::Hit(secret) => match kind {
                CredentialKind::ApiKey => Self::Hit(StoredCredential::ApiKey(secret)),
                CredentialKind::OAuth => match OAuthGrant::from_keyring_value(secret.expose()) {
                    Ok(grant) => Self::Hit(StoredCredential::OAuth(grant)),
                    Err(_) => Self::Corrupt,
                },
            },
            LookupResult::Miss => Self::Miss,
            LookupResult::Failed(category) => Self::Failed(category),
        }
    }

    /// The warning a failed read gives; `None` for a hit.
    pub fn warning(&self, workspace: &str) -> Option<CredentialWarning> {
        let workspace = workspace.to_owned();
        match self {
            Self::Hit(_) => None,
            Self::Miss => Some(CredentialWarning::LookupMiss { workspace }),
            Self::Failed(category) => Some(CredentialWarning::LookupFailed {
                workspace,
                category: *category,
            }),
            Self::Corrupt => Some(CredentialWarning::CorruptOAuth { workspace }),
        }
    }

    /// The credential read, if any.
    pub fn into_credential(self) -> Option<StoredCredential> {
        match self {
            Self::Hit(credential) => Some(credential),
            Self::Miss | Self::Failed(_) | Self::Corrupt => None,
        }
    }
}

/// A credentials file's contents, without anything from the keyring: its
/// layout, workspaces (in file order), the default it names, which
/// workspaces hold OAuth grants, and a plaintext file's credentials.
///
/// In the keyring layout `oauth` is a subset of `workspaces` and `inline` is
/// empty; in the plaintext layout `inline` has exactly the workspaces and
/// `oauth` is empty.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileParts {
    pub format: CredentialFormat,
    pub workspaces: Vec<String>,
    pub default: Option<String>,
    pub oauth: BTreeSet<String>,
    pub inline: BTreeMap<String, StoredCredential>,
}

impl FileParts {
    pub fn empty() -> Self {
        Self {
            format: CredentialFormat::Metadata,
            workspaces: Vec::new(),
            default: None,
            oauth: BTreeSet::new(),
            inline: BTreeMap::new(),
        }
    }

    pub fn has(&self, workspace: &str) -> bool {
        self.workspaces.iter().any(|name| name == workspace)
    }

    /// The kind of credential the file says `workspace` has; `None` when it
    /// is not stored.
    pub fn kind(&self, workspace: &str) -> Option<CredentialKind> {
        match self.format {
            CredentialFormat::Metadata => self.has(workspace).then(|| {
                if self.oauth.contains(workspace) {
                    CredentialKind::OAuth
                } else {
                    CredentialKind::ApiKey
                }
            }),
            CredentialFormat::Inline => self.inline.get(workspace).map(StoredCredential::kind),
        }
    }

    /// The default workspace; a file with a single workspace needs none set.
    pub fn effective_default(&self) -> Option<&str> {
        self.default
            .as_deref()
            .or(match self.workspaces.as_slice() {
                [only] => Some(only.as_str()),
                _ => None,
            })
    }
}

#[derive(Debug)]
pub struct CredentialManifest {
    parts: FileParts,
    warnings: Vec<CredentialWarning>,
}
impl CredentialManifest {
    pub fn empty() -> Self {
        Self {
            parts: FileParts::empty(),
            warnings: Vec::new(),
        }
    }

    /// The file's contents, dropping the warnings reading it gave.
    pub fn into_parts(self) -> FileParts {
        self.parts
    }
}

#[cfg(test)]
impl CredentialManifest {
    pub fn format(&self) -> CredentialFormat {
        self.parts.format
    }
    pub fn workspaces(&self) -> &[String] {
        &self.parts.workspaces
    }
    pub fn default(&self) -> Option<&str> {
        self.parts.default.as_deref()
    }
    pub fn warnings(&self) -> &[CredentialWarning] {
        &self.warnings
    }
    pub fn parts(&self) -> &FileParts {
        &self.parts
    }
}

/// The most workspaces a metadata credentials file may list.
const MAX_WORKSPACES: usize = 256;

/// A plaintext file's entry before its OAuth table is checked.
enum Entry {
    Key(ConfigSecret),
    Grant(toml::Table),
}

/// Reads a parsed credentials file. Two layouts exist:
///
/// - inline: `<workspace> = "<api key>"` entries and `[<workspace>]` OAuth
///   grant tables, plus an optional `default = "<workspace>"`;
/// - metadata: `default = "<workspace>"`, `workspaces = [...]` and an
///   optional `oauth = [...]` naming the listed workspaces whose keyring
///   entry is an OAuth grant, with the credentials stored in the system
///   keyring.
///
/// `default` and `workspaces` are never workspace names in the inline
/// layout. `oauth` is the OAuth list when it is an array or the file has
/// `workspaces`; otherwise it is a workspace named `oauth` in an inline file,
/// as older releases could write it. No keyring lookup happens here.
pub fn parse_credentials(tier: ConfigTier) -> Result<CredentialManifest, CredentialFormatError> {
    let ConfigTier { path, mut table } = tier;
    let fail = |kind| CredentialFormatError {
        path: path.clone(),
        kind,
    };
    let mut default = match table.remove("default") {
        None => None,
        Some(toml::Value::String(workspace)) => Some(workspace),
        Some(_) => return Err(fail(CredentialFormatErrorKind::WrongType)),
    };
    let names = |value: toml::Value| {
        Vec::<String>::deserialize(value).map_err(|_| fail(CredentialFormatErrorKind::WrongType))
    };
    let listed = table.remove("workspaces").map(&names).transpose()?;
    // `oauth` is the OAuth list in a file with `workspaces` (the metadata
    // layout), or when it is an array, which no inline entry is. Otherwise it
    // stays in `table` as the entry of an inline workspace named `oauth`, as
    // releases before OAuth could write it.
    let oauth_list = listed.is_some() || matches!(table.get("oauth"), Some(toml::Value::Array(_)));
    let oauth_listed = if oauth_list {
        table.remove("oauth").map(&names).transpose()?
    } else {
        None
    };
    let metadata = listed.is_some() || oauth_listed.is_some();
    let entries = table
        .into_iter()
        .map(|(workspace, value)| match value {
            toml::Value::String(key) => Ok((workspace, Entry::Key(ConfigSecret::new(key)))),
            // Tables are OAuth grants, which only a plaintext file holds.
            toml::Value::Table(grant) if !metadata => Ok((workspace, Entry::Grant(grant))),
            _ => Err(fail(CredentialFormatErrorKind::WrongType)),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if metadata && !entries.is_empty() {
        return Err(fail(CredentialFormatErrorKind::MixedFormat));
    }
    let mut parts = FileParts::empty();
    if entries.is_empty() {
        let listed = listed.unwrap_or_default();
        if listed.iter().any(String::is_empty) {
            return Err(fail(CredentialFormatErrorKind::EmptyWorkspace));
        }
        if listed.len() > MAX_WORKSPACES {
            return Err(fail(CredentialFormatErrorKind::TooManyWorkspaces));
        }
        for workspace in listed {
            if !parts.has(&workspace) {
                parts.workspaces.push(workspace);
            }
        }
        for workspace in oauth_listed.unwrap_or_default() {
            if !parts.has(&workspace) {
                return Err(fail(CredentialFormatErrorKind::OAuthNotListed));
            }
            parts.oauth.insert(workspace);
        }
    } else {
        if entries.iter().any(|(workspace, _)| workspace.is_empty()) {
            return Err(fail(CredentialFormatErrorKind::EmptyWorkspace));
        }
        parts.format = CredentialFormat::Inline;
        for (workspace, entry) in entries {
            let credential = match entry {
                Entry::Key(secret) => StoredCredential::ApiKey(secret),
                Entry::Grant(table) => StoredCredential::OAuth(
                    OAuthGrant::from_table(table)
                        .map_err(|_| fail(CredentialFormatErrorKind::InvalidOAuthGrant))?,
                ),
            };
            parts.workspaces.push(workspace.clone());
            parts.inline.insert(workspace, credential);
        }
    }
    let mut warnings = Vec::new();
    if parts.format == CredentialFormat::Metadata
        && let Some(workspace) = &default
        && !parts.has(workspace)
    {
        warnings.push(CredentialWarning::InvalidDefault {
            workspace: workspace.clone(),
        });
        default = None;
    }
    parts.default = default;
    Ok(CredentialManifest { parts, warnings })
}

/// Stored credentials. Keyring entries are read lazily, at most once per
/// workspace and from the slot the file names, so a command reads only the
/// entry it uses.
pub struct CredentialStore {
    parts: FileParts,
    keyring: Box<dyn Keyring>,
    lookups: BTreeMap<String, OnceCell<SlotRead>>,
    warnings: RefCell<Vec<CredentialWarning>>,
}
impl fmt::Debug for CredentialStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CredentialStore")
            .field("format", &self.parts.format)
            .field("workspaces", &self.parts.workspaces)
            .field("default", &self.parts.default)
            .field("oauth", &self.parts.oauth)
            .finish_non_exhaustive()
    }
}
impl CredentialStore {
    pub fn new(manifest: CredentialManifest, keyring: Box<dyn Keyring>) -> Self {
        let CredentialManifest { parts, warnings } = manifest;
        let lookups = match parts.format {
            CredentialFormat::Metadata => parts
                .workspaces
                .iter()
                .map(|workspace| (workspace.clone(), OnceCell::new()))
                .collect(),
            CredentialFormat::Inline => BTreeMap::new(),
        };
        Self {
            parts,
            keyring,
            lookups,
            warnings: RefCell::new(warnings),
        }
    }

    pub fn format(&self) -> CredentialFormat {
        self.parts.format
    }

    pub fn workspaces(&self) -> &[String] {
        &self.parts.workspaces
    }

    /// The default workspace; a store with a single workspace needs none set.
    pub fn default(&self) -> Option<&str> {
        self.parts.effective_default()
    }

    /// The kind of credential the file says `workspace` has, without
    /// reading the keyring; `None` when it is not stored.
    pub fn kind(&self, workspace: &str) -> Option<CredentialKind> {
        self.parts.kind(workspace)
    }

    /// The credential stored for `workspace`, reading its keyring slot on
    /// first use. A missing, unreadable or undecodable entry is `None`, with
    /// a warning.
    pub fn credential(&self, workspace: &str) -> Option<&StoredCredential> {
        if let Some(credential) = self.parts.inline.get(workspace) {
            return Some(credential);
        }
        match self.read(workspace)? {
            SlotRead::Hit(credential) => Some(credential),
            SlotRead::Miss | SlotRead::Failed(_) | SlotRead::Corrupt => None,
        }
    }

    /// Whether `workspace`'s keyring entry could not be read at all (the
    /// keyring is unavailable, say), as opposed to missing or undecodable:
    /// only then does nothing that needs the keyring work either.
    pub fn lookup_failed(&self, workspace: &str) -> bool {
        matches!(self.read(workspace), Some(SlotRead::Failed(_)))
    }

    /// What reading `workspace`'s keyring slot found, reading it on first
    /// use; `None` for a workspace with no slot (unlisted, or plaintext).
    fn read(&self, workspace: &str) -> Option<&SlotRead> {
        let cell = self.lookups.get(workspace)?;
        Some(cell.get_or_init(|| {
            let kind = self
                .parts
                .kind(workspace)
                .expect("a workspace with a lookup is listed");
            let read = SlotRead::read(self.keyring.as_ref(), kind, workspace);
            self.warnings.borrow_mut().extend(read.warning(workspace));
            read
        }))
    }

    /// The keyring credentials are read from, for storing and deleting them too.
    pub fn keyring(&self) -> &dyn Keyring {
        self.keyring.as_ref()
    }

    /// Warnings gathered so far (an invalid default, keyring misses, an
    /// unreadable OAuth entry), each returned once.
    pub fn take_warnings(&self) -> Vec<CredentialWarning> {
        self.warnings.take()
    }

    /// The file as read: its layout, workspaces, the default it names (if
    /// any), its OAuth membership and its plaintext credentials. No keyring
    /// entry is read.
    pub fn file_parts(&self) -> FileParts {
        self.parts.clone()
    }
}

#[cfg(test)]
mod tests;
