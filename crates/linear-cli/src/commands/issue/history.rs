//! `issue history`: an issue's timeline, oldest first. Its creation, the
//! history records Linear keeps and its comments become events; the
//! `issue_history` templates decide how each one reads.
use std::collections::{HashMap, HashSet};

use chrono::Utc;
use serde::Serialize;

use crate::cli::issue::IssueHistory;
use crate::client::LinearClient;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::issue_history::*;
use crate::graphql::operations::issue_read::IssuePageVariables;
use crate::graphql::pagination::{self, Page};
use crate::graphql::scalars::{DateTime, Float, TimelessDate, WholeNumber};
use crate::platform::markdown_terminal;
use crate::refs::IssueReference;
use crate::templates::{ViewDocument, ViewPart};

pub fn run(ctx: &Ctx, args: &IssueHistory) -> Result<()> {
    history(ctx, args).context("Failed to show issue history")
}

fn history(ctx: &Ctx, args: &IssueHistory) -> Result<()> {
    let identifier = super::require(ctx, &args.issue_id)?;
    let client = ctx.client()?;
    let issue = ctx.spin(!args.json, fetch(client, identifier, !args.no_comments))?;
    if args.json {
        return ctx.print(crate::commands::json::render(&issue));
    }
    let terminal = ctx.stdout_tty();
    let context = Timeline::new(&issue, terminal);
    // Piped Markdown keeps every link; a terminal shows links when it can.
    let styled = !terminal || ctx.color();
    let parts = ctx.templates().render_view(
        ViewDocument::History,
        &context,
        styled,
        Utc::now(),
        context.events.len(),
    )?;
    if !terminal {
        let mut markdown = String::new();
        for part in &parts {
            part.write_plain(&mut markdown);
        }
        return ctx.print(format!("{}\n", markdown.trim_end_matches('\n')));
    }
    let options = ctx.render_options();
    let mut out = String::new();
    for part in &parts {
        let markdown = match part {
            ViewPart::Markdown(markdown) => markdown,
            ViewPart::Section(_, markdown) => markdown.as_ref(),
        };
        super::view::append_terminal_part(
            &mut out,
            &markdown_terminal::render_with_inlines(&markdown.source, &markdown.inlines, &options),
        );
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    ctx.page(&out, !args.no_pager)
}

/// The issue with every history record and, with `comments`, every comment,
/// each without repeats and oldest first.
async fn fetch(client: &LinearClient, id: String, comments: bool) -> Result<HistoryIssue> {
    let data: GetIssueHistory = client
        .query(GetIssueHistoryVariables {
            id: id.clone(),
            include_comments: comments,
        })
        .await
        .map_err(|failure| failure.or_not_found("Issue", &id))?;
    let mut issue = data.issue.ok_or_else(|| Error::not_found("Issue", &id))?;
    let uuid = issue.id.inner().to_owned();
    let page = |after: Option<String>, first: i32| IssuePageVariables {
        id: uuid.clone(),
        first,
        after,
    };
    let first_history = Page {
        nodes: std::mem::take(&mut issue.history.nodes),
        page_info: issue.history.page_info.clone(),
    };
    let first_comments = match (comments, issue.comments.as_mut()) {
        (true, Some(listed)) => Some(Page {
            nodes: std::mem::take(&mut listed.nodes),
            page_info: listed.page_info.clone(),
        }),
        (true, None) => {
            return Err(Error::new("Linear sent the issue without its comments"));
        }
        (false, Some(_)) => {
            return Err(Error::new("Linear sent comments that were not asked for"));
        }
        (false, None) => None,
    };
    let history = async {
        pagination::complete(first_history, |after, first| {
            let variables = page(after, first);
            async move {
                let data: GetIssueHistoryPage = client.query(variables).await?;
                let records = data.issue.history;
                Ok(Page {
                    nodes: records.nodes,
                    page_info: records.page_info,
                })
            }
        })
        .await
        .context("Failed to fetch the issue's history records")
    };
    let comments = async {
        let Some(first_comments) = first_comments else {
            return Ok(None);
        };
        pagination::complete(first_comments, |after, first| {
            let variables = page(after, first);
            async move {
                let data: GetIssueHistoryCommentsPage = client.query(variables).await?;
                let comments = data.issue.comments;
                Ok(Page {
                    nodes: comments.nodes,
                    page_info: comments.page_info,
                })
            }
        })
        .await
        .map(Some)
        .context("Failed to fetch the issue's comments")
    };
    let (history, comments) = futures_util::future::try_join(history, comments).await?;
    issue.history.nodes = oldest_first(history, |record| (record.created_at, record.id.inner()));
    if let (Some(listed), Some(comments)) = (issue.comments.as_mut(), comments) {
        listed.nodes = oldest_first(comments, |comment| (comment.created_at, comment.id.inner()));
    }
    Ok(issue)
}

/// `nodes` without later copies of an ID, sorted by time and then ID.
fn oldest_first<N>(nodes: Vec<N>, key: impl Fn(&N) -> (DateTime, &str)) -> Vec<N> {
    let mut seen = HashSet::new();
    let mut nodes: Vec<N> = nodes
        .into_iter()
        .filter(|node| seen.insert(key(node).1.to_owned()))
        .collect();
    nodes.sort_by(|a, b| key(a).cmp(&key(b)));
    nodes
}

/// A destination fetched from Linear, kept only when it is a usable web URL.
fn web_url(url: &str) -> Option<&str> {
    let web = url.starts_with("https://") || url.starts_with("http://");
    (web && markdown_terminal::valid_absolute_url(url)).then_some(url)
}

fn nonblank(text: &str) -> Option<&str> {
    Some(text).filter(|text| !text.trim().is_empty())
}

/// The template context: `issue`, the `events` and whether stdout is a
/// terminal.
#[derive(Serialize)]
struct Timeline<'a> {
    issue: IssueSummary<'a>,
    events: Vec<Event<'a>>,
    terminal: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct IssueSummary<'a> {
    id: &'a str,
    identifier: &'a str,
    title: &'a str,
    url: Option<&'a str>,
    #[serde(rename = "workspace_url_key")]
    workspace_url_key: Option<String>,
    created_at: DateTime,
    creator: Option<Actor<'a>>,
}

