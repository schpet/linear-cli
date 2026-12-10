//! Reading user-supplied text (bodies, descriptions, document content) from files and stdin.
//!
//! Every command reads supplied text by one rule: leading byte-order marks
//! and trailing whitespace (such as the final newline) are dropped, and text
//! that is then empty counts as none. A command makes no text an error for a
//! required body and the same as not passing the flag for an optional field.
use crate::cli::values::TextSource;
use crate::error::Error;
use std::{io::Read, path::Path};

/// Reads a whole `--body-file`-style source: the named file, or all of stdin
/// for `-`. Invalid UTF-8 is an `InvalidData` error.
pub fn read_source(source: &TextSource) -> std::io::Result<Option<String>> {
    match source {
        TextSource::File(path) => read_text_file(path),
        TextSource::Stdin => {
            let mut text = String::new();
            std::io::stdin().lock().read_to_string(&mut text)?;
            Ok(content(text))
        }
    }
}

/// Reads a file of supplied text, such as a path typed at a prompt.
pub fn read_text_file(path: impl AsRef<Path>) -> std::io::Result<Option<String>> {
    std::fs::read_to_string(path).map(content)
}

/// Reads a whole UTF-8 file as it is, but for a leading byte-order mark.
/// Invalid UTF-8 surfaces as an `InvalidData` error rather than being replaced.
pub fn read_file(path: impl AsRef<Path>) -> std::io::Result<String> {
    std::fs::read_to_string(path).map(strip_bom)
}

/// Reads all of a non-terminal stdin as UTF-8 supplied text.
pub fn read_stdin(mut reader: impl Read) -> Result<Option<String>, Error> {
    let mut text = String::new();
    reader
        .read_to_string(&mut text)
        .map_err(|error| Error::new(format!("Failed to read stdin: {error}")).with_source(error))?;
    Ok(content(text))
}

fn content(text: String) -> Option<String> {
    let content = normalize(&text);
    (!content.is_empty()).then_some(content)
}

/// `text` as a file of supplied text reads: without leading byte-order marks
/// and without trailing whitespace. Normalizing twice changes nothing.
pub fn normalize(text: &str) -> String {
    text.trim_start_matches('\u{feff}').trim_end().to_owned()
}

fn strip_bom(text: String) -> String {
    match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_owned(),
        None => text,
    }
}

/// Markdown typed in an editor, `None` when it is blank. Blank lines before
/// the text, leading byte order marks and trailing whitespace are dropped,
/// but not the first line's indentation, which is Markdown: an indented
/// code block.
pub fn edited_markdown(text: &str) -> Option<String> {
    let text = normalize(text);
    let start = text.find(|c: char| !c.is_whitespace())?;
    let line = text[..start].rfind('\n').map_or(0, |newline| newline + 1);
    Some(text[line..].to_owned())
}

pub fn edited_body(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{edited_markdown, normalize};

    #[test]
    fn edited_markdown_keeps_the_first_lines_indentation() {
        assert_eq!(
            edited_markdown("\u{feff}\n  \n    code\nmore  \n\n").as_deref(),
            Some("    code\nmore")
        );
        assert_eq!(edited_markdown(" \n\t\n"), None);
    }

    #[test]
    fn normalizing_drops_every_leading_bom_so_it_is_idempotent() {
        let once = normalize("\u{feff}\u{feff}text \u{feff}\n");
        assert_eq!(once, "text \u{feff}");
        assert_eq!(normalize(&once), once);
    }
}
