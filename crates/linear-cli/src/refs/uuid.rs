/// Whether a reference is UUID-shaped; version and variant bits are not checked.
pub fn is_linear_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

/// A new random (version 4) UUID, in lowercase, from the OS CSPRNG: the ID
/// of something the CLI creates and names before Linear has it.
pub fn new_v4() -> Result<String, getrandom::Error> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)?;
    Ok(bytes
        .iter()
        .enumerate()
        .map(|(index, byte)| {
            // The version nibble, then the RFC 4122 variant bits.
            let byte = match index {
                6 => (byte & 0x0f) | 0x40,
                8 => (byte & 0x3f) | 0x80,
                _ => *byte,
            };
            let dash = if matches!(index, 4 | 6 | 8 | 10) {
                "-"
            } else {
                ""
            };
            format!("{dash}{byte:02x}")
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_uuids_are_random_version_4() {
        let id = new_v4().expect("entropy");
        assert!(is_linear_uuid(&id), "{id}");
        assert_eq!(id, id.to_ascii_lowercase());
        assert_eq!(id.as_bytes().get(14), Some(&b'4'));
        assert!(matches!(
            id.as_bytes().get(19),
            Some(b'8' | b'9' | b'a' | b'b')
        ));
        assert_ne!(id, new_v4().expect("entropy"));
    }

    #[test]
    fn uuid_shape_matches_linear_without_version_or_variant_rules() {
        assert!(is_linear_uuid("ABCDEF01-2345-6789-abCD-ef0123456789"));
        assert!(is_linear_uuid("00000000-0000-0000-0000-000000000000"));
        for input in [
            "abcdef01-2345-6789-abcd-ef012345678",
            "abcdef012345-6789-abcd-ef0123456789",
            "abcdef01-2345-6789-abcd-ef012345678g",
            "abcdef01-2345-6789-abcd-ef0123456789\n",
            "abcdef01-2345-6789-abcd-ef012345678é",
        ] {
            assert!(!is_linear_uuid(input), "{input}");
        }
    }
}
