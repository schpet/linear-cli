//! Flag value types and parsers shared across commands.
use std::ffi::OsStr;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use clap::ValueEnum;
use clap::builder::{NonEmptyStringValueParser, TypedValueParser};

use crate::graphql::scalars::Float;
use crate::refs::reject_linear_url;

/// A user: yourself, or someone to look up.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UserRef {
    /// `@me`, also spelled `self`.
    Me,
    /// An email, a username (display name), or a name or part of one.
    Query(String),
}

impl FromStr for UserRef {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, String> {
        match value {
            _ if value.trim().is_empty() => Err("expected a user".to_owned()),
            "@me" | "self" => Ok(Self::Me),
            _ => {
                reject_linear_url(value, "an email, username, name, or @me")
                    .map_err(|error| error.message().to_owned())?;
                Ok(Self::Query(value.to_owned()))
            }
        }
    }
}

impl fmt::Display for UserRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Me => f.write_str("@me"),
            Self::Query(query) => f.write_str(query),
        }
    }
}

/// An issue argument: an issue named outright, or a reference that reads it
/// from the repository. Nothing is read until the command resolves it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum IssueRef {
    /// `@git`: the first issue ID in the current git branch's name.
    Git,
    /// `@jj`: the issues `Linear-issue` trailers name in `trunk()..@`.
    Jj,
    /// An identifier like ENG-123, an issue URL, or a number in the
    /// configured team, as typed.
    Named(String),
}

impl FromStr for IssueRef {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, String> {
        match value {
            _ if value.trim().is_empty() => Err("expected an issue".to_owned()),
            "@git" => Ok(Self::Git),
            "@jj" => Ok(Self::Jj),
            _ if value.starts_with('@') => Err(format!(
                "unknown issue reference {value}; use @git, @jj, or an issue ID like ENG-123"
            )),
            _ => Ok(Self::Named(value.to_owned())),
        }
    }
}

/// Blank values get [`NonBlank`]'s error, like every other argument.
impl clap::builder::ValueParserFactory for IssueRef {
    type Parser = clap::builder::TryMapValueParser<NonBlank, fn(String) -> Result<Self, String>>;

    fn value_parser() -> Self::Parser {
        NonBlank.try_map(|text| text.parse())
    }
}

impl fmt::Display for IssueRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Git => f.write_str("@git"),
            Self::Jj => f.write_str("@jj"),
            Self::Named(input) => f.write_str(input),
        }
    }
}

/// Text that must not be empty or only whitespace, such as a title, name, or
/// reference. An empty value gets clap's "a value is required" error.
#[derive(Clone, Copy, Debug)]
pub struct NonBlank;

impl TypedValueParser for NonBlank {
    type Value = String;

    fn parse_ref(
        &self,
        cmd: &clap::Command,
        arg: Option<&clap::Arg>,
        value: &OsStr,
    ) -> Result<String, clap::Error> {
        NonEmptyStringValueParser::new().parse_ref(cmd, arg, value)?;
        let not_blank = |text: &str| {
            if text.trim().is_empty() {
                Err("the value is only whitespace")
            } else {
                Ok(text.to_owned())
            }
        };
        not_blank.parse_ref(cmd, arg, value)
    }
}

/// A status update's ID: the UUID `list --json` prints, checked before any
/// config is read.
pub fn status_update_id(value: &str) -> Result<String, String> {
    if crate::refs::is_linear_uuid(value) {
        // Linear's spelling, so hooks see one ID for one update.
        Ok(value.to_ascii_lowercase())
    } else {
        Err("not a status update ID; pass the `id` that `list <PROJECT or INITIATIVE> --json` prints".to_owned())
    }
}

/// A comment's UUID, checked before any config is read. A comment link is
/// refused with its own explanation (its anchor carries only the first eight
/// characters of the ID), as are other Linear URLs and anything else that is
/// not a UUID.
pub fn comment_id(value: &str) -> Result<String, String> {
    crate::refs::reject_comment_url(value).map_err(|error| explained(&error))?;
    uuid(
        value,
        "a comment UUID",
        "not a comment UUID; pass the comment's full UUID, from `linear issue comment list <issue> --json`",
    )
}

