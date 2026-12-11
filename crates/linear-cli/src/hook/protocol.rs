//! What a pre-write hook reads on stdin, and its JSON Schema, derived from
//! the same types so the two cannot disagree.
//!
//! Every mutation a command sends is bound to its [`Op`] here, by a
//! [`Covered`] implementation on the mutation itself: what a hook reads of
//! it, and what a rewrite of it may print.
use schemars::generate::SchemaSettings;
use schemars::transform::RecursiveTransform;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::commands::text_input;
use crate::graphql::edit::Edit;
use crate::graphql::operations::comment::{
    AddComment, AddCommentVariables, CommentCreateInput, CommentUpdateInput, DeleteComment,
    DeleteCommentVariables, GetCommentVariables, ResolveComment, ResolveCommentVariables,
    UnresolveComment, UpdateComment, UpdateCommentVariables,
};
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::document::{
    CreateDocument, CreateDocumentVariables, DeleteDocument, DocumentCreateInput,
    DocumentUpdateInput, UpdateDocument, UpdateDocumentVariables,
};
use crate::graphql::operations::initiative::{
    AddProjectToInitiative, AddVariables, ArchiveInitiative, CreateInitiative,
    CreateInitiativeVariables, DeleteInitiative, InitiativeCreateInput,
    InitiativeToProjectCreateInput, InitiativeUpdateInput, RemoveProjectFromInitiative,
    UnarchiveInitiative, UnarchiveVariables, UpdateInitiative, UpdateVariables,
};
use crate::graphql::operations::issue::{
    ArchiveIssue, AttachmentLinkURL, CreateIssue, CreateIssueRelation, CreateIssueVariables,
    CreateVariables, DeleteIssue, DeleteIssueRelation, DeleteVariables, IssueCreateInput,
    IssueUpdateInput, LinkVariables, RelationInput, UnarchiveIssue, UpdateIssue, UpdateIssueState,
    UpdateIssueVariables,
};
use crate::graphql::operations::label::{
    CreateIssueLabel, CreateIssueLabelVariables, DeleteIssueLabel, IssueLabelCreateInput,
};
use crate::graphql::operations::milestone::{
    CreateProjectMilestone, CreateProjectMilestoneVariables, DeleteProjectMilestone,
    DeleteProjectMilestoneVariables, ProjectMilestoneCreateInput, ProjectMilestoneUpdateInput,
    UpdateProjectMilestone, UpdateProjectMilestoneVariables,
};
use crate::graphql::operations::project::{
    CreateProject, CreateProjectVariables, DeleteProject, DeleteProjectVariables,
    ProjectCreateInput, ProjectUpdateInput, UpdateProject, UpdateProjectVariables,
};
use crate::graphql::operations::status_update::{
    CreateInitiativeUpdate, CreateProjectUpdate, InitiativeEditInput, InitiativeEditVariables,
    InitiativeInput, InitiativeVariables, ProjectEditInput, ProjectEditVariables, ProjectInput,
    ProjectVariables, UpdateInitiativeUpdate, UpdateProjectUpdate,
};
use crate::graphql::operations::team::{
    CreateTeam, CreateTeamVariables, DeleteTeam, MoveIssueToTeam, TeamCreateInput,
};
use crate::graphql::operations::upload::{
    AttachmentCreate, AttachmentCreateVariables, FileUpload, FileUploadVariables,
};

/// The envelope's `v`.
const PROTOCOL_VERSION: u8 = 1;

/// A mutation hooks run on, bound to its [`Op`], to what a hook reads of it
/// and to what a rewrite of it prints. Several mutations may share an
/// operation, such as the issue updates of `issue update`, `issue start` and
/// `team delete --move-issues`; they then share its variables and rewrite.
pub trait Covered: Sized {
    const OP: Op;
    /// What the mutation sends.
    type Variables: Clone;
    /// What a rewrite of this write prints, or [`CheckOnly`].
    type Rewrite: Rewrite<Self::Variables>;

    /// What a hook reads of `variables`, under `workspace`.
    fn write(variables: &Self::Variables, workspace: Option<String>) -> Write;
}

/// Binds `$mutation` to `$op`: its variables, its rewrite, and the `id` and
/// `input` a hook reads of them.
macro_rules! covered {
    ($mutation:ty => $op:ident, $variables:ty, $rewrite:ty, |$v:ident, $workspace:ident| $write:expr) => {
        impl Covered for $mutation {
            const OP: Op = Op::$op;
            type Variables = $variables;
            type Rewrite = $rewrite;

            fn write($v: &$variables, $workspace: Option<String>) -> Write {
                $write
            }
        }
    };
}

/// An write that only names its target, under `id`, has an empty `input`.
macro_rules! covered_by_id {
    ($mutation:ty => $op:ident, $variables:ty) => {
        covered!($mutation => $op, $variables, CheckOnly, |v, workspace| Write::$op {
            workspace,
            id: v.id.clone(),
            input: NoInput {},
        });
    };
}

