//! The bulk archive/delete/move commands: reading the IDs, running every
//! item with a progress line, and the summary.
use std::{collections::HashSet, io::Read, path::Path};

use futures_util::{StreamExt, stream};

use crate::cli::{BulkArgs, HookArgs};
use crate::ctx::Ctx;
use crate::error::{Error, Failure, Result};
use crate::hook::{Approval, Batch};

pub struct BulkInput<'a> {
    pub argv: Option<&'a [String]>,
    pub file: Option<&'a Path>,
    pub stdin: bool,
}
impl<'a> From<&'a BulkArgs> for BulkInput<'a> {
    fn from(args: &'a BulkArgs) -> Self {
        Self {
            argv: args.bulk.as_deref(),
            file: args.bulk_file.as_deref(),
            stdin: args.bulk_stdin,
        }
    }
}
impl BulkInput<'_> {
    pub fn requested(&self) -> bool {
        self.argv.is_some_and(|ids| !ids.is_empty()) || self.file.is_some() || self.stdin
    }
}
fn parse_ids(text: &str) -> impl Iterator<Item = &str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.split(|ch: char| ch == ',' || ch.is_whitespace())
        .filter(|id| !id.is_empty())
}
/// Read and decode every selected input before printing a count or dispatching requests.
/// argv tokens deliberately remain unsplit and untrimmed.
pub fn collect_ids(input: &BulkInput<'_>, stdin: &mut impl Read) -> Result<Vec<String>> {
    let mut ids = input.argv.unwrap_or_default().to_vec();
    if let Some(path) = input.file {
        let bytes = std::fs::read(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Error::new(format!("File not found: {}", path.display()))
            } else {
                Error::new(format!("Failed to read bulk file: {}", path.display()))
                    .with_source(error)
            }
        })?;
        let text = String::from_utf8(bytes).map_err(|error| {
            Error::new(format!("Bulk file must be valid UTF-8: {}", path.display()))
                .with_hint("Re-save the file as UTF-8 text.")
                .with_source(error)
        })?;
        ids.extend(parse_ids(&text).map(str::to_owned));
    }
    if input.stdin {
        let mut bytes = Vec::new();
        stdin
            .read_to_end(&mut bytes)
            .map_err(|error| Error::new("Failed to read bulk stdin").with_source(error))?;
        let text = String::from_utf8(bytes).map_err(|error| {
            Error::new("Bulk stdin must be valid UTF-8")
                .with_hint("Provide UTF-8 text on stdin.")
                .with_source(error)
        })?;
        ids.extend(parse_ids(&text).map(str::to_owned));
    }
    let mut seen = HashSet::new();
    ids.retain(|id| seen.insert(id.clone()));
    Ok(ids)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BulkOutcome {
    Succeeded,
    Failed { message: String, failure: Failure },
}

impl BulkOutcome {
    /// The outcome of an item that failed with `error`. Rows show only the
    /// error's message, not its suggestion or context.
    pub fn failed(error: &Error) -> Self {
        Self::Failed {
            message: error.message().to_owned(),
            failure: item_failure(error),
        }
    }
}

