//! Pre-write hooks: user programs that check, or rewrite, a write before it
//! is sent.
//!
//! A hook is declared under `[hooks.<id>]` in the global or project
//! config. The CLI decides when a write is ready, whether the user trusts the
//! program and whether the program's answer is a valid write; the program
//! owns every rule. See `docs/hooks.md`.
pub mod config;
mod protocol;
mod run;
pub mod trust;

use std::fmt;
use std::path::PathBuf;

use serde::Deserialize;

pub use protocol::schema;
pub use run::{check_skips, preflight, prepare};

/// A write a hook can be declared `on`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
pub enum Op {
    #[serde(rename = "issue.create")]
    IssueCreate,
    #[serde(rename = "issue.update")]
    IssueUpdate,
    #[serde(rename = "comment.create")]
    CommentCreate,
}

impl Op {
    pub const ALL: [Self; 3] = [Self::IssueCreate, Self::IssueUpdate, Self::CommentCreate];

    pub fn name(self) -> &'static str {
        match self {
            Self::IssueCreate => "issue.create",
            Self::IssueUpdate => "issue.update",
            Self::CommentCreate => "comment.create",
        }
    }

    /// Whether a rewrite may run on it, as its write type declares.
    pub fn rewritable(self) -> bool {
        protocol::rewrite(self).is_some()
    }

    /// The operation named `name` in a hook's `on`, if this version knows it.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|op| op.name() == name)
    }
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Whether a hook only accepts or refuses a write, or may also replace it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Check,
    Rewrite,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Rewrite => "rewrite",
        }
    }
}

/// Where a hook was declared.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Origin {
    /// The user's own config: trusted without asking.
    Global,
    /// A project config, which needs `linear hook trust`. `checkout` is the
    /// repository root, or the config file's directory outside a repository.
    Project { config: PathBuf, checkout: PathBuf },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hook {
    pub id: String,
    /// Sorted, without duplicates, never empty.
    pub on: Vec<Op>,
    pub phase: Phase,
    /// Absolute and lexically normalized.
    pub program: PathBuf,
    pub origin: Origin,
}

impl Hook {
    /// The operations, as in `issue.create, issue.update`.
    pub fn ops(&self) -> String {
        self.on
            .iter()
            .map(|op| op.name())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// A write that has passed its hooks, ready to send. Only this module
/// makes one, so a sender that takes it cannot skip them.
#[derive(Debug)]
pub struct Prepared<V>(V);

impl<V> Prepared<V> {
    pub fn into_inner(self) -> V {
        self.0
    }
}

/// The pre-write hook list `skill show` appends to the guide: one line per
/// hook with its trust state, one per hook that cannot run, and the notes
/// about operations this version does not know; nothing when no hooks are
/// configured. A hook whose state cannot be read is marked, not fatal.
pub fn guide_section(config: &config::HookConfig, store: Option<&trust::Store>) -> String {
    if config.hooks.is_empty() && config.problems.is_empty() && config.notes.is_empty() {
        return String::new();
    }
    let mut section = "## Pre-write hooks\n\n".to_owned();
    for hook in &config.hooks {
        let origin = match &hook.origin {
            Origin::Global => "global".to_owned(),
            Origin::Project { .. } => match trust::status(hook, store) {
                Ok(trust::Status::Trusted) => "project, trusted".to_owned(),
                Ok(trust::Status::Declined) => "project, declined".to_owned(),
                Ok(trust::Status::NeedsTrust) => "project, needs trust".to_owned(),
                Err(error) => format!(
                    "project, unavailable: {}; see `linear hook trust {}`",
                    code_span(&config::escaped(&error.to_string())),
                    hook.id
                ),
            },
        };
        let ops = hook.ops();
        section.push_str(&format!(
            "- {}: {} {ops} ({origin})\n",
            hook.id,
            hook.phase.name()
        ));
    }
    // Problems and notes quote the config file: each is one line, set as
    // code so that nothing in it reads as Markdown.
    for problem in &config.problems {
        let id = problem
            .id
            .as_deref()
            .map_or_else(String::new, |id| match config::key(id) {
                key if key == id => format!("{id}: "),
                key => format!("{}: ", code_span(&key)),
            });
        section.push_str(&format!(
            "- {id}unavailable: {}; see `linear config check`\n",
            code_span(&problem.message)
        ));
    }
    if !config.notes.is_empty() {
        section.push('\n');
        for note in &config.notes {
            section.push_str(&format!("Note: {}.\n", code_span(note)));
        }
    }
    section
}

/// `text`, one line already, as a Markdown code span: fenced by one more
/// backtick than its longest run of them, and padded when it starts or ends
/// with one.
fn code_span(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`')
        || text.ends_with('`')
        || text.starts_with(' ') && text.ends_with(' ')
    {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}
