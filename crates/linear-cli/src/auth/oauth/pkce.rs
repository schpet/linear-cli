//! PKCE (RFC 7636, S256) and the `state` parameter: the random values that
//! tie an authorization code to this login attempt.
use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

use crate::error::Error;

/// Random bytes behind a verifier or a state: 43 base64url characters.
const RANDOM_BYTES: usize = 32;

/// The operating system could not supply random bytes. Login stops rather
/// than continue with weaker values.
#[derive(Debug)]
pub struct EntropyError(getrandom::Error);

impl fmt::Display for EntropyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the operating system could not supply random bytes")
    }
}

impl std::error::Error for EntropyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

impl From<EntropyError> for Error {
    fn from(error: EntropyError) -> Self {
        Error::new(format!("Could not start the OAuth login: {error}")).with_source(error)
    }
}

/// 32 bytes from the OS CSPRNG as 43 unpadded base64url characters.
fn random_text() -> Result<String, EntropyError> {
    let mut bytes = [0_u8; RANDOM_BYTES];
    getrandom::fill(&mut bytes).map_err(EntropyError)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// The PKCE code verifier. It is sent only to Linear's token endpoint.
/// `Debug` never shows it.
#[derive(Clone, Eq, PartialEq)]
pub struct Verifier(String);

impl Verifier {
    pub fn generate() -> Result<Self, EntropyError> {
        random_text().map(Self)
    }

    /// A verifier from known text, for test vectors.
    #[cfg(test)]
    pub(crate) fn from_text(text: &str) -> Self {
        Self(text.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The S256 challenge: unpadded base64url of SHA-256 over the
    /// verifier's ASCII.
    pub fn challenge(&self) -> Challenge {
        Challenge(URL_SAFE_NO_PAD.encode(Sha256::digest(self.0.as_bytes())))
    }
}

impl fmt::Debug for Verifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Verifier(<redacted>)")
    }
}

/// The PKCE code challenge sent in the authorize URL.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Challenge(String);

impl Challenge {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The `state` parameter: independent of the verifier, and checked on every
/// callback, denials included.
#[derive(Clone, Eq, PartialEq)]
pub struct State(String);

impl State {
    pub fn generate() -> Result<Self, EntropyError> {
        random_text().map(Self)
    }

    /// A state from known text, for tests.
    #[cfg(test)]
    pub(crate) fn from_text(text: &str) -> Self {
        Self(text.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `received` is this state, comparing every byte so the time
    /// taken does not depend on where they differ.
    pub fn matches(&self, received: &str) -> bool {
        let expected = self.0.as_bytes();
        let received = received.as_bytes();
        expected.len() == received.len()
            && expected
                .iter()
                .zip(received)
                .fold(0_u8, |diff, (a, b)| diff | (a ^ b))
                == 0
    }
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("State(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_base64url(text: &str) -> bool {
        text.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    }

    #[test]
    fn the_challenge_matches_rfc_7636_appendix_b() {
        let verifier = Verifier::from_text("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(
            verifier.challenge().as_str(),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn verifiers_and_states_are_43_base64url_characters_and_differ() {
        let verifier = Verifier::generate().expect("entropy");
        let state = State::generate().expect("entropy");
        for text in [verifier.as_str(), state.as_str()] {
            assert_eq!(text.len(), 43, "{text}");
            assert!(is_base64url(text), "{text}");
        }
        assert_ne!(verifier.as_str(), state.as_str());
        assert_ne!(
            Verifier::generate().expect("entropy").as_str(),
            verifier.as_str()
        );
        let challenge = verifier.challenge();
        assert_eq!(challenge.as_str().len(), 43);
        assert!(is_base64url(challenge.as_str()));
    }

    #[test]
    fn state_matching_is_exact() {
        let state = State::from_text("abc");
        assert!(state.matches("abc"));
        for other in ["abd", "ab", "abcd", "", "ABC"] {
            assert!(!state.matches(other), "{other}");
        }
    }

    #[test]
    fn debug_never_shows_the_values() {
        let verifier = Verifier::from_text("secret-verifier");
        let state = State::from_text("secret-state");
        assert_eq!(format!("{verifier:?}"), "Verifier(<redacted>)");
        assert_eq!(format!("{state:?}"), "State(<redacted>)");
    }
}