/// `--reply-to`: the UUID of the top-level comment to reply to, checked as
/// [`comment_id`] is.
pub fn parent_comment_id(value: &str) -> Result<String, String> {
    crate::refs::reject_comment_url(value).map_err(|error| explained(&error))?;
    uuid(
        value,
        "the UUID of the comment to reply to",
        "not a comment UUID; --reply-to takes the UUID of the top-level comment to reply to, as `comment list --json` shows it",
    )
}

/// A milestone's UUID, checked before any config is read; a Linear URL or
/// anything else that is not a UUID is refused.
pub fn milestone_id(value: &str) -> Result<String, String> {
    uuid(
        value,
        "a milestone UUID",
        "not a milestone UUID; pass the `id` that `linear milestone list --project <project> --json` prints",
    )
}

/// An attachment's UUID, checked before any config is read.
pub fn attachment_id(value: &str) -> Result<String, String> {
    uuid(
        value,
        "an attachment UUID",
        "not an attachment UUID; pass the `id` that `linear attachment list <issue>` prints",
    )
}

/// A notification's UUID, checked before any config is read.
pub fn notification_id(value: &str) -> Result<String, String> {
    uuid(
        value,
        "a notification UUID",
        "not a notification UUID; pass the `id` that `linear notification list` prints",
    )
}

/// `value` when it is a UUID. A Linear URL is explained as one the command
/// does not take, asking for `wanted`; anything else fails with `otherwise`.
fn uuid(value: &str, wanted: &str, otherwise: &str) -> Result<String, String> {
    reject_linear_url(value, wanted).map_err(|error| explained(&error))?;
    if crate::refs::is_linear_uuid(value) {
        // Linear's spelling, so hooks see one ID for one thing.
        Ok(value.to_ascii_lowercase())
    } else {
        Err(otherwise.to_owned())
    }
}

/// An error's message and hint, as one value-parser error.
fn explained(error: &crate::error::Error) -> String {
    match error.hint() {
        Some(hint) => format!("{} {hint}", error.message()),
        None => error.message().to_owned(),
    }
}

/// Where to read a body or description from: a file, or `-` for stdin.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TextSource {
    Stdin,
    File(PathBuf),
}

impl FromStr for TextSource {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, String> {
        match value {
            "" => Err("expected a file path, or - for stdin".to_owned()),
            "-" => Ok(Self::Stdin),
            path => Ok(Self::File(PathBuf::from(path))),
        }
    }
}

impl fmt::Display for TextSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stdin => f.write_str("stdin"),
            Self::File(path) => write!(f, "{}", path.display()),
        }
    }
}

/// A `YYYY-MM-DD` calendar date.
pub fn date(value: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| format!("expected a YYYY-MM-DD date, got {value:?}"))
}

/// A `YYYY-MM-DD` date (midnight UTC) or an RFC 3339 date-time such as
/// `2026-01-31T09:00:00Z`.
pub fn date_or_datetime(value: &str) -> Result<DateTime<Utc>, String> {
    if let Ok(date) = NaiveDate::parse_from_str(value, "%Y-%m-%d") {
        return Ok(date.and_time(chrono::NaiveTime::MIN).and_utc());
    }
    DateTime::parse_from_rfc3339(value)
        .map(|datetime| datetime.with_timezone(&Utc))
        .map_err(|_| format!("expected a YYYY-MM-DD date or an RFC 3339 date-time, got {value:?}"))
}

/// A `#RRGGBB` color, as written.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HexColor(String);

impl FromStr for HexColor {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, String> {
        let digits = value
            .strip_prefix('#')
            .filter(|digits| digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()));
        match digits {
            Some(_) => Ok(Self(value.to_owned())),
            None => Err(format!("expected a hex color like #5E6AD2, got {value:?}")),
        }
    }
}

impl From<HexColor> for String {
    fn from(color: HexColor) -> Self {
        color.0
    }
}

/// A finite number for a `sortOrder`; whole values are sent as integers.
pub fn sort_order(value: &str) -> Result<Float, String> {
    serde_json::from_str(value).map_err(|_| format!("expected a number, got {value:?}"))
}

/// An issue estimate in points.
pub fn estimate(value: &str) -> Result<i32, String> {
    value
        .parse::<i32>()
        .ok()
        .filter(|points| *points >= 0)
        .ok_or_else(|| format!("expected a whole number of points, got {value:?}"))
}

