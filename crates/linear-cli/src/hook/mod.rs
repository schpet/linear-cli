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

pub use protocol::{Covered, FileUploadInput, schema};
pub use run::{Approval, Batch, Pending, preflight, prepare};

/// A write a hook can be declared `on`: one per kind of change `linear`
/// sends to Linear, named `<entity>.<change>` after the CLI's noun for what
/// changes.
///
/// The declaration order is the order of a hook's `on`, which its trust
/// digest hashes: `issue.create`, `issue.update` and `comment.create` keep
/// their relative order.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Op {
    #[serde(rename = "issue.create")]
    IssueCreate,
    #[serde(rename = "issue.update")]
    IssueUpdate,
    #[serde(rename = "issue.archive")]
    IssueArchive,
    #[serde(rename = "issue.unarchive")]
    IssueUnarchive,
    #[serde(rename = "issue.delete")]
    IssueDelete,
    #[serde(rename = "comment.create")]
    CommentCreate,
    #[serde(rename = "comment.update")]
    CommentUpdate,
    #[serde(rename = "comment.delete")]
    CommentDelete,
    #[serde(rename = "comment.resolve")]
    CommentResolve,
    #[serde(rename = "comment.unresolve")]
    CommentUnresolve,
    #[serde(rename = "issue-relation.create")]
    IssueRelationCreate,
    #[serde(rename = "issue-relation.delete")]
    IssueRelationDelete,
    #[serde(rename = "attachment.create")]
    AttachmentCreate,
    #[serde(rename = "attachment.link")]
    AttachmentLink,
    #[serde(rename = "file.upload")]
    FileUpload,
    #[serde(rename = "document.create")]
    DocumentCreate,
    #[serde(rename = "document.update")]
    DocumentUpdate,
    #[serde(rename = "document.delete")]
    DocumentDelete,
    #[serde(rename = "project.create")]
    ProjectCreate,
    #[serde(rename = "project.update")]
    ProjectUpdate,
    #[serde(rename = "project.delete")]
    ProjectDelete,
    #[serde(rename = "project-update.create")]
    ProjectUpdateCreate,
    #[serde(rename = "project-update.update")]
    ProjectUpdateUpdate,
    #[serde(rename = "milestone.create")]
    MilestoneCreate,
    #[serde(rename = "milestone.update")]
    MilestoneUpdate,
    #[serde(rename = "milestone.delete")]
    MilestoneDelete,
    #[serde(rename = "initiative.create")]
    InitiativeCreate,
    #[serde(rename = "initiative.update")]
    InitiativeUpdate,
    #[serde(rename = "initiative.archive")]
    InitiativeArchive,
    #[serde(rename = "initiative.unarchive")]
    InitiativeUnarchive,
    #[serde(rename = "initiative.delete")]
    InitiativeDelete,
    #[serde(rename = "initiative-project.create")]
    InitiativeProjectCreate,
    #[serde(rename = "initiative-project.delete")]
    InitiativeProjectDelete,
    #[serde(rename = "initiative-update.create")]
    InitiativeUpdateCreate,
    #[serde(rename = "initiative-update.update")]
    InitiativeUpdateUpdate,
    #[serde(rename = "label.create")]
    LabelCreate,
    #[serde(rename = "label.delete")]
    LabelDelete,
    #[serde(rename = "team.create")]
    TeamCreate,
    #[serde(rename = "team.delete")]
    TeamDelete,
}

impl Op {
    pub const ALL: [Self; 39] = [
        Self::IssueCreate,
        Self::IssueUpdate,
        Self::IssueArchive,
        Self::IssueUnarchive,
        Self::IssueDelete,
        Self::CommentCreate,
        Self::CommentUpdate,
        Self::CommentDelete,
        Self::CommentResolve,
        Self::CommentUnresolve,
        Self::IssueRelationCreate,
        Self::IssueRelationDelete,
        Self::AttachmentCreate,
        Self::AttachmentLink,
        Self::FileUpload,
        Self::DocumentCreate,
        Self::DocumentUpdate,
        Self::DocumentDelete,
        Self::ProjectCreate,
        Self::ProjectUpdate,
        Self::ProjectDelete,
        Self::ProjectUpdateCreate,
        Self::ProjectUpdateUpdate,
        Self::MilestoneCreate,
        Self::MilestoneUpdate,
        Self::MilestoneDelete,
        Self::InitiativeCreate,
        Self::InitiativeUpdate,
        Self::InitiativeArchive,
        Self::InitiativeUnarchive,
        Self::InitiativeDelete,
        Self::InitiativeProjectCreate,
        Self::InitiativeProjectDelete,
        Self::InitiativeUpdateCreate,
        Self::InitiativeUpdateUpdate,
        Self::LabelCreate,
        Self::LabelDelete,
        Self::TeamCreate,
        Self::TeamDelete,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::IssueCreate => "issue.create",
            Self::IssueUpdate => "issue.update",
            Self::IssueArchive => "issue.archive",
            Self::IssueUnarchive => "issue.unarchive",
            Self::IssueDelete => "issue.delete",
            Self::CommentCreate => "comment.create",
            Self::CommentUpdate => "comment.update",
            Self::CommentDelete => "comment.delete",
            Self::CommentResolve => "comment.resolve",
            Self::CommentUnresolve => "comment.unresolve",
            Self::IssueRelationCreate => "issue-relation.create",
            Self::IssueRelationDelete => "issue-relation.delete",
            Self::AttachmentCreate => "attachment.create",
            Self::AttachmentLink => "attachment.link",
            Self::FileUpload => "file.upload",
            Self::DocumentCreate => "document.create",
            Self::DocumentUpdate => "document.update",
            Self::DocumentDelete => "document.delete",
            Self::ProjectCreate => "project.create",
            Self::ProjectUpdate => "project.update",
            Self::ProjectDelete => "project.delete",
            Self::ProjectUpdateCreate => "project-update.create",
            Self::ProjectUpdateUpdate => "project-update.update",
            Self::MilestoneCreate => "milestone.create",
            Self::MilestoneUpdate => "milestone.update",
            Self::MilestoneDelete => "milestone.delete",
            Self::InitiativeCreate => "initiative.create",
            Self::InitiativeUpdate => "initiative.update",
            Self::InitiativeArchive => "initiative.archive",
            Self::InitiativeUnarchive => "initiative.unarchive",
            Self::InitiativeDelete => "initiative.delete",
            Self::InitiativeProjectCreate => "initiative-project.create",
            Self::InitiativeProjectDelete => "initiative-project.delete",
            Self::InitiativeUpdateCreate => "initiative-update.create",
            Self::InitiativeUpdateUpdate => "initiative-update.update",
            Self::LabelCreate => "label.create",
            Self::LabelDelete => "label.delete",
            Self::TeamCreate => "team.create",
            Self::TeamDelete => "team.delete",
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

/// A write that has passed its hooks, ready to send: what
/// [`crate::client::LinearClient::mutate`] takes. Only this module makes
/// one, once every write of the command passed, so a write cannot skip its
/// hooks or be sent by `--dry-run`.
pub struct Prepared<M: Covered>(M::Variables);

impl<M: Covered> Prepared<M> {
    pub fn into_inner(self) -> M::Variables {
        self.0
    }

    pub fn variables(&self) -> &M::Variables {
        &self.0
    }
}

impl<M: Covered> std::fmt::Debug for Prepared<M>
where
    M::Variables: std::fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Prepared").field(&self.0).finish()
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
