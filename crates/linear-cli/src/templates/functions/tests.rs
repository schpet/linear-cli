use chrono::{DateTime, FixedOffset, Utc};

use super::{format_instant, plain_text, shorten};

fn instant(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .expect("test instant")
        .to_utc()
}

#[test]
fn excerpts_read_markdown_as_one_line_of_text() {
    for (markdown, expected) in [
        ("plain", "plain"),
        (
            "# Heading\n\nFirst *emphasis* and `code`.\n\n- one\n- two",
            "Heading First emphasis and code. one two",
        ),
        (
            "[a link](https://example.test) and ![alt](x.png)",
            "a link and alt",
        ),
        ("tab\tand\u{7}bell", "tab and\u{fffd}bell"),
        ("  \n\n  ", ""),
    ] {
        assert_eq!(plain_text(markdown), expected, "{markdown:?}");
    }
}

#[test]
fn excerpts_cut_on_grapheme_clusters() {
    assert_eq!(shorten("short", 5), "short");
    assert_eq!(shorten("longer text", 6), "longer…");
    // A family emoji is one cluster made of several scalars.
    assert_eq!(shorten("👨‍👩‍👧x", 1), "👨‍👩‍👧…");
}

#[test]
fn timestamps_format_in_the_display_zone() {
    let now = instant("2026-09-25T12:00:00Z");
    let vancouver = FixedOffset::west_opt(7 * 3600).expect("offset");
    let value = "2026-09-25T02:30:00.123Z";
    for (style, expected) in [
        ("date", "2026-09-24"),
        ("time", "19:30"),
        ("datetime", "2026-09-24 19:30"),
        ("relative", "9 hours ago"),
        ("iso", "2026-09-25T02:30:00.123Z"),
    ] {
        assert_eq!(
            format_instant(value, style, now, &vancouver).as_deref(),
            Ok(expected),
            "{style}"
        );
    }
    assert!(format_instant(value, "fancy", now, &Utc).is_err());
    assert!(format_instant("2026-09-25", "date", now, &Utc).is_err());
}