/// An issue or project priority, by name or by Linear's number (0-4).
#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum Priority {
    #[value(name = "none", alias = "0")]
    None,
    #[value(name = "urgent", alias = "1")]
    Urgent,
    #[value(name = "high", alias = "2")]
    High,
    #[value(name = "medium", alias = "3")]
    Medium,
    #[value(name = "low", alias = "4")]
    Low,
}

impl Priority {
    /// Linear's number for the priority.
    pub fn number(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Urgent => 1,
            Self::High => 2,
            Self::Medium => 3,
            Self::Low => 4,
        }
    }
}

/// An initiative status.
#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum InitiativeStatus {
    #[value(name = "planned")]
    Planned,
    #[value(name = "active")]
    Active,
    #[value(name = "completed")]
    Completed,
}

impl From<InitiativeStatus> for crate::graphql::operations::initiative::InitiativeStatus {
    fn from(status: InitiativeStatus) -> Self {
        match status {
            InitiativeStatus::Planned => Self::Planned,
            InitiativeStatus::Active => Self::Active,
            InitiativeStatus::Completed => Self::Completed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_or_datetime_normalizes_to_utc() {
        let parse = |value| date_or_datetime(value).map(|datetime| datetime.to_rfc3339());
        assert_eq!(
            parse("2024-02-29"),
            Ok("2024-02-29T00:00:00+00:00".to_owned())
        );
        assert_eq!(
            parse("2026-01-02T03:04:05+02:30"),
            Ok("2026-01-02T00:34:05+00:00".to_owned())
        );
        for invalid in ["2025-02-29", "yesterday", "2026-01-02T03:04:05", "2026-01"] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn sort_order_keeps_whole_numbers_integral() {
        let json = |value| {
            sort_order(value)
                .map(|order| serde_json::to_string(&order).expect("a Float serializes"))
        };
        assert_eq!(json("2"), Ok("2".to_owned()));
        assert_eq!(json("2.0"), Ok("2".to_owned()));
        assert_eq!(json("-1.5"), Ok("-1.5".to_owned()));
        for invalid in ["", "abc", "NaN", "inf", "1e999"] {
            assert!(sort_order(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn user_refs_spell_yourself_two_ways_and_refuse_urls() {
        assert_eq!("@me".parse(), Ok(UserRef::Me));
        assert_eq!("self".parse(), Ok(UserRef::Me));
        assert_eq!(
            "ada@example.com".parse(),
            Ok(UserRef::Query("ada@example.com".to_owned()))
        );
        for invalid in ["", "  ", "https://linear.app/acme/profiles/ada"] {
            assert!(invalid.parse::<UserRef>().is_err(), "{invalid}");
        }
    }

    #[test]
    fn issue_refs_take_exactly_git_and_jj_and_name_anything_else() {
        assert_eq!("@git".parse(), Ok(IssueRef::Git));
        assert_eq!("@jj".parse(), Ok(IssueRef::Jj));
        for named in ["ENG-7", "eng-7", "7", "https://linear.app/acme/issue/ENG-7"] {
            assert_eq!(named.parse(), Ok(IssueRef::Named(named.to_owned())));
        }
        for invalid in ["", "  ", "@", "@me", "@GIT", "@Jj", "@git/main", "@jj "] {
            assert!(invalid.parse::<IssueRef>().is_err(), "{invalid:?}");
        }
        let unknown = "@me".parse::<IssueRef>().expect_err("unknown");
        assert!(unknown.contains("@git, @jj"), "{unknown}");
        for spelled in [IssueRef::Git, IssueRef::Jj] {
            assert_eq!(spelled.to_string().parse(), Ok(spelled));
        }
    }

    #[test]
    fn text_sources_read_stdin_for_a_dash() {
        assert_eq!("-".parse(), Ok(TextSource::Stdin));
        assert_eq!(
            "notes.md".parse(),
            Ok(TextSource::File(PathBuf::from("notes.md")))
        );
        assert!("".parse::<TextSource>().is_err());
    }

    #[test]
    fn hex_color_needs_six_digits() {
        assert_eq!("#5e6AD2".parse(), Ok(HexColor("#5e6AD2".to_owned())));
        for invalid in ["5E6AD2", "#5E6AD", "#5E6AD2F", "#GGGGGG"] {
            assert!(invalid.parse::<HexColor>().is_err(), "{invalid}");
        }
    }
}