/// The class a failed item counts as: its runtime class, or general for an
/// item that could not be used at all, such as an ID that does not parse.
fn item_failure(error: &Error) -> Failure {
    error.failure().unwrap_or(Failure::General)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulkResult {
    pub id: String,
    pub name: Option<String>,
    pub outcome: BulkOutcome,
}
impl BulkResult {
    pub fn succeeded(&self) -> bool {
        matches!(self.outcome, BulkOutcome::Succeeded)
    }
}

/// How a bulk command names what it does: `archive`/`archived`.
#[derive(Clone, Copy, Debug)]
pub struct Verb {
    pub present: &'static str,
    pub past: &'static str,
}

/// A listed item that was looked up and can be changed.
pub struct Found<T> {
    /// The reference as it was listed.
    pub original: String,
    /// How the item is shown, like `ENG-1: Fix login`.
    pub name: String,
    pub item: T,
}

impl<T> Found<T> {
    /// The row for this item once `op` has run.
    pub fn result(&self, outcome: std::result::Result<(), Error>) -> BulkResult {
        BulkResult {
            id: self.original.clone(),
            name: Some(self.name.clone()),
            outcome: match outcome {
                Ok(()) => BulkOutcome::Succeeded,
                Err(error) => BulkOutcome::failed(&error),
            },
        }
    }
}

/// A listed item that could not be looked up, why, and the failure's class.
pub struct Skipped {
    pub original: String,
    pub reason: String,
    pub failure: Failure,
}

impl Skipped {
    /// `original` names no `entity`, as in `Issue not found`.
    pub fn not_found(original: String, entity: &str) -> Self {
        Self {
            original,
            reason: format!("{entity} not found"),
            failure: Failure::NotFound,
        }
    }

    /// Looking up `original` failed with `error`.
    pub fn failed(original: String, error: &Error) -> Self {
        Self {
            original,
            reason: error.message().to_owned(),
            failure: item_failure(error),
        }
    }
}

impl From<Skipped> for BulkResult {
    fn from(skipped: Skipped) -> Self {
        Self {
            id: skipped.original,
            name: None,
            outcome: BulkOutcome::Failed {
                message: skipped.reason,
                failure: skipped.failure,
            },
        }
    }
}

/// The error when none of the listed `noun`s (plural) could be looked up:
/// "could not be found" only when every one was missing, otherwise the most
/// serious failure among `skipped`, which must not be empty.
pub fn none_found(skipped: &[Skipped], noun: &str) -> Error {
    let failure = Failure::fold(skipped.iter().map(|skipped| skipped.failure))
        .expect("an empty lookup skipped at least one listed item");
    Error::failed(
        failure,
        format!(
            "None of the listed {noun} could be {}",
            skip_reason(skipped)
        ),
    )
}

/// Looks up every listed item, five at a time behind a spinner, before
/// anything is confirmed or changed. Both lists keep the input order.
pub fn look_up<I, T, F, Fut>(ctx: &Ctx, items: Vec<I>, op: F) -> (Vec<Found<T>>, Vec<Skipped>)
where
    F: FnMut(I) -> Fut,
    Fut: Future<Output = std::result::Result<Found<T>, Skipped>>,
{
    let rows: Vec<_> = ctx.spin(true, stream::iter(items).map(op).buffered(5).collect());
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for row in rows {
        match row {
            Ok(item) => found.push(item),
            Err(row) => missing.push(row),
        }
    }
    (found, missing)
}

/// What a bulk command is about to change, and the listed items it skips
/// because they could not be looked up.
pub fn preview<T>(found: &[Found<T>], missing: &[Skipped], noun: &str, verb: Verb) -> String {
    let mut output = String::new();
    if !found.is_empty() {
        output.push_str(&format!(
            "{} to {}:\n",
            count(found.len(), noun),
            verb.present
        ));
        for item in found {
            output.push_str(&format!("  {}\n", item.name));
        }
    }
    if !missing.is_empty() {
        output.push_str(&format!(
            "Skipping {} that could not be {}:\n",
            count(missing.len(), noun),
            skip_reason(missing)
        ));
        for skipped in missing {
            output.push_str(&format!("  {}: {}\n", skipped.original, skipped.reason));
        }
    }
    output
}

/// What could not be done for `skipped` items: "found" only when every one
/// is missing, since a lookup that failed says nothing about whether the item
/// exists; otherwise "looked up".
fn skip_reason(skipped: &[Skipped]) -> &'static str {
    match Failure::fold(skipped.iter().map(|skipped| skipped.failure)) {
        Some(Failure::NotFound) | None => "found",
        Some(Failure::General | Failure::Auth | Failure::Unavailable) => "looked up",
    }
}