#[derive(Serialize)]
struct Event<'a> {
    kind: EventKind,
    id: Option<&'a str>,
    #[serde(rename = "createdAt")]
    created_at: DateTime,
    actor: Actor<'a>,
    changes: Vec<Change<'a>>,
    history: Option<&'a HistoryRecord>,
    comment: Option<CommentView<'a>>,
    resolving_comment: Option<CommentView<'a>>,
}

/// Also the order of events that happened at the same instant.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum EventKind {
    Created,
    History,
    Comment,
    ThreadResolved,
}

/// Who did something: a person (with their profile), an integration or
/// automation, someone outside the workspace, or nobody Linear names.
#[derive(Serialize, Clone, Debug)]
struct Actor<'a> {
    kind: ActorKind,
    id: Option<&'a str>,
    name: Option<&'a str>,
    url: Option<&'a str>,
    bot_type: Option<&'a str>,
    on_behalf_of: Option<&'a str>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ActorKind {
    User,
    Bot,
    External,
    Unknown,
}

impl<'a> Actor<'a> {
    fn user(user: &'a HistoryUser) -> Option<Self> {
        let name = nonblank(&user.display_name).or_else(|| nonblank(&user.name))?;
        Some(Self {
            kind: ActorKind::User,
            id: Some(user.id.inner()),
            name: Some(name),
            url: web_url(&user.url),
            bot_type: None,
            on_behalf_of: None,
        })
    }

