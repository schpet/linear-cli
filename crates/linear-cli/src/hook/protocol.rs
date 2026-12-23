//! What a pre-write hook reads on stdin, and its JSON Schema, derived from
//! the same types so the two cannot disagree.
//!
//! Every mutation a command sends is bound to its [`Op`] here, by a
//! [`Covered`] implementation on the mutation itself: what a hook reads of
//! it, and how a rewrite changes it.
use std::cell::RefCell;

use schemars::generate::SchemaSettings;
use schemars::transform::RecursiveTransform;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde::de::value::MapDeserializer;
use serde_json::{Map, Value};

use crate::graphql::operations::attachment::{
    AttachmentUpdateInput, DeleteAttachment, UpdateAttachment, UpdateAttachmentVariables,
};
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
    IssueLabelUpdateInput, UpdateIssueLabel, UpdateIssueLabelVariables,
};
use crate::graphql::operations::milestone::{
    CreateProjectMilestone, CreateProjectMilestoneVariables, DeleteProjectMilestone,
    DeleteProjectMilestoneVariables, ProjectMilestoneCreateInput, ProjectMilestoneUpdateInput,
    UpdateProjectMilestone, UpdateProjectMilestoneVariables,
};
use crate::graphql::operations::notification::{
    ArchiveNotification, NotificationUpdateInput, UnarchiveNotification, UpdateNotification,
    UpdateNotificationVariables,
};
use crate::graphql::operations::project::{
    CreateProject, CreateProjectVariables, DeleteProject, DeleteProjectVariables,
    ProjectCreateInput, ProjectUpdateInput, UpdateProject, UpdateProjectVariables,
};
use crate::graphql::operations::release_note::{
    CreateReleaseNote, CreateReleaseNoteVariables, DeleteReleaseNote, ReleaseNoteCreateInput,
    ReleaseNoteUpdateInput, UpdateReleaseNote, UpdateReleaseNoteVariables,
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
/// and to how a rewrite changes it. Several mutations may share an
/// operation, such as the issue updates of `issue update`, `issue start` and
/// `team delete --move-issues`; they then share its variables.
pub trait Covered: Sized {
    const OP: Op;
    /// What the mutation sends.
    type Variables: Clone;
    /// Replaces the `input` of the variables with one a rewrite printed, or
    /// `None` when the write can only be checked.
    const REWRITE: Option<Rewrite<Self::Variables>>;

    /// What a hook reads of `variables`, under `workspace`.
    fn write(variables: &Self::Variables, workspace: Option<String>) -> Write;
}

type Rewrite<V> = fn(&mut V, Map<String, Value>) -> Result<(), String>;

/// Binds `$mutation`, which creates or, with `id`, updates something, to
/// `$op`. A hook reads the mutation's own input, and a rewrite replaces it.
macro_rules! covered {
    ($mutation:ty => $op:ident, $variables:ty $(, $id:ident)?) => {
        impl Covered for $mutation {
            const OP: Op = Op::$op;
            type Variables = $variables;
            const REWRITE: Option<Rewrite<$variables>> = Some(|variables, input| {
                variables.input = decode(input)?;
                Ok(())
            });

            fn write(variables: &$variables, workspace: Option<String>) -> Write {
                Write::$op {
                    workspace,
                    $( $id: variables.$id.clone(), )?
                    input: variables.input.clone(),
                }
            }
        }
    };
}

/// Binds `$mutation` to `$op`, which can only be checked: it removes or
/// links things, or describes a file.
macro_rules! check_only {
    ($mutation:ty => $op:ident, $variables:ty, |$v:ident, $workspace:ident| $write:expr) => {
        impl Covered for $mutation {
            const OP: Op = Op::$op;
            type Variables = $variables;
            const REWRITE: Option<Rewrite<$variables>> = None;

            fn write($v: &$variables, $workspace: Option<String>) -> Write {
                $write
            }
        }
    };
}

/// A write that only names its target, under `id`, has an empty `input`.
macro_rules! covered_by_id {
    ($mutation:ty => $op:ident, $variables:ty) => {
        check_only!($mutation => $op, $variables, |v, workspace| Write::$op {
            workspace,
            id: v.id.clone(),
            input: NoInput {},
        });
    };
}

covered!(CreateIssue => IssueCreate, CreateIssueVariables);
covered!(UpdateIssue => IssueUpdate, UpdateIssueVariables, id);
covered!(UpdateIssueState => IssueUpdate, UpdateIssueVariables, id);
covered!(MoveIssueToTeam => IssueUpdate, UpdateIssueVariables, id);
covered_by_id!(ArchiveIssue => IssueArchive, IdVariables);
covered_by_id!(UnarchiveIssue => IssueUnarchive, IdVariables);
covered_by_id!(DeleteIssue => IssueDelete, IdVariables);
covered!(AddComment => CommentCreate, AddCommentVariables);
covered!(UpdateComment => CommentUpdate, UpdateCommentVariables, id);
covered_by_id!(DeleteComment => CommentDelete, DeleteCommentVariables);
check_only!(ResolveComment => CommentResolve, ResolveCommentVariables, |v, workspace| {
    Write::CommentResolve {
        workspace,
        id: v.id.clone(),
        input: ResolveInput { resolving_comment_id: v.resolving_comment_id.clone() },
    }
});
covered_by_id!(UnresolveComment => CommentUnresolve, GetCommentVariables);
check_only!(CreateIssueRelation => IssueRelationCreate, CreateVariables, |v, workspace| {
    Write::IssueRelationCreate { workspace, input: v.input.clone() }
});
covered_by_id!(DeleteIssueRelation => IssueRelationDelete, DeleteVariables);
check_only!(AttachmentCreate => AttachmentCreate, AttachmentCreateVariables, |v, workspace| {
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
check_only!(AttachmentLinkURL => AttachmentLink, LinkVariables, |v, workspace| {
    Write::AttachmentLink {
        workspace,
        input: AttachmentLinkInput {
            issue_id: v.issue_id.clone(),
            url: v.url.clone(),
            title: v.title.clone(),
        },
    }
});
check_only!(FileUpload => FileUpload, FileUploadVariables, |v, workspace| {
    Write::FileUpload { workspace, input: FileUploadInput::from(v) }
});
covered!(CreateDocument => DocumentCreate, CreateDocumentVariables);
covered!(UpdateDocument => DocumentUpdate, UpdateDocumentVariables, id);
covered_by_id!(DeleteDocument => DocumentDelete, IdVariables);
covered!(CreateProject => ProjectCreate, CreateProjectVariables);
covered!(UpdateProject => ProjectUpdate, UpdateProjectVariables, id);
covered_by_id!(DeleteProject => ProjectDelete, DeleteProjectVariables);
covered!(CreateProjectUpdate => ProjectUpdateCreate, ProjectVariables);
covered!(UpdateProjectUpdate => ProjectUpdateUpdate, ProjectEditVariables, id);
covered!(CreateProjectMilestone => MilestoneCreate, CreateProjectMilestoneVariables);
covered!(UpdateProjectMilestone => MilestoneUpdate, UpdateProjectMilestoneVariables, id);
covered_by_id!(DeleteProjectMilestone => MilestoneDelete, DeleteProjectMilestoneVariables);
covered!(CreateInitiative => InitiativeCreate, CreateInitiativeVariables);
covered!(UpdateInitiative => InitiativeUpdate, UpdateVariables, id);
covered_by_id!(ArchiveInitiative => InitiativeArchive, IdVariables);
covered_by_id!(UnarchiveInitiative => InitiativeUnarchive, UnarchiveVariables);
covered_by_id!(DeleteInitiative => InitiativeDelete, IdVariables);
check_only!(AddProjectToInitiative => InitiativeProjectCreate, AddVariables, |v, workspace| {
    Write::InitiativeProjectCreate { workspace, input: v.input.clone() }
});
covered_by_id!(RemoveProjectFromInitiative => InitiativeProjectDelete, IdVariables);
covered!(CreateInitiativeUpdate => InitiativeUpdateCreate, InitiativeVariables);
covered!(UpdateInitiativeUpdate => InitiativeUpdateUpdate, InitiativeEditVariables, id);
covered!(CreateIssueLabel => LabelCreate, CreateIssueLabelVariables);
covered!(UpdateIssueLabel => LabelUpdate, UpdateIssueLabelVariables, id);
covered_by_id!(DeleteIssueLabel => LabelDelete, IdVariables);
covered!(CreateTeam => TeamCreate, CreateTeamVariables);
covered_by_id!(DeleteTeam => TeamDelete, IdVariables);
covered!(UpdateAttachment => AttachmentUpdate, UpdateAttachmentVariables, id);
covered_by_id!(DeleteAttachment => AttachmentDelete, IdVariables);
covered!(UpdateNotification => NotificationUpdate, UpdateNotificationVariables, id);
covered_by_id!(ArchiveNotification => NotificationArchive, IdVariables);
covered_by_id!(UnarchiveNotification => NotificationUnarchive, IdVariables);
covered!(CreateReleaseNote => ReleaseNoteCreate, CreateReleaseNoteVariables);
covered!(UpdateReleaseNote => ReleaseNoteUpdate, UpdateReleaseNoteVariables, id);
covered_by_id!(DeleteReleaseNote => ReleaseNoteDelete, IdVariables);

/// `{"v":1,"op":…,"workspace":…}`, then `id` when the write acts on
/// something that exists, then `input`. The CLI owns these names and their
/// meanings; they are not the mutation's GraphQL variables, so a later
/// operation with a different mutation still fits them.
#[derive(Serialize, JsonSchema)]
#[schemars(
    title = "linear hook input",
    description = "The write a command proposes, which a pre-write hook reads on stdin: one per mutation the command sends. A rewrite prints the same object back with its `input` changed, or nothing to leave the write unchanged. Each operation's description says whether it can be rewritten or only checked."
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
    /// Can be rewritten.
    IssueCreate = "issue.create" {
        /// The issue to create
        input: IssueCreateInput,
    }
    /// Can be rewritten.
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
    /// Can be rewritten. Also the comment `issue attach --comment` adds with its attachment.
    CommentCreate = "comment.create" {
        /// The comment to add
        input: CommentCreateInput,
    }
    /// Can be rewritten.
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
    /// Can be rewritten.
    DocumentCreate = "document.create" {
        /// The document to create
        input: DocumentCreateInput,
    }
    /// Can be rewritten.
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
    /// Can be rewritten.
    ProjectCreate = "project.create" {
        /// The project to create
        input: ProjectCreateInput,
    }
    /// Can be rewritten.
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
    /// Can be rewritten.
    ProjectUpdateCreate = "project-update.create" {
        /// The status update to post
        input: ProjectInput,
    }
    /// Can be rewritten.
    ProjectUpdateUpdate = "project-update.update" {
        /// The status update's UUID
        id: String,
        /// The fields to change
        input: ProjectEditInput,
    }
    /// Can be rewritten.
    MilestoneCreate = "milestone.create" {
        /// The milestone to create
        input: ProjectMilestoneCreateInput,
    }
    /// Can be rewritten.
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
    /// Can be rewritten.
    InitiativeCreate = "initiative.create" {
        /// The initiative to create
        input: InitiativeCreateInput,
    }
    /// Can be rewritten.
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
    /// Can be rewritten.
    InitiativeUpdateCreate = "initiative-update.create" {
        /// The status update to post
        input: InitiativeInput,
    }
    /// Can be rewritten.
    InitiativeUpdateUpdate = "initiative-update.update" {
        /// The status update's UUID
        id: String,
        /// The fields to change
        input: InitiativeEditInput,
    }
    /// Can be rewritten.
    LabelCreate = "label.create" {
        /// The label to create
        input: IssueLabelCreateInput,
    }
    /// Can be rewritten.
    LabelUpdate = "label.update" {
        /// The label's UUID
        id: String,
        /// The fields to change
        input: IssueLabelUpdateInput,
    }
    /// Check only.
    LabelDelete = "label.delete" {
        /// The label's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Can be rewritten.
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
    /// Can be rewritten.
    AttachmentUpdate = "attachment.update" {
        /// The attachment's UUID
        id: String,
        /// The fields to change
        input: AttachmentUpdateInput,
    }
    /// Check only.
    AttachmentDelete = "attachment.delete" {
        /// The attachment's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Can be rewritten. Marking read or unread, snoozing and ending a snooze are all this.
    NotificationUpdate = "notification.update" {
        /// The notification's UUID
        id: String,
        /// The fields to change
        input: NotificationUpdateInput,
    }
    /// Check only.
    NotificationArchive = "notification.archive" {
        /// The notification's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Check only.
    NotificationUnarchive = "notification.unarchive" {
        /// The notification's UUID
        id: String,
        /// Nothing more
        input: NoInput,
    }
    /// Can be rewritten.
    ReleaseNoteCreate = "release-note.create" {
        /// The release note to create
        input: ReleaseNoteCreateInput,
    }
    /// Can be rewritten.
    ReleaseNoteUpdate = "release-note.update" {
        /// The release note's UUID
        id: String,
        /// The fields to change
        input: ReleaseNoteUpdateInput,
    }
    /// Check only.
    ReleaseNoteDelete = "release-note.delete" {
        /// The release note's UUID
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

/// `variables` with the `input` a rewrite printed. It prints back the object
/// it read, `read`, with `input` changed: a key it leaves out stays as it
/// was, so a hook that parses its input and drops keys it doesn't know loses
/// nothing, and null removes a value. What the write is and what it is on
/// can't change. An error completes "Hook <id> …".
pub fn rewrite<M: Covered>(
    variables: &M::Variables,
    read: &Envelope,
    stdout: &[u8],
) -> Result<M::Variables, String> {
    let replace = M::REWRITE.unwrap_or_else(|| unreachable!("a rewrite ran on {}", M::OP));
    let mut printed: Map<String, Value> = serde_json::from_slice(stdout)
        .map_err(|error| format!("did not print one JSON object: {error}"))?;
    let Ok(Value::Object(mut read)) = serde_json::to_value(read) else {
        unreachable!("the envelope is an object")
    };
    let Some(Value::Object(mut input)) = read.shift_remove("input") else {
        unreachable!("the envelope has an input")
    };
    let changes = match printed.shift_remove("input") {
        Some(Value::Object(changes)) => changes,
        Some(_) => return Err("printed an `input` that is not an object".to_owned()),
        None => {
            return Err(
                "printed no `input`; print the object it read, with `input` changed".to_owned(),
            );
        }
    };
    if let Some((key, _)) = printed
        .iter()
        .find(|(key, value)| !read.get(*key).is_some_and(|sent| same(sent, value)))
    {
        return Err(format!(
            "changed `{key}`; a rewrite can only change `input`"
        ));
    }
    let removed: Vec<String> = changes
        .iter()
        .filter(|(_, value)| value.is_null())
        .map(|(key, _)| key.clone())
        .collect();
    for (key, value) in changes {
        if !input.get(&key).is_some_and(|sent| same(sent, &value)) {
            input.insert(key, value);
        }
    }
    let mut rewritten = variables.clone();
    replace(&mut rewritten, input)?;
    // An update leaves alone what it doesn't send, so a null that isn't sent
    // would silently not clear the field.
    if read.contains_key("id") {
        let Ok(sent) = serde_json::to_value(M::write(&rewritten, None)) else {
            unreachable!("a write is JSON")
        };
        if let Some(key) = removed.iter().find(|key| {
            sent.get("input")
                .is_none_or(|input| input.get(key).is_none())
        }) {
            return Err(format!(
                "printed null for `input.{key}`, which this update can't clear; leave the key out to keep the value"
            ));
        }
    }
    Ok(rewritten)
}

/// The mutation input a rewrite printed as `input`. An error names the key
/// that is unknown or holds the wrong kind of value.
fn decode<T: DeserializeOwned>(input: Map<String, Value>) -> Result<T, String> {
    let reading = RefCell::new(String::new());
    let entries = input.into_iter().inspect(|(key, _)| {
        reading.replace(key.clone());
    });
    T::deserialize(MapDeserializer::new(entries)).map_err(|error: serde_json::Error| {
        format!("printed an invalid `input.{}`: {error}", reading.borrow())
    })
}

/// Whether `printed` is the value that was `sent`. Numbers compare by value:
/// a hook that reads them as floats prints `3` back as `3.0`.
fn same(sent: &Value, printed: &Value) -> bool {
    sent == printed || (sent.is_number() && sent.as_f64() == printed.as_f64())
}

/// Whether a rewrite can run on `op`, from the mutation bound to it. Config
/// validation and the runner follow these bindings. An operation several
/// mutations send is looked up through one of them; a test holds the others
/// to the same.
pub fn rewritable(op: Op) -> bool {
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
        Op::LabelUpdate => bound::<UpdateIssueLabel>(op),
        Op::LabelDelete => bound::<DeleteIssueLabel>(op),
        Op::TeamCreate => bound::<CreateTeam>(op),
        Op::TeamDelete => bound::<DeleteTeam>(op),
        Op::AttachmentUpdate => bound::<UpdateAttachment>(op),
        Op::AttachmentDelete => bound::<DeleteAttachment>(op),
        Op::NotificationUpdate => bound::<UpdateNotification>(op),
        Op::NotificationArchive => bound::<ArchiveNotification>(op),
        Op::NotificationUnarchive => bound::<UnarchiveNotification>(op),
        Op::ReleaseNoteCreate => bound::<CreateReleaseNote>(op),
        Op::ReleaseNoteUpdate => bound::<UpdateReleaseNote>(op),
        Op::ReleaseNoteDelete => bound::<DeleteReleaseNote>(op),
    }
}

fn bound<M: Covered>(op: Op) -> bool {
    assert_eq!(M::OP, op, "{op} is bound to the write of {}", M::OP);
    M::REWRITE.is_some()
}

/// The JSON Schema `linear hook schema` prints: it validates what a hook
/// reads, which is also what a rewrite prints back.
///
/// It keeps to keywords common tools handle: no `format`, which strict
/// validators reject when unknown. It is open: no object in it sets
/// `additionalProperties: false`, so a hook that validates its stdin keeps
/// working when a later version adds a key.
pub fn schema() -> Value {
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
    let mut schema = Map::new();
    // People read this file: what it is first, its definitions last.
    for key in ["$schema", "title", "description", "type", "oneOf", "$defs"] {
        schema.insert(key.to_owned(), take(key));
    }
    assert!(generated.is_empty(), "unplaced root keys: {generated:?}");
    let branches = schema
        .get_mut("oneOf")
        .and_then(Value::as_array_mut)
        .expect("oneOf is a list");
    for branch in branches {
        prepend(branch, "properties", &shared);
        prepend(branch, "required", &shared_required);
    }
    schema.into()
}

/// Puts the envelope's own `shared` entries before the branch's at `key`.
fn prepend(branch: &mut Value, key: &str, shared: &Value) {
    let own = branch
        .get_mut(key)
        .unwrap_or_else(|| unreachable!("a branch has {key}"));
    match (std::mem::replace(own, shared.clone()), own) {
        (Value::Object(rest), Value::Object(merged)) => merged.extend(rest),
        (Value::Array(rest), Value::Array(merged)) => merged.extend(rest),
        (rest, merged) => unreachable!("{key} cannot merge {rest} into {merged}"),
    }
}

#[cfg(test)]
mod tests;