/// `count` of `noun`, as in `1 issue` or `3 issues`.
pub fn count(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// The found items, each with its write that passed the hooks, and the
/// approval that sends them.
pub type Proposed<T, P> = (Vec<(Found<T>, P)>, Approval);

/// Runs the hooks on the write `add` proposes for each found item, in input
/// order, before any is sent: one refusal fails the whole command and sends
/// nothing. `None` when `--dry-run` printed the writes instead, unless some
/// listed `noun`s (singular) were `missing`: then the dry run fails as the
/// real run would, with the combined class of their failures, after
/// printing the writes of the others. The caller approves each pending
/// write with the [`Approval`].
pub fn prepare<T, P>(
    ctx: &Ctx,
    hook: &HookArgs,
    found: Vec<Found<T>>,
    missing: &[Skipped],
    noun: &str,
    mut add: impl FnMut(&mut Batch<'_>, &T) -> Result<P>,
) -> Result<Option<Proposed<T, P>>> {
    let mut batch = Batch::new(ctx, hook)?;
    let mut items = Vec::with_capacity(found.len());
    for found in found {
        let pending = add(&mut batch, &found.item)?;
        items.push((found, pending));
    }
    if let Some(approval) = batch.finish()? {
        return Ok(Some((items, approval)));
    }
    match Failure::fold(missing.iter().map(|skipped| skipped.failure)) {
        None => Ok(None),
        Some(failure) => Err(Error::failed(
            failure,
            format!(
                "{} could not be {}",
                count(missing.len(), noun),
                skip_reason(missing)
            ),
        )),
    }
}

/// Runs `op` for every item, five at a time, keeping the input order in the
/// results. While stderr is a terminal a progress line counts them off.
pub fn run<T, F, Fut>(ctx: &Ctx, items: Vec<T>, op: F) -> Result<Vec<BulkResult>>
where
    F: FnMut(T) -> Fut,
    Fut: Future<Output = BulkResult>,
{
    let total = items.len();
    let show_progress = ctx.terminal().stderr_tty;
    let results = ctx.block_on(async {
        let mut rows = stream::iter(items).map(op).buffered(5);
        let mut results: Vec<BulkResult> = Vec::with_capacity(total);
        while let Some(row) = rows.next().await {
            results.push(row);
            if show_progress {
                let succeeded = results.iter().filter(|row| row.succeeded()).count();
                ctx.eprint(progress(results.len(), total, succeeded))?;
            }
        }
        Ok::<_, Error>(results)
    })?;
    if show_progress && total > 0 {
        let width = progress(total, total, total).chars().count();
        ctx.eprint(format!("\r{}\r", " ".repeat(width)))?;
    }
    Ok(results)
}

/// Prints the outcome of every item and fails (already reported) when any did.
pub fn report(ctx: &Ctx, results: &[BulkResult], noun: &str, verb: Verb) -> Result<()> {
    let (summary, failed) = summary(results, noun, verb);
    // The blank line sets the summary off from the listing and progress on
    // stderr; on stdout it would be the first line a script reads.
    ctx.eprint("\n")?;
    ctx.print(summary)?;
    match failed {
        Some(failure) => Err(Error::reported(failure)),
        None => Ok(()),
    }
}

/// The summary after a bulk run, and the combined class of its failures
/// (`None` when nothing failed). `noun` is singular, as in `issue`.
pub fn summary(results: &[BulkResult], noun: &str, verb: Verb) -> (String, Option<Failure>) {
    let total = results.len();
    let succeeded = results.iter().filter(|row| row.succeeded()).count();
    let failed = total - succeeded;
    let count = |n: usize| count(n, noun);
    let mut output = String::new();
    if failed == 0 {
        output.push_str(&format!(
            "✓ Successfully {} {}\n",
            verb.past,
            count(succeeded)
        ));
        return (output, None);
    }
    if succeeded == 0 {
        output.push_str(&format!(
            "✗ Failed to {} all {}\n",
            verb.present,
            count(total)
        ));
    } else {
        output.push_str(&format!(
            "Completed: {succeeded}/{} {}\n  ✓ Succeeded: {succeeded}\n  ✗ Failed: {failed}\n",
            count(total),
            verb.past
        ));
    }
    output.push_str("\nFailed operations:\n");
    for row in results {
        if let BulkOutcome::Failed { message: error, .. } = &row.outcome {
            let name = row
                .name
                .as_deref()
                .filter(|name| !name.is_empty())
                .map_or_else(String::new, |name| format!(" ({name})"));
            output.push_str(&format!("  - {}{name}: {error}\n", row.id));
        }
    }
    let failure = Failure::fold(results.iter().filter_map(|row| match &row.outcome {
        BulkOutcome::Succeeded => None,
        BulkOutcome::Failed { failure, .. } => Some(*failure),
    }));
    (output, failure)
}

fn progress(completed: usize, total: usize, succeeded: usize) -> String {
    // The percentage rounded half up, in integer arithmetic.
    let percent = (completed * 200 + total) / (total * 2);
    format!(
        "\r⏳ {completed}/{total} ({percent}%) - ✓ {succeeded} ✗ {}",
        completed - succeeded
    )
}

#[cfg(test)]
mod tests {
    use super::{BulkInput, BulkOutcome, BulkResult, Verb, collect_ids, summary};
    use crate::error::Failure;

    const ARCHIVE: Verb = Verb {
        present: "archive",
        past: "archived",
    };

    fn row(id: &str, outcome: BulkOutcome) -> BulkResult {
        BulkResult {
            id: id.to_owned(),
            name: Some(format!("{id}: Title")),
            outcome,
        }
    }

    fn failed(id: &str, message: &str, failure: Failure) -> BulkResult {
        row(
            id,
            BulkOutcome::Failed {
                message: message.to_owned(),
                failure,
            },
        )
    }

    #[test]
    fn summaries_count_successes_and_list_failures() {
        let ok = row("ENG-1", BulkOutcome::Succeeded);
        let failed = failed("ENG-2", "Issue not found", Failure::NotFound);
        assert_eq!(
            summary(std::slice::from_ref(&ok), "issue", ARCHIVE),
            ("✓ Successfully archived 1 issue\n".to_owned(), None)
        );
        assert_eq!(
            summary(&[ok, failed.clone()], "issue", ARCHIVE),
            (
                "Completed: 1/2 issues archived\n  ✓ Succeeded: 1\n  ✗ Failed: 1\n\nFailed operations:\n  - ENG-2 (ENG-2: Title): Issue not found\n"
                    .to_owned(),
                Some(Failure::NotFound)
            )
        );
        assert!(
            summary(&[failed], "issue", ARCHIVE)
                .0
                .starts_with("✗ Failed to archive all 1 issue\n")
        );
    }

    #[test]
    fn ids_come_from_argv_file_and_stdin_without_duplicates() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("ids");
        std::fs::write(&file, "\u{feff}ENG-1,ENG-2\n ENG-1\tENG-3\n").expect("write ids");
        let argv = vec![" Raw, argv ".to_owned()];
        let input = BulkInput {
            argv: Some(&argv),
            file: Some(&file),
            stdin: true,
        };
        assert_eq!(
            collect_ids(&input, &mut &b"ENG-4,ENG-2"[..]).expect("ids"),
            [" Raw, argv ", "ENG-1", "ENG-2", "ENG-3", "ENG-4"]
        );
    }

    #[test]
    fn ids_must_be_utf8() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("ids");
        std::fs::write(&file, b"ENG-1,\xff").expect("write ids");
        let from_file = BulkInput {
            argv: None,
            file: Some(&file),
            stdin: false,
        };
        let error = collect_ids(&from_file, &mut &b""[..]).expect_err("invalid file");
        assert!(error.message().starts_with("Bulk file must be valid UTF-8"));
        let from_stdin = BulkInput {
            argv: None,
            file: None,
            stdin: true,
        };
        let error = collect_ids(&from_stdin, &mut &b"\xff"[..]).expect_err("invalid stdin");
        assert_eq!(error.message(), "Bulk stdin must be valid UTF-8");
    }
}
