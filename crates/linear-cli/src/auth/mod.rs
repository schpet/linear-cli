//! Stored credentials: the credentials file and its two formats, the system
//! keyring that holds credentials for the keyring format, choosing which
//! credential a command uses, and changing what is stored.
pub mod credential;
pub mod file;
mod format;
pub mod keyring;
pub mod lock;
pub mod mutation;
pub mod oauth;
mod path;
mod resolve;

pub use credential::{CredentialKind, StoredCredential};
pub use format::{
    CredentialFormat, CredentialFormatErrorKind, CredentialManifest, CredentialStore,
    CredentialWarning, FileParts, SlotRead, parse_credentials,
};
pub use keyring::LookupFailureCategory;
pub use path::credentials_path;
pub use resolve::{
    ApiKeyInput, CredentialSelection, CredentialSelectionInputs, WorkspaceChoice, resolve,
};

#[cfg(test)]
pub(crate) mod test_support;