covered!(CreateIssue => IssueCreate, CreateIssueVariables, IssueCreateRewrite, |v, workspace| {
    Write::IssueCreate { workspace, input: v.input.clone() }
});
covered!(UpdateIssue => IssueUpdate, UpdateIssueVariables, IssueUpdateRewrite, |v, workspace| {
    Write::IssueUpdate { workspace, id: v.id.clone(), input: v.input.clone() }
});
covered!(UpdateIssueState => IssueUpdate, UpdateIssueVariables, IssueUpdateRewrite, |v, workspace| {
    Write::IssueUpdate { workspace, id: v.id.clone(), input: v.input.clone() }
});
covered!(MoveIssueToTeam => IssueUpdate, UpdateIssueVariables, IssueUpdateRewrite, |v, workspace| {
    Write::IssueUpdate { workspace, id: v.id.clone(), input: v.input.clone() }
});
covered_by_id!(ArchiveIssue => IssueArchive, IdVariables);
covered_by_id!(UnarchiveIssue => IssueUnarchive, IdVariables);
covered_by_id!(DeleteIssue => IssueDelete, IdVariables);
covered!(AddComment => CommentCreate, AddCommentVariables, CommentRewrite, |v, workspace| {
    Write::CommentCreate { workspace, input: v.input.clone() }
});
covered!(UpdateComment => CommentUpdate, UpdateCommentVariables, CommentUpdateRewrite, |v, workspace| {
    Write::CommentUpdate { workspace, id: v.id.clone(), input: v.input.clone() }
});
covered_by_id!(DeleteComment => CommentDelete, DeleteCommentVariables);
covered!(ResolveComment => CommentResolve, ResolveCommentVariables, CheckOnly, |v, workspace| {
    Write::CommentResolve {
        workspace,
        id: v.id.clone(),
        input: ResolveInput { resolving_comment_id: v.resolving_comment_id.clone() },
    }
});
covered_by_id!(UnresolveComment => CommentUnresolve, GetCommentVariables);
covered!(CreateIssueRelation => IssueRelationCreate, CreateVariables, CheckOnly, |v, workspace| {
    Write::IssueRelationCreate { workspace, input: v.input.clone() }
});
covered_by_id!(DeleteIssueRelation => IssueRelationDelete, DeleteVariables);
covered!(AttachmentCreate => AttachmentCreate, AttachmentCreateVariables, CheckOnly, |v, workspace| {
    Write::AttachmentCreate {
        workspace,
        input: AttachmentProposal {
            issue_id: v.input.issue_id.clone(),
            title: v.input.title.clone(),
            url: Some(v.input.url.clone()),
            url_from_upload: None,
            comment_body: v.input.comment_body.clone(),
        },
    }
});
covered!(AttachmentLinkURL => AttachmentLink, LinkVariables, CheckOnly, |v, workspace| {
    Write::AttachmentLink {
        workspace,
        input: AttachmentLinkInput {
            issue_id: v.issue_id.clone(),
            url: v.url.clone(),
            title: v.title.clone(),
        },
    }
});
covered!(FileUpload => FileUpload, FileUploadVariables, CheckOnly, |v, workspace| {
    Write::FileUpload { workspace, input: FileUploadInput::from(v) }
});
covered!(CreateDocument => DocumentCreate, CreateDocumentVariables, DocumentCreateRewrite, |v, workspace| {
    Write::DocumentCreate { workspace, input: v.input.clone() }
});
covered!(UpdateDocument => DocumentUpdate, UpdateDocumentVariables, DocumentUpdateRewrite, |v, workspace| {
    Write::DocumentUpdate { workspace, id: v.id.clone(), input: v.input.clone() }
});
covered_by_id!(DeleteDocument => DocumentDelete, IdVariables);
covered!(CreateProject => ProjectCreate, CreateProjectVariables, ProjectCreateRewrite, |v, workspace| {
    Write::ProjectCreate { workspace, input: v.input.clone() }
});
covered!(UpdateProject => ProjectUpdate, UpdateProjectVariables, ProjectUpdateRewrite, |v, workspace| {
    Write::ProjectUpdate { workspace, id: v.id.clone(), input: v.input.clone() }
});
covered_by_id!(DeleteProject => ProjectDelete, DeleteProjectVariables);
covered!(CreateProjectUpdate => ProjectUpdateCreate, ProjectVariables, ProjectUpdateCreateRewrite, |v, workspace| {
    Write::ProjectUpdateCreate { workspace, input: v.input.clone() }
});
covered!(UpdateProjectUpdate => ProjectUpdateUpdate, ProjectEditVariables, ProjectUpdateUpdateRewrite, |v, workspace| {
    Write::ProjectUpdateUpdate { workspace, id: v.id.clone(), input: v.input.clone() }
});
covered!(CreateProjectMilestone => MilestoneCreate, CreateProjectMilestoneVariables, MilestoneCreateRewrite, |v, workspace| {
    Write::MilestoneCreate { workspace, input: v.input.clone() }
});
covered!(UpdateProjectMilestone => MilestoneUpdate, UpdateProjectMilestoneVariables, MilestoneUpdateRewrite, |v, workspace| {
    Write::MilestoneUpdate { workspace, id: v.id.clone(), input: v.input.clone() }
});
covered_by_id!(DeleteProjectMilestone => MilestoneDelete, DeleteProjectMilestoneVariables);
covered!(CreateInitiative => InitiativeCreate, CreateInitiativeVariables, CheckOnly, |v, workspace| {
    Write::InitiativeCreate { workspace, input: v.input.clone() }
});
covered!(UpdateInitiative => InitiativeUpdate, UpdateVariables, CheckOnly, |v, workspace| {
    Write::InitiativeUpdate { workspace, id: v.id.clone(), input: v.input.clone() }
});
covered_by_id!(ArchiveInitiative => InitiativeArchive, IdVariables);
covered_by_id!(UnarchiveInitiative => InitiativeUnarchive, UnarchiveVariables);
covered_by_id!(DeleteInitiative => InitiativeDelete, IdVariables);
covered!(AddProjectToInitiative => InitiativeProjectCreate, AddVariables, CheckOnly, |v, workspace| {
    Write::InitiativeProjectCreate { workspace, input: v.input.clone() }
});
covered_by_id!(RemoveProjectFromInitiative => InitiativeProjectDelete, IdVariables);
covered!(CreateInitiativeUpdate => InitiativeUpdateCreate, InitiativeVariables, InitiativeUpdateCreateRewrite, |v, workspace| {
    Write::InitiativeUpdateCreate { workspace, input: v.input.clone() }
});
covered!(UpdateInitiativeUpdate => InitiativeUpdateUpdate, InitiativeEditVariables, InitiativeUpdateUpdateRewrite, |v, workspace| {
    Write::InitiativeUpdateUpdate { workspace, id: v.id.clone(), input: v.input.clone() }
});
covered!(CreateIssueLabel => LabelCreate, CreateIssueLabelVariables, CheckOnly, |v, workspace| {
    Write::LabelCreate { workspace, input: v.input.clone() }
});
covered_by_id!(DeleteIssueLabel => LabelDelete, IdVariables);
covered!(CreateTeam => TeamCreate, CreateTeamVariables, CheckOnly, |v, workspace| {
    Write::TeamCreate { workspace, input: v.input.clone() }
});
covered_by_id!(DeleteTeam => TeamDelete, IdVariables);

