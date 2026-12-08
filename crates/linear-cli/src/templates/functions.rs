//! Template functions and filters over plain values: shortened text, linked
//! or plain labels, and timestamps. None of them reads process state; the
//! clock and display zone come from the command that renders.
use chrono::{DateTime, SecondsFormat, TimeZone, Utc};
use minijinja::value::{Value, ValueKind};
use minijinja::{Error, ErrorKind, State};
use pulldown_cmark::{Event, Options, Parser, TagEnd};
use unicode_segmentation::UnicodeSegmentation;

use crate::platform::terminal_text;

/// The longest excerpt a template can ask for, in grapheme clusters.
const EXCERPT_LIMIT: usize = 1000;
const EXCERPT_DEFAULT: usize = 100;

fn invalid(message: impl Into<std::borrow::Cow<'static, str>>) -> Error {
    Error::new(ErrorKind::InvalidOperation, message)
}

fn charge(state: &State, bytes: usize) -> Result<(), Error> {
    state.consume_fuel(u64::try_from(bytes / 16 + 1).expect("byte count fits in u64"))
}

/// `text | excerpt([max])`: Markdown read as one line of plain text, cut to
/// `max` grapheme clusters with an ellipsis when it is longer.
pub(super) fn excerpt(state: &State, text: &str, max: Option<i64>) -> Result<String, Error> {
    let max = match max {
        None => EXCERPT_DEFAULT,
        Some(max) => usize::try_from(max)
            .ok()
            .filter(|max| (1..=EXCERPT_LIMIT).contains(max))
            .ok_or_else(|| {
                invalid(format!(
                    "excerpt length must be between 1 and {EXCERPT_LIMIT}"
                ))
            })?,
    };
    charge(state, text.len())?;
    Ok(shorten(&plain_text(text), max))
}

/// The text a reader sees in rendered Markdown, on one line.
fn plain_text(markdown: &str) -> String {
    let mut out = String::new();
    // The extensions issue views render, so an excerpt reads like the comment.
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Text(text) | Event::Code(text) => out.push_str(&text),
            Event::SoftBreak | Event::HardBreak | Event::Rule => out.push(' '),
            Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::Item
                | TagEnd::CodeBlock
                | TagEnd::BlockQuote(_)
                | TagEnd::TableCell,
            ) => out.push(' '),
            _ => {}
        }
    }
    let line = terminal_text::single_line(&out);
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shorten(text: &str, max: usize) -> String {
    let mut graphemes = text.graphemes(true);
    let kept: String = graphemes.by_ref().take(max).collect();
    if graphemes.next().is_none() {
        kept
    } else {
        format!("{}…", kept.trim_end())
    }
}

/// `link_or_text(url, text)`: `text` linked to `url`, or `text` alone when
/// `url` is `none` or empty. A URL that is present must be valid.
pub(super) fn link_or_text(state: &mut State, args: &[Value]) -> Result<Value, Error> {
    let [url, text] = args else {
        return Err(invalid("expected link_or_text(url, text)"));
    };
    if text.as_str().is_none() {
        return Err(invalid("link_or_text text must be a string"));
    }
    match url.kind() {
        ValueKind::None => Ok(text.clone()),
        ValueKind::String if url.as_str() == Some("") => Ok(text.clone()),
        ValueKind::String => super::display::hyperlink(state, args),
        _ => Err(invalid("link_or_text url must be a string or none")),
    }
}

/// `value | datetime(style)`: an RFC 3339 timestamp in `zone`, as a date,
/// a time, both, a relative time, or the UTC instant.
pub(super) fn datetime<Tz: TimeZone>(
    state: &State,
    value: &str,
    style: &str,
    now: DateTime<Utc>,
    zone: &Tz,
) -> Result<String, Error>
where
    Tz::Offset: std::fmt::Display,
{
    charge(state, value.len())?;
    format_instant(value, style, now, zone).map_err(invalid)
}

fn format_instant<Tz: TimeZone>(
    value: &str,
    style: &str,
    now: DateTime<Utc>,
    zone: &Tz,
) -> Result<String, &'static str>
where
    Tz::Offset: std::fmt::Display,
{
    let instant = DateTime::parse_from_rfc3339(value)
        .map_err(|_| "datetime expects an RFC 3339 timestamp")?
        .to_utc();
    let local = instant.with_timezone(zone);
    match style {
        "date" => Ok(local.format("%Y-%m-%d").to_string()),
        "time" => Ok(local.format("%H:%M").to_string()),
        "datetime" => Ok(local.format("%Y-%m-%d %H:%M").to_string()),
        "relative" => Ok(crate::commands::relative_time::ago(instant, now, zone)),
        "iso" => Ok(instant.to_rfc3339_opts(SecondsFormat::Millis, true)),
        _ => Err("datetime style must be date, time, datetime, relative or iso"),
    }
}

#[cfg(test)]
mod tests;