    fn bot(bot: &'a HistoryBot) -> Self {
        Self {
            kind: ActorKind::Bot,
            id: bot.id.as_ref().map(cynic::Id::inner),
            name: Some(
                bot.name
                    .as_deref()
                    .and_then(nonblank)
                    .unwrap_or(&bot.r#type),
            ),
            url: None,
            bot_type: Some(&bot.r#type),
            on_behalf_of: bot.user_display_name.as_deref().and_then(nonblank),
        }
    }

    fn external(user: &'a HistoryExternalUser) -> Option<Self> {
        let name = nonblank(&user.display_name).or_else(|| nonblank(&user.name))?;
        Some(Self {
            kind: ActorKind::External,
            id: Some(user.id.inner()),
            name: Some(name),
            url: None,
            bot_type: None,
            on_behalf_of: None,
        })
    }

    fn unknown(id: Option<&'a str>) -> Self {
        Self {
            kind: ActorKind::Unknown,
            id,
            name: None,
            url: None,
            bot_type: None,
            on_behalf_of: None,
        }
    }

    /// The first source that names someone; otherwise unknown, keeping an ID.
    fn first(
        user: Option<&'a HistoryUser>,
        bot: Option<&'a HistoryBot>,
        fallback_id: Option<&'a str>,
    ) -> Self {
        user.and_then(Self::user)
            .or_else(|| bot.map(Self::bot))
            .unwrap_or_else(|| {
                Self::unknown(fallback_id.or_else(|| user.map(|user| user.id.inner())))
            })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CommentView<'a> {
    id: &'a str,
    body: &'a str,
    quoted_text: Option<&'a str>,
    created_at: DateTime,
    edited_at: Option<DateTime>,
    url: Option<&'a str>,
    parent: Option<&'a TimelineCommentParent>,
    resolved_at: Option<DateTime>,
}

impl<'a> From<&'a TimelineComment> for CommentView<'a> {
    fn from(comment: &'a TimelineComment) -> Self {
        Self {
            id: comment.id.inner(),
            body: &comment.body,
            quoted_text: comment.quoted_text.as_deref(),
            created_at: comment.created_at,
            edited_at: comment.edited_at,
            url: web_url(&comment.url),
            parent: comment.parent.as_ref(),
            resolved_at: comment.resolved_at,
        }
    }
}

/// One fact a history record carries. A record can carry several.
#[derive(Serialize, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Change<'a> {
    /// A field went from one value to another. `none` on one side means it
    /// was unset; a side that is `none` while its ID is set refers to
    /// something Linear no longer shows.
    Transition {
        field: Field,
        from: Option<Endpoint<'a>>,
        to: Option<Endpoint<'a>>,
        from_id: Option<&'a str>,
        to_id: Option<&'a str>,
        automatic: bool,
    },
    Labels {
        added: Vec<Named<'a>>,
        removed: Vec<Named<'a>>,
    },
    Releases {
        added: Vec<Named<'a>>,
        removed: Vec<Named<'a>>,
    },
    Relation {
        action: RelationAction,
        relation: RelationKind,
        code: &'a str,
        issue: IssueLink<'a>,
    },
    Attachment {
        id: Option<&'a str>,
        attachment: Option<AttachmentView<'a>>,
    },
    Description {
        editors: Vec<Actor<'a>>,
    },
    Archived {
        archived: bool,
        automatic: bool,
    },
    Trashed {
        trashed: bool,
    },
    AutoClosed,
    ConvertedToProject {
        id: Option<&'a str>,
        project: Option<ProjectView<'a>>,
    },
    /// The record changed nothing the CLI selects. `keys` names what Linear
    /// says changed, when it says.
    Other {
        keys: Vec<&'a str>,
    },
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Field {
    State,
    Assignee,
    Delegate,
    Priority,
    Estimate,
    DueDate,
    Title,
    Project,
    Milestone,
    Cycle,
    Parent,
    Team,
    SlaType,
    SlaStartedAt,
    SlaBreachesAt,
    SlaBreached,
}

#[derive(Serialize, Debug)]
#[serde(untagged)]
enum Endpoint<'a> {
    State(&'a HistoryState),
    Person(Actor<'a>),
    Number(WholeNumber),
    Estimate(&'a Float),
    Date(TimelessDate),
    Instant(DateTime),
    Text(&'a str),
    Flag(bool),
    Cycle(&'a HistoryCycle),
    Issue(IssueLink<'a>),
    Team(&'a HistoryTeam),
    Project(ProjectView<'a>),
    Milestone(&'a HistoryMilestone),
}

/// A label or release: its name and link when Linear still shows it.
#[derive(Serialize, Debug)]
struct Named<'a> {
    id: &'a str,
    name: Option<&'a str>,
    color: Option<&'a str>,
    url: Option<&'a str>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct IssueLink<'a> {
    id: Option<&'a str>,
    identifier: &'a str,
    title: Option<&'a str>,
    url: Option<String>,
    #[serde(rename = "workspace_url_key")]
    workspace_url_key: Option<String>,
}

#[derive(Serialize, Debug)]
struct ProjectView<'a> {
    id: &'a str,
    name: &'a str,
    url: Option<&'a str>,
}

impl<'a> From<&'a HistoryProject> for ProjectView<'a> {
    fn from(project: &'a HistoryProject) -> Self {
        Self {
            id: project.id.inner(),
            name: &project.name,
            url: web_url(&project.url),
        }
    }
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct AttachmentView<'a> {
    id: &'a str,
    title: &'a str,
    url: Option<&'a str>,
    source_type: Option<&'a str>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum RelationAction {
    Added,
    Removed,
    /// A blocking relation stopped blocking because an issue was closed.
    Resolved,
    /// A resolved blocking relation blocks again because an issue reopened.
    Reopened,
    /// A change the CLI does not recognize.
    Changed,
}

/// The relation from this issue's side: it `blocks` the other issue, is
/// `blocked_by` it, is a `duplicate_of` it, or is `duplicated_by` it.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum RelationKind {
    Blocks,
    BlockedBy,
    Related,
    DuplicateOf,
    DuplicatedBy,
    Unknown,
}

/// What a `relationChanges` code means. Linear documents no codes; these were
/// read from records next to the relations they changed.
fn relation_code(code: &str) -> (RelationAction, RelationKind) {
    use RelationAction::*;
    use RelationKind::*;
    match code {
        "ab" => (Added, BlockedBy),
        "rb" => (Removed, BlockedBy),
        "br" => (Resolved, BlockedBy),
        "bo" => (Reopened, BlockedBy),
        "ax" => (Added, Blocks),
        "rx" => (Removed, Blocks),
        "xr" => (Resolved, Blocks),
        "xo" => (Reopened, Blocks),
        "ar" => (Added, Related),
        "rr" => (Removed, Related),
        "ad" => (Added, DuplicateOf),
        "rd" => (Removed, DuplicateOf),
        "am" => (Added, DuplicatedBy),
        "rm" => (Removed, DuplicatedBy),
        _ => (Changed, Unknown),
    }
}

impl<'a> Timeline<'a> {
    fn new(issue: &'a HistoryIssue, terminal: bool) -> Self {
        let url = web_url(&issue.url);
        let reference = IssueReference::new(&issue.identifier, url);
        let creator = issue
            .creator
            .as_ref()
            .and_then(Actor::user)
            .or_else(|| {
                issue
                    .external_user_creator
                    .as_ref()
                    .and_then(Actor::external)
            })
            .or_else(|| issue.bot_actor.as_ref().map(Actor::bot))
            .unwrap_or_else(|| Actor::unknown(issue.creator.as_ref().map(|user| user.id.inner())));
        let mut events = vec![Event {
            kind: EventKind::Created,
            id: None,
            created_at: issue.created_at,
            actor: creator.clone(),
            changes: Vec::new(),
            history: None,
            comment: None,
            resolving_comment: None,
        }];
        events.extend(issue.history.nodes.iter().map(|record| Event {
            kind: EventKind::History,
            id: Some(record.id.inner()),
            created_at: record.created_at,
            actor: record_actor(record),
            changes: changes(record, &reference),
            history: Some(record),
            comment: None,
            resolving_comment: None,
        }));
        let comments = issue
            .comments
            .as_ref()
            .map_or(&[][..], |comments| &comments.nodes);
        let by_id: HashMap<&str, &TimelineComment> = comments
            .iter()
            .map(|comment| (comment.id.inner(), comment))
            .collect();
        for comment in comments {
            events.push(Event {
                kind: EventKind::Comment,
                id: Some(comment.id.inner()),
                created_at: comment.created_at,
                actor: comment_author(comment),
                changes: Vec::new(),
                history: None,
                comment: Some(comment.into()),
                resolving_comment: None,
            });
            if let (None, Some(resolved_at)) = (&comment.parent, comment.resolved_at) {
                let resolving = comment
                    .resolving_comment_id
                    .as_deref()
                    .and_then(|id| by_id.get(id).copied());
                events.push(Event {
                    kind: EventKind::ThreadResolved,
                    id: Some(comment.id.inner()),
                    created_at: resolved_at,
                    actor: comment
                        .resolving_user
                        .as_ref()
                        .and_then(Actor::user)
                        .unwrap_or_else(|| Actor::unknown(None)),
                    changes: Vec::new(),
                    history: None,
                    comment: Some(comment.into()),
                    resolving_comment: resolving.map(CommentView::from),
                });
            }
        }
        events.sort_by(|a, b| (a.created_at, a.kind, a.id).cmp(&(b.created_at, b.kind, b.id)));
        Self {
            issue: IssueSummary {
                id: issue.id.inner(),
                identifier: &issue.identifier,
                title: &issue.title,
                url,
                workspace_url_key: reference.workspace_url_key.clone(),
                created_at: issue.created_at,
                creator: Some(creator).filter(|creator| creator.kind != ActorKind::Unknown),
            },
            events,
            terminal,
        }
    }
}

/// Who made a history record: its actor or bot, else the first person Linear
/// credits with a description edit.
fn record_actor(record: &HistoryRecord) -> Actor<'_> {
    let named = Actor::first(
        record.actor.as_ref(),
        record.bot_actor.as_ref(),
        record.actor_id.as_deref(),
    );
    if named.kind != ActorKind::Unknown {
        return named;
    }
    record
        .description_updated_by
        .iter()
        .flatten()
        .find_map(Actor::user)
        .unwrap_or(named)
}

fn comment_author(comment: &TimelineComment) -> Actor<'_> {
    comment
        .user
        .as_ref()
        .and_then(Actor::user)
        .or_else(|| comment.external_user.as_ref().and_then(Actor::external))
        .or_else(|| comment.bot_actor.as_ref().map(Actor::bot))
        .unwrap_or_else(|| Actor::unknown(comment.user.as_ref().map(|user| user.id.inner())))
}

fn issue_link<'a>(issue: &'a HistoryIssueLink) -> IssueLink<'a> {
    let url = web_url(&issue.url);
    IssueLink {
        id: Some(issue.id.inner()),
        identifier: &issue.identifier,
        title: Some(&issue.title),
        url: url.map(str::to_owned),
        workspace_url_key: IssueReference::new(&issue.identifier, url).workspace_url_key,
    }
}

fn person(user: &HistoryUser) -> Endpoint<'_> {
    Endpoint::Person(Actor::user(user).unwrap_or_else(|| Actor::unknown(Some(user.id.inner()))))
}

/// Merges the objects Linear still shows with the IDs it recorded.
fn named<'a, T>(
    objects: Option<&'a [T]>,
    ids: Option<&'a [String]>,
    view: impl Fn(&'a T) -> Named<'a>,
) -> Vec<Named<'a>> {
    let mut items: Vec<Named<'a>> = objects.unwrap_or_default().iter().map(view).collect();
    for id in ids.unwrap_or_default() {
        if !items.iter().any(|item| item.id == id) {
            items.push(Named {
                id,
                name: None,
                color: None,
                url: None,
            });
        }
    }
    items
}

fn changes<'a>(record: &'a HistoryRecord, issue: &IssueReference<'_>) -> Vec<Change<'a>> {
    let mut changes = Vec::new();
    let mut transition = |field: Field,
                          from: Option<Endpoint<'a>>,
                          to: Option<Endpoint<'a>>,
                          from_id: Option<&'a str>,
                          to_id: Option<&'a str>,
                          automatic: bool| {
        if from.is_some() || to.is_some() || from_id.is_some() || to_id.is_some() {
            changes.push(Change::Transition {
                field,
                from,
                to,
                from_id,
                to_id,
                automatic,
            });
        }
    };
    let auto_closed = record.auto_closed == Some(true);
    transition(
        Field::State,
        record.from_state.as_ref().map(Endpoint::State),
        record.to_state.as_ref().map(Endpoint::State),
        record.from_state_id.as_deref(),
        record.to_state_id.as_deref(),
        auto_closed,
    );
    transition(
        Field::Assignee,
        record.from_assignee.as_ref().map(person),
        record.to_assignee.as_ref().map(person),
        record.from_assignee_id.as_deref(),
        record.to_assignee_id.as_deref(),
        false,
    );
    transition(
        Field::Delegate,
        record.from_delegate.as_ref().map(person),
        record.to_delegate.as_ref().map(person),
        None,
        None,
        false,
    );
    transition(
        Field::Priority,
        record.from_priority.map(Endpoint::Number),
        record.to_priority.map(Endpoint::Number),
        None,
        None,
        false,
    );
    transition(
        Field::Estimate,
        record.from_estimate.as_ref().map(Endpoint::Estimate),
        record.to_estimate.as_ref().map(Endpoint::Estimate),
        None,
        None,
        false,
    );
    transition(
        Field::DueDate,
        record.from_due_date.map(Endpoint::Date),
        record.to_due_date.map(Endpoint::Date),
        None,
        None,
        false,
    );
    transition(
        Field::Title,
        record.from_title.as_deref().map(Endpoint::Text),
        record.to_title.as_deref().map(Endpoint::Text),
        None,
        None,
        false,
    );
    transition(
        Field::Project,
        record
            .from_project
            .as_ref()
            .map(|p| Endpoint::Project(p.into())),
        record
            .to_project
            .as_ref()
            .map(|p| Endpoint::Project(p.into())),
        record.from_project_id.as_deref(),
        record.to_project_id.as_deref(),
        false,
    );
    transition(
        Field::Milestone,
        record
            .from_project_milestone
            .as_ref()
            .map(Endpoint::Milestone),
        record
            .to_project_milestone
            .as_ref()
            .map(Endpoint::Milestone),
        None,
        None,
        false,
    );
    transition(
        Field::Cycle,
        record.from_cycle.as_ref().map(Endpoint::Cycle),
        record.to_cycle.as_ref().map(Endpoint::Cycle),
        record.from_cycle_id.as_deref(),
        record.to_cycle_id.as_deref(),
        false,
    );
    transition(
        Field::Parent,
        record
            .from_parent
            .as_ref()
            .map(|parent| Endpoint::Issue(issue_link(parent))),
        record
            .to_parent
            .as_ref()
            .map(|parent| Endpoint::Issue(issue_link(parent))),
        record.from_parent_id.as_deref(),
        record.to_parent_id.as_deref(),
        false,
    );
    transition(
        Field::Team,
        record.from_team.as_ref().map(Endpoint::Team),
        record.to_team.as_ref().map(Endpoint::Team),
        record.from_team_id.as_deref(),
        record.to_team_id.as_deref(),
        false,
    );
    transition(
        Field::SlaType,
        record.from_sla_type.as_deref().map(Endpoint::Text),
        record.to_sla_type.as_deref().map(Endpoint::Text),
        None,
        None,
        false,
    );
    transition(
        Field::SlaStartedAt,
        record.from_sla_started_at.map(Endpoint::Instant),
        record.to_sla_started_at.map(Endpoint::Instant),
        None,
        None,
        false,
    );
    transition(
        Field::SlaBreachesAt,
        record.from_sla_breaches_at.map(Endpoint::Instant),
        record.to_sla_breaches_at.map(Endpoint::Instant),
        None,
        None,
        false,
    );
    transition(
        Field::SlaBreached,
        record.from_sla_breached.map(Endpoint::Flag),
        record.to_sla_breached.map(Endpoint::Flag),
        None,
        None,
        false,
    );

    let has_state = record.from_state_id.is_some()
        || record.to_state_id.is_some()
        || record.from_state.is_some()
        || record.to_state.is_some();
    if auto_closed && !has_state {
        changes.push(Change::AutoClosed);
    }
    let label = |label: &'a HistoryLabel| Named {
        id: label.id.inner(),
        name: Some(&label.name),
        color: Some(&label.color),
        url: None,
    };
    let added = named(
        record.added_labels.as_deref(),
        record.added_label_ids.as_deref(),
        label,
    );
    let removed = named(
        record.removed_labels.as_deref(),
        record.removed_label_ids.as_deref(),
        label,
    );
    if !added.is_empty() || !removed.is_empty() {
        changes.push(Change::Labels { added, removed });
    }
    let release = |release: &'a HistoryRelease| Named {
        id: release.id.inner(),
        name: Some(&release.name),
        color: None,
        url: web_url(&release.url),
    };
    let added = named(
        record.added_to_releases.as_deref(),
        record.added_to_release_ids.as_deref(),
        release,
    );
    let removed = named(
        record.removed_from_releases.as_deref(),
        record.removed_from_release_ids.as_deref(),
        release,
    );
    if !added.is_empty() || !removed.is_empty() {
        changes.push(Change::Releases { added, removed });
    }
    for relation in record.relation_changes.as_deref().unwrap_or_default() {
        let (action, kind) = relation_code(&relation.r#type);
        let url = issue.related_url(&relation.identifier);
        let workspace_url_key = url
            .as_deref()
            .and_then(|url| IssueReference::new(&relation.identifier, Some(url)).workspace_url_key);
        changes.push(Change::Relation {
            action,
            relation: kind,
            code: &relation.r#type,
            issue: IssueLink {
                id: None,
                identifier: &relation.identifier,
                title: None,
                url,
                workspace_url_key,
            },
        });
    }
    if record.attachment.is_some() || record.attachment_id.is_some() {
        changes.push(Change::Attachment {
            id: record.attachment_id.as_deref(),
            attachment: record.attachment.as_ref().map(|attachment| AttachmentView {
                id: attachment.id.inner(),
                title: &attachment.title,
                url: web_url(&attachment.url),
                source_type: attachment.source_type.as_deref(),
            }),
        });
    }
    let editors: Vec<Actor<'a>> = record
        .description_updated_by
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter_map(Actor::user)
        .collect();
    if record.updated_description == Some(true) || !editors.is_empty() {
        changes.push(Change::Description { editors });
    }
    let auto_archived = record.auto_archived == Some(true);
    match record.archived {
        Some(archived) => changes.push(Change::Archived {
            archived,
            automatic: auto_archived,
        }),
        None if auto_archived => changes.push(Change::Archived {
            archived: true,
            automatic: true,
        }),
        None => {}
    }
    if let Some(trashed) = record.trashed {
        changes.push(Change::Trashed { trashed });
    }
    if record.to_converted_project.is_some() || record.to_converted_project_id.is_some() {
        changes.push(Change::ConvertedToProject {
            id: record.to_converted_project_id.as_deref(),
            project: record.to_converted_project.as_ref().map(ProjectView::from),
        });
    }
    // Linear's `changes` also carries bookkeeping beside the selected fields
    // (`labelChangeTimes`, `descriptionUpdatedByIds`), so its keys are named
    // only for a record nothing else explains.
    let mut keys: Vec<&str> = record
        .changes
        .as_ref()
        .map(|changes| {
            changes
                .0
                .keys()
                .map(String::as_str)
                .filter(|key| *key != "changedAt")
                .collect()
        })
        .unwrap_or_default();
    keys.sort_unstable();
    if changes.is_empty() {
        changes.push(Change::Other { keys });
    }
    changes
}

#[cfg(test)]
mod tests;
