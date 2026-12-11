//! Keeping what the user typed when the hooks stop the write it was for, so
//! a refusal or a failing hook never throws away a comment or description
//! written in the editor or the wizard.
use std::path::Path;

use crate::error::Error;

/// Where the text came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    /// A flag or a file: the user still has it.
    Given,
    /// Typed in the editor or at a prompt: saved if the write fails.
    Typed,
}

/// What the typed text is, and how to send it again.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// A comment's body, sent again with `--body-file`.
    Comment,
    /// An issue's description from the `-i` wizard, which takes no
    /// `--description-file`.
    WizardDescription,
    /// A project or initiative status update's body, sent again with
    /// `--body-file`.
    StatusUpdate,
    /// A document's content, sent again with `--content-file`.
    Document,
}

/// `error`, the failure of the write `typed` was typed for, with a hint
/// saying where the text is now saved and how to send it again. Its kind
/// and exit status are unchanged. When saving fails the hint says so, and
/// names no file. With nothing typed (text given by flag or file, which the
/// user still has) the error is returned as it is.
pub fn rescue(error: Error, typed: Option<&str>, kind: Kind) -> Error {
    let Some(text) = typed else {
        return error;
    };
    let what = match kind {
        Kind::Comment => "comment",
        Kind::WizardDescription => "description",
        Kind::StatusUpdate => "status update",
        Kind::Document => "document text",
    };
    let saved = match crate::platform::editor::save_draft(text) {
        Ok(path) => {
            let path = shell_word(&path);
            match kind {
                Kind::Comment => format!(
                    "Your comment is saved in {path}; to try again without retyping it, pass `--body-file {path}`."
                ),
                Kind::WizardDescription => format!(
                    "Your description is saved in {path}; to try again without retyping it, run `linear issue create` without -i, passing --title, --team and any other fields as flags with `--description-file {path}`."
                ),
                Kind::StatusUpdate => format!(
                    "Your status update is saved in {path}; to try again without retyping it, pass `--body-file {path}`."
                ),
                Kind::Document => format!(
                    "Your document text is saved in {path}; to try again without retyping it, pass `--content-file {path}`."
                ),
            }
        }
        Err(save) => format!("Your {what} could not be saved: {save}."),
    };
    let hint = match error.hint() {
        Some(hint) => format!("{hint} {saved}"),
        None => saved,
    };
    error.with_hint(hint)
}

/// `path` as one shell word: as it is when it holds only characters a
/// shell leaves alone, single-quoted otherwise.
fn shell_word(path: &Path) -> String {
    let text = path.display().to_string();
    if !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+:@%".contains(c))
    {
        text
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::shell_word;

    #[test]
    fn paths_are_one_shell_word() {
        assert_eq!(
            shell_word(Path::new("/tmp/linear-draft-1-0.md")),
            "/tmp/linear-draft-1-0.md"
        );
        assert_eq!(
            shell_word(Path::new("/tmp/my dir/x.md")),
            "'/tmp/my dir/x.md'"
        );
        assert_eq!(
            shell_word(Path::new("/tmp/it's/x.md")),
            r"'/tmp/it'\''s/x.md'"
        );
    }
}