/// `{"v":1,"op":…,"workspace":…}`, then `id` when the write acts on
/// something that exists, then `input`. The CLI owns these names and their
/// meanings; they are not the mutation's GraphQL variables, so a later
/// operation with a different mutation still fits them.
#[derive(Serialize, JsonSchema)]
#[schemars(
    title = "linear hook input",
    description = "The write a command proposes, which a pre-write hook reads on stdin: one per mutation the command sends. Each operation's description names what a rewrite of it prints, under `$defs`, or says it can only be checked; a rewrite prints nothing to leave the write unchanged."
)]
pub struct Envelope {
    #[schemars(schema_with = "protocol_version")]
    v: u8,
    #[serde(flatten)]
    write: Write,
}

impl Envelope {
    pub fn new(write: Write) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            write,
        }
    }
}

fn protocol_version(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "const": PROTOCOL_VERSION, "description": "The protocol version" })
}

/// The operations, under `op`, with what each writes: `workspace` first,
/// then `id` for a write on something that exists, then `input`. Doc
/// comments here become schema descriptions. Each operation is declared
/// here once: its [`Op`], its name and its place in [`Op::ALL`] come from
/// the same row.
macro_rules! writes {
    ($(
        $(#[doc = $doc:literal])+
        $variant:ident = $name:literal { $( #[doc = $field_doc:literal] $field:ident : $type:ty ),* $(,)? }
    )*) => {
        /// A write a hook can be declared `on`: one per kind of change
        /// `linear` sends to Linear, named `<entity>.<change>` after the
        /// CLI's noun for what changes.
        ///
        /// The declaration order is the order of a hook's `on`, which its
        /// trust digest hashes: `issue.create`, `issue.update` and
        /// `comment.create` keep their relative order.
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub enum Op {
            $( $variant, )*
        }

        impl Op {
            /// Every operation, in declaration order.
            pub const ALL: [Self; [$($name),*].len()] = [$( Self::$variant, )*];

            /// The name a hook's `on` and a write's `op` use.
            pub fn name(self) -> &'static str {
                match self {
                    $( Self::$variant => $name, )*
                }
            }
        }

        #[derive(Serialize, JsonSchema)]
        #[serde(tag = "op")]
        pub enum Write {
            $(
                $(#[doc = $doc])+
                #[serde(rename = $name)]
                $variant {
                    /// The workspace the command logs in with, or null when it uses an API key directly
                    workspace: Option<String>,
                    $( #[doc = $field_doc] $field: $type, )*
                },
            )*
        }

        impl Write {
            /// The operation this write is.
            pub fn op(&self) -> Op {
                match self {
                    $( Self::$variant { .. } => Op::$variant, )*
                }
            }
        }
    };
}

writes! {
    /// Rewrite: `#/$defs/IssueCreateRewrite`.
    IssueCreate = "issue.create" {
        /// The issue to create
        input: IssueCreateInput,
    }
    /// Rewrite: `#/$defs/IssueUpdateRewrite`.
    IssueUpdate = "issue.update" {
        /// The issue being updated, as an identifier like ENG-123
        id: String,
        /// The fields to change
        input: IssueUpdateInput,
    }
    /// Check only.
    IssueArchive = "issue.archive" {
        /// The issue to archive, as an identifier like ENG-123
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Check only. Linear also restores an issue from the trash this way.
    IssueUnarchive = "issue.unarchive" {
        /// The issue to unarchive, as an identifier like ENG-123
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Check only.
    IssueDelete = "issue.delete" {
        /// The issue to delete, as an identifier like ENG-123
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Rewrite: `#/$defs/CommentRewrite`. Also the comment `issue attach --comment` adds with its attachment.
    CommentCreate = "comment.create" {
        /// The comment to add
        input: CommentCreateInput,
    }
    /// Rewrite: `#/$defs/CommentUpdateRewrite`.
    CommentUpdate = "comment.update" {
        /// The comment's UUID
        id: String,
        /// The new text
        input: CommentUpdateInput,
    }
    /// Check only.
    CommentDelete = "comment.delete" {
        /// The comment's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Check only.
    CommentResolve = "comment.resolve" {
        /// The UUID of the thread's top-level comment
        id: String,
        /// The reply that resolves it, if any
        input: ResolveInput,
    }
    /// Check only.
    CommentUnresolve = "comment.unresolve" {
        /// The UUID of the thread's top-level comment
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Check only.
    IssueRelationCreate = "issue-relation.create" {
        /// The relation to add
        input: RelationInput,
    }
    /// Check only.
    IssueRelationDelete = "issue-relation.delete" {
        /// The relation's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Check only. A comment the attachment carries is also a `comment.create`, which rewrites it.
    AttachmentCreate = "attachment.create" {
        /// The attachment to add to an issue's sidebar
        input: AttachmentProposal,
    }
    /// Check only.
    AttachmentLink = "attachment.link" {
        /// The link to add to an issue's sidebar
        input: AttachmentLinkInput,
    }
    /// Check only. The file is sent once every write of the command passed.
    FileUpload = "file.upload" {
        /// The file to upload
        input: FileUploadInput,
    }
    /// Rewrite: `#/$defs/DocumentCreateRewrite`.
    DocumentCreate = "document.create" {
        /// The document to create
        input: DocumentCreateInput,
    }
    /// Rewrite: `#/$defs/DocumentUpdateRewrite`.
    DocumentUpdate = "document.update" {
        /// The document's UUID
        id: String,
        /// The fields to change
        input: DocumentUpdateInput,
    }
    /// Check only.
    DocumentDelete = "document.delete" {
        /// The document's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Rewrite: `#/$defs/ProjectCreateRewrite`.
    ProjectCreate = "project.create" {
        /// The project to create
        input: ProjectCreateInput,
    }
    /// Rewrite: `#/$defs/ProjectUpdateRewrite`.
    ProjectUpdate = "project.update" {
        /// The project's UUID
        id: String,
        /// The fields to change
        input: ProjectUpdateInput,
    }
    /// Check only.
    ProjectDelete = "project.delete" {
        /// The project's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Rewrite: `#/$defs/ProjectUpdateCreateRewrite`.
    ProjectUpdateCreate = "project-update.create" {
        /// The status update to post
        input: ProjectInput,
    }
    /// Rewrite: `#/$defs/ProjectUpdateUpdateRewrite`.
    ProjectUpdateUpdate = "project-update.update" {
        /// The status update's UUID
        id: String,
        /// The fields to change
        input: ProjectEditInput,
    }
    /// Rewrite: `#/$defs/MilestoneCreateRewrite`.
    MilestoneCreate = "milestone.create" {
        /// The milestone to create
        input: ProjectMilestoneCreateInput,
    }
    /// Rewrite: `#/$defs/MilestoneUpdateRewrite`.
    MilestoneUpdate = "milestone.update" {
        /// The milestone's UUID
        id: String,
        /// The fields to change
        input: ProjectMilestoneUpdateInput,
    }
    /// Check only.
    MilestoneDelete = "milestone.delete" {
        /// The milestone's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Check only.
    InitiativeCreate = "initiative.create" {
        /// The initiative to create
        input: InitiativeCreateInput,
    }
    /// Check only.
    InitiativeUpdate = "initiative.update" {
        /// The initiative's UUID
        id: String,
        /// The fields to change
        input: InitiativeUpdateInput,
    }
    /// Check only.
    InitiativeArchive = "initiative.archive" {
        /// The initiative's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Check only.
    InitiativeUnarchive = "initiative.unarchive" {
        /// The initiative's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Check only.
    InitiativeDelete = "initiative.delete" {
        /// The initiative's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Check only.
    InitiativeProjectCreate = "initiative-project.create" {
        /// The link to add
        input: InitiativeToProjectCreateInput,
    }
    /// Check only.
    InitiativeProjectDelete = "initiative-project.delete" {
        /// The link's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Rewrite: `#/$defs/InitiativeUpdateCreateRewrite`.
    InitiativeUpdateCreate = "initiative-update.create" {
        /// The status update to post
        input: InitiativeInput,
    }
    /// Rewrite: `#/$defs/InitiativeUpdateUpdateRewrite`.
    InitiativeUpdateUpdate = "initiative-update.update" {
        /// The status update's UUID
        id: String,
        /// The fields to change
        input: InitiativeEditInput,
    }
    /// Check only.
    LabelCreate = "label.create" {
        /// The label to create
        input: IssueLabelCreateInput,
    }
    /// Check only.
    LabelDelete = "label.delete" {
        /// The label's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Check only.
    TeamCreate = "team.create" {
        /// The team to create
        input: TeamCreateInput,
    }
    /// Check only.
    TeamDelete = "team.delete" {
        /// The team's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
}

/// The `input` of a write that only names its target.
#[derive(Serialize, JsonSchema)]
#[schemars(description = "Empty: the write names its target under `id`.")]
pub struct NoInput {}

/// The reply that resolves a thread, if the command names one.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResolveInput {
    /// The UUID of the reply that resolves the thread
    #[serde(skip_serializing_if = "Option::is_none")]
    resolving_comment_id: Option<String>,
}

/// An attachment for an issue's sidebar.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    description = "The attachment the command proposes. Its URL is either `url`, or the asset URL Linear gives the file in `urlFromUpload` once it is uploaded. `issueId` is a Linear UUID."
)]
pub struct AttachmentProposal {
    pub issue_id: String,
    pub title: String,
    /// The URL, when the command knows it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The upload whose asset URL the attachment gets: the `file.upload` of the same command with these fields
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url_from_upload: Option<FileUploadInput>,
    /// The Markdown of the comment Linear adds with the attachment
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_body: Option<String>,
}

/// A link for an issue's sidebar.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "The link the command proposes. `issueId` is a Linear UUID.")]
pub struct AttachmentLinkInput {
    issue_id: String,
    url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

/// A file to upload: what Linear is told before the bytes are sent.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    description = "The file the command proposes to upload: its name, MIME type and size in bytes, and whether its URL works without signing in. The bytes are not part of the write."
)]
pub struct FileUploadInput {
    pub filename: String,
    pub content_type: String,
    pub size: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub make_public: Option<bool>,
}

impl From<&FileUploadVariables> for FileUploadInput {
    fn from(variables: &FileUploadVariables) -> Self {
        Self {
            filename: variables.filename.clone(),
            content_type: variables.content_type.clone(),
            size: variables.size,
            make_public: variables.make_public,
        }
    }
}

/// What a rewrite of `V` prints: a closed object naming only the input
/// field it replaces, under its name in `input`. The field a rewrite can
/// name is the one Linear documents as Markdown, when the command sends it;
/// titles, names, references and the target never are. Decoded straight
/// from the program's output, so an unknown or repeated key is an error.
pub trait Rewrite<V>: DeserializeOwned {
    /// Its name under `$defs`, or `None` when `V` can only be checked.
    const NAME: Option<&'static str>;

    /// Its closed JSON Schema. Only called when [`Self::NAME`] is set.
    fn schema() -> serde_json::Value;

    /// `write` with this output's fields in place of its own, or why they
    /// cannot replace them, completing "Hook <id> …".
    fn apply(self, write: &V) -> Result<V, String>;
}

/// The rewrite of a write that can only be checked: nothing decodes to it.
#[derive(Deserialize)]
pub enum CheckOnly {}

impl<V> Rewrite<V> for CheckOnly {
    const NAME: Option<&'static str> = None;

    fn schema() -> serde_json::Value {
        unreachable!("a write that can only be checked has no rewrite schema")
    }

    fn apply(self, _: &V) -> Result<V, String> {
        match self {}
    }
}

/// The Markdown field of a write a rewrite may replace.
pub trait Markdown: Clone {
    /// The operation, for messages.
    const OP: Op;
    /// The field's name in `input`.
    const FIELD: &'static str;
    /// The text the write sends in the field, or `None` when it sends none
    /// or clears it.
    fn markdown(&self) -> Option<&str>;
    /// The write with `text` in the field it sends.
    fn with_markdown(&self, text: String) -> Self;
}

/// `write` with `printed` in place of its Markdown: only a field the write
/// sends is replaced, since an omitted one is Linear's to fill or keep, and
/// the text is normalized like `--*-file` text.
fn replace_markdown<V: Markdown>(write: &V, printed: &str) -> Result<V, String> {
    let field = V::FIELD;
    if write.markdown().is_none() {
        return Err(format!(
            "printed `{field}`, but this {} sends none; print nothing when `input.{field}` is absent",
            V::OP
        ));
    }
    let text = text_input::normalize(printed);
    // Blank as the schema's pattern sees it: ECMAScript's `\s` also matches
    // U+FEFF, which Rust's whitespace does not.
    if text.chars().all(|c| c.is_whitespace() || c == '\u{feff}') {
        return Err(format!("left `{field}` blank"));
    }
    Ok(write.with_markdown(text))
}

/// Binds `$variables`' Markdown field: `$get` reads it, `$set` replaces it.
macro_rules! markdown {
    ($variables:ty, $op:ident, $field:literal, |$v:ident| $get:expr, |$w:ident, $text:ident| $set:expr) => {
        impl Markdown for $variables {
            const OP: Op = Op::$op;
            const FIELD: &'static str = $field;

            fn markdown(&self) -> Option<&str> {
                let $v = self;
                $get
            }

            fn with_markdown(&self, $text: String) -> Self {
                let mut $w = self.clone();
                $set;
                $w
            }
        }
    };
}

fn set_text(edit: &Edit<String>) -> Option<&str> {
    match edit {
        Edit::Set(text) => Some(text),
        Edit::Unchanged | Edit::Clear => None,
    }
}

markdown!(
    CreateIssueVariables,
    IssueCreate,
    "description",
    |v| set_text(&v.input.description),
    |w, text| w.input.description = Edit::Set(text)
);
markdown!(
    UpdateIssueVariables,
    IssueUpdate,
    "description",
    |v| set_text(&v.input.description),
    |w, text| w.input.description = Edit::Set(text)
);
markdown!(
    AddCommentVariables,
    CommentCreate,
    "body",
    |v| Some(&v.input.body),
    |w, text| w.input.body = text
);
markdown!(
    UpdateCommentVariables,
    CommentUpdate,
    "body",
    |v| Some(&v.input.body),
    |w, text| w.input.body = text
);
markdown!(
    CreateDocumentVariables,
    DocumentCreate,
    "content",
    |v| v.input.content.as_deref(),
    |w, text| w.input.content = Some(text)
);
markdown!(
    UpdateDocumentVariables,
    DocumentUpdate,
    "content",
    |v| v.input.content.as_deref(),
    |w, text| w.input.content = Some(text)
);
markdown!(
    CreateProjectVariables,
    ProjectCreate,
    "content",
    |v| v.input.content.as_deref(),
    |w, text| w.input.content = Some(text)
);
markdown!(
    UpdateProjectVariables,
    ProjectUpdate,
    "content",
    |v| set_text(&v.input.content),
    |w, text| w.input.content = Edit::Set(text)
);
markdown!(
    ProjectVariables,
    ProjectUpdateCreate,
    "body",
    |v| v.input.body.as_deref(),
    |w, text| w.input.body = Some(text)
);
markdown!(
    ProjectEditVariables,
    ProjectUpdateUpdate,
    "body",
    |v| v.input.body.as_deref(),
    |w, text| w.input.body = Some(text)
);
markdown!(
    CreateProjectMilestoneVariables,
    MilestoneCreate,
    "description",
    |v| v.input.description.as_deref(),
    |w, text| w.input.description = Some(text)
);
markdown!(
    UpdateProjectMilestoneVariables,
    MilestoneUpdate,
    "description",
    |v| v.input.description.as_deref(),
    |w, text| w.input.description = Some(text)
);
markdown!(
    InitiativeVariables,
    InitiativeUpdateCreate,
    "body",
    |v| v.input.body.as_deref(),
    |w, text| w.input.body = Some(text)
);
markdown!(
    InitiativeEditVariables,
    InitiativeUpdateUpdate,
    "body",
    |v| v.input.body.as_deref(),
    |w, text| w.input.body = Some(text)
);

/// What a comment rewrite prints: the new body, and nothing else.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "What a rewrite of a comment prints to replace its body: the new Markdown body, without attachment links. Print nothing to leave the comment unchanged."
)]
pub struct CommentRewrite {
    /// Blank text is refused: a rewrite cannot empty a comment.
    // U+0085, which the CLI trims but ECMAScript's `\s` does not match,
    // counts as blank too.
    #[schemars(regex(pattern = r"[^\s\u0085]"))]
    pub body: String,
}

impl Rewrite<AddCommentVariables> for CommentRewrite {
    const NAME: Option<&'static str> = Some("CommentRewrite");

    fn schema() -> serde_json::Value {
        closed::<Self>()
    }

    fn apply(self, write: &AddCommentVariables) -> Result<AddCommentVariables, String> {
        replace_markdown(write, &self.body)
    }
}

/// What a rewrite of a new issue prints: the new description, and nothing
/// else.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "What a rewrite of a new issue prints to replace the description the command sends: the new Markdown description. It can only replace a description the command sets, never add one, since Linear fills an omitted description from a template. Print nothing to leave the issue unchanged."
)]
pub struct IssueCreateRewrite {
    /// Blank text is refused: a rewrite cannot empty a description.
    // U+0085, which the CLI trims but ECMAScript's `\s` does not match,
    // counts as blank too.
    #[schemars(regex(pattern = r"[^\s\u0085]"))]
    pub description: String,
}

impl Rewrite<CreateIssueVariables> for IssueCreateRewrite {
    const NAME: Option<&'static str> = Some("IssueCreateRewrite");

    fn schema() -> serde_json::Value {
        closed::<Self>()
    }

    fn apply(self, write: &CreateIssueVariables) -> Result<CreateIssueVariables, String> {
        replace_markdown(write, &self.description)
    }
}

/// What a rewrite of `$variables` prints: `{"<field>": "…"}`, closed, named
/// `$output` under `$defs`.
macro_rules! markdown_rewrite {
    ($output:ident, $variables:ty, $field:ident, $what:literal) => {
        #[doc = concat!("What a rewrite of ", $what, " prints.")]
        #[derive(Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        #[schemars(
            description = concat!(
                "What a rewrite of ", $what, " prints to replace the Markdown `",
                stringify!($field),
                "` the command sends. It can only replace text the command sends, never add or clear it. Print nothing to leave the write unchanged."
            )
        )]
        pub struct $output {
            /// Blank text is refused: a rewrite cannot empty it.
            // U+0085, which the CLI trims but ECMAScript's `\s` does not
            // match, counts as blank too.
            #[schemars(regex(pattern = r"[^\s\u0085]"))]
            pub $field: String,
        }

        impl Rewrite<$variables> for $output {
            const NAME: Option<&'static str> = Some(stringify!($output));

            fn schema() -> serde_json::Value {
                closed::<Self>()
            }

            fn apply(self, write: &$variables) -> Result<$variables, String> {
                replace_markdown(write, &self.$field)
            }
        }
    };
}

markdown_rewrite!(
    IssueUpdateRewrite,
    UpdateIssueVariables,
    description,
    "an issue update"
);
markdown_rewrite!(
    CommentUpdateRewrite,
    UpdateCommentVariables,
    body,
    "a comment edit"
);
markdown_rewrite!(
    DocumentCreateRewrite,
    CreateDocumentVariables,
    content,
    "a new document"
);
markdown_rewrite!(
    DocumentUpdateRewrite,
    UpdateDocumentVariables,
    content,
    "a document update"
);
markdown_rewrite!(
    ProjectCreateRewrite,
    CreateProjectVariables,
    content,
    "a new project"
);
markdown_rewrite!(
    ProjectUpdateRewrite,
    UpdateProjectVariables,
    content,
    "a project update"
);
markdown_rewrite!(
    ProjectUpdateCreateRewrite,
    ProjectVariables,
    body,
    "a new project status update"
);
markdown_rewrite!(
    ProjectUpdateUpdateRewrite,
    ProjectEditVariables,
    body,
    "a project status update edit"
);
markdown_rewrite!(
    MilestoneCreateRewrite,
    CreateProjectMilestoneVariables,
    description,
    "a new milestone"
);
markdown_rewrite!(
    MilestoneUpdateRewrite,
    UpdateProjectMilestoneVariables,
    description,
    "a milestone update"
);
markdown_rewrite!(
    InitiativeUpdateCreateRewrite,
    InitiativeVariables,
    body,
    "a new initiative status update"
);
markdown_rewrite!(
    InitiativeUpdateUpdateRewrite,
    InitiativeEditVariables,
    body,
    "an initiative status update edit"
);

/// What a rewrite on an operation prints: its name under `$defs` and its
/// closed schema.
pub struct RewriteOutput {
    pub name: &'static str,
    pub schema: fn() -> serde_json::Value,
}

/// What a rewrite on `op` prints, from the mutation bound to `op`; `None`
/// when `op` can only be checked. Config validation, the schema and the
/// runner all follow these bindings. An operation several mutations send is
/// looked up through one of them; a test holds the others to the same.
pub fn rewrite(op: Op) -> Option<RewriteOutput> {
    match op {
        Op::IssueCreate => bound::<CreateIssue>(op),
        Op::IssueUpdate => bound::<UpdateIssue>(op),
        Op::IssueArchive => bound::<ArchiveIssue>(op),
        Op::IssueUnarchive => bound::<UnarchiveIssue>(op),
        Op::IssueDelete => bound::<DeleteIssue>(op),
        Op::CommentCreate => bound::<AddComment>(op),
        Op::CommentUpdate => bound::<UpdateComment>(op),
        Op::CommentDelete => bound::<DeleteComment>(op),
        Op::CommentResolve => bound::<ResolveComment>(op),
        Op::CommentUnresolve => bound::<UnresolveComment>(op),
        Op::IssueRelationCreate => bound::<CreateIssueRelation>(op),
        Op::IssueRelationDelete => bound::<DeleteIssueRelation>(op),
        Op::AttachmentCreate => bound::<AttachmentCreate>(op),
        Op::AttachmentLink => bound::<AttachmentLinkURL>(op),
        Op::FileUpload => bound::<FileUpload>(op),
        Op::DocumentCreate => bound::<CreateDocument>(op),
        Op::DocumentUpdate => bound::<UpdateDocument>(op),
        Op::DocumentDelete => bound::<DeleteDocument>(op),
        Op::ProjectCreate => bound::<CreateProject>(op),
        Op::ProjectUpdate => bound::<UpdateProject>(op),
        Op::ProjectDelete => bound::<DeleteProject>(op),
        Op::ProjectUpdateCreate => bound::<CreateProjectUpdate>(op),
        Op::ProjectUpdateUpdate => bound::<UpdateProjectUpdate>(op),
        Op::MilestoneCreate => bound::<CreateProjectMilestone>(op),
        Op::MilestoneUpdate => bound::<UpdateProjectMilestone>(op),
        Op::MilestoneDelete => bound::<DeleteProjectMilestone>(op),
        Op::InitiativeCreate => bound::<CreateInitiative>(op),
        Op::InitiativeUpdate => bound::<UpdateInitiative>(op),
        Op::InitiativeArchive => bound::<ArchiveInitiative>(op),
        Op::InitiativeUnarchive => bound::<UnarchiveInitiative>(op),
        Op::InitiativeDelete => bound::<DeleteInitiative>(op),
        Op::InitiativeProjectCreate => bound::<AddProjectToInitiative>(op),
        Op::InitiativeProjectDelete => bound::<RemoveProjectFromInitiative>(op),
        Op::InitiativeUpdateCreate => bound::<CreateInitiativeUpdate>(op),
        Op::InitiativeUpdateUpdate => bound::<UpdateInitiativeUpdate>(op),
        Op::LabelCreate => bound::<CreateIssueLabel>(op),
        Op::LabelDelete => bound::<DeleteIssueLabel>(op),
        Op::TeamCreate => bound::<CreateTeam>(op),
        Op::TeamDelete => bound::<DeleteTeam>(op),
    }
}

fn bound<M: Covered>(op: Op) -> Option<RewriteOutput> {
    assert_eq!(M::OP, op, "{op} is bound to the write of {}", M::OP);
    M::Rewrite::NAME.map(|name| RewriteOutput {
        name,
        schema: M::Rewrite::schema,
    })
}

/// The JSON Schema `linear hook schema` prints: the root validates what a
/// hook reads, and a `$defs` entry per rewritable operation, such as
/// `#/$defs/CommentRewrite`, what a rewrite of it prints.
///
/// It keeps to keywords common tools handle: no `format`, which strict
/// validators reject when unknown. What a hook reads is open: no object in
/// it sets `additionalProperties: false`, so a hook that validates its stdin
/// keeps working when a later version adds a key. What a rewrite prints is
/// closed, as the CLI decodes it.
pub fn schema() -> serde_json::Value {
    let settings = SchemaSettings::draft2020_12()
        .for_serialize()
        .with_transform(RecursiveTransform(|schema: &mut Schema| {
            schema.remove("format");
            if schema.get("additionalProperties") == Some(&false.into()) {
                schema.remove("additionalProperties");
            }
        }));
    let mut generated = SchemaGenerator::new(settings)
        .into_root_schema_for::<Envelope>()
        .to_value();
    let generated = generated
        .as_object_mut()
        .expect("a root schema is an object");
    let mut take = |key: &str| {
        generated
            .shift_remove(key)
            .unwrap_or_else(|| unreachable!("the root schema has {key}"))
    };
    let shared = take("properties");
    let shared_required = take("required");
    let mut schema = serde_json::Map::new();
    // People read this file: what it is first, its definitions last.
    for key in ["$schema", "title", "description", "type", "oneOf", "$defs"] {
        schema.insert(key.to_owned(), take(key));
    }
    assert!(generated.is_empty(), "unplaced root keys: {generated:?}");
    let branches = schema
        .get_mut("oneOf")
        .and_then(serde_json::Value::as_array_mut)
        .expect("oneOf is a list");
    for branch in branches {
        prepend(branch, "properties", &shared);
        prepend(branch, "required", &shared_required);
    }
    let defs = schema
        .get_mut("$defs")
        .and_then(serde_json::Value::as_object_mut)
        .expect("$defs is an object");
    for RewriteOutput { name, schema } in Op::ALL.into_iter().filter_map(rewrite) {
        let previous = defs.insert(name.to_owned(), schema());
        assert!(previous.is_none(), "{name} is defined once");
    }
    schema.into()
}

/// The schema of what a rewrite prints, generated apart from the open stdin
/// schema so it stays closed.
fn closed<T: JsonSchema>() -> serde_json::Value {
    let mut rewrite = SchemaGenerator::new(SchemaSettings::draft2020_12())
        .into_root_schema_for::<T>()
        .to_value();
    let rewrite_object = rewrite.as_object_mut().expect("a root schema is an object");
    for key in ["$schema", "title"] {
        rewrite_object
            .shift_remove(key)
            .unwrap_or_else(|| unreachable!("the rewrite schema has {key}"));
    }
    rewrite
}

/// Puts the envelope's own `shared` entries before the branch's at `key`.
fn prepend(branch: &mut serde_json::Value, key: &str, shared: &serde_json::Value) {
    let own = branch
        .get_mut(key)
        .unwrap_or_else(|| unreachable!("a branch has {key}"));
    match (std::mem::replace(own, shared.clone()), own) {
        (serde_json::Value::Object(rest), serde_json::Value::Object(merged)) => merged.extend(rest),
        (serde_json::Value::Array(rest), serde_json::Value::Array(merged)) => merged.extend(rest),
        (rest, merged) => unreachable!("{key} cannot merge {rest} into {merged}"),
    }
}

#[cfg(test)]
mod tests;
