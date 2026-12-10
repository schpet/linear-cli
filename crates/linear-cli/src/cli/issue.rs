use std::path::PathBuf;

use chrono::{DateTime, NaiveDate, Utc};
use clap::{Args, Subcommand, ValueEnum, ValueHint};

use super::LINEAR_MARKDOWN;
use super::values::{IssueRef, NonBlank, TextSource, UserRef};

#[derive(Debug, Args)]
#[command(arg_required_else_help = true, after_long_help = ISSUE_REFERENCES)]
pub struct Issue {
    #[command(subcommand)]
    pub command: IssueCommand,
}

#[derive(Debug, Subcommand)]
pub enum IssueCommand {
    /// List issues, assigned to you by default
    Mine(IssueMine),
    /// Removed in 4.0; use `issue mine` or `issue query`
    #[command(name = "list", alias = "l", hide = true, disable_help_flag = true)]
    RemovedList(Moved),
    /// Find issues by filters or full-text search
    #[command(alias = "q")]
    Query(IssueQuery),
    /// Show one or more issues
    ///
    /// The issue_view template renders each issue as Markdown. With experimental
    /// templates enabled, override issue_view or its heading, metadata,
    /// description, and footer. Inspect the shipped layout with
    /// `linear config get templates.issue_view --defaults`.
    #[command(alias = "v", after_long_help = ISSUE_REFERENCES)]
    View(IssueView),
    /// Show an issue's history: who changed what, and when
    ///
    /// A timeline, oldest first: the issue's creation, every change Linear
    /// recorded (status, assignee, priority, labels, project, cycle, parent,
    /// relations, attachments, description edits and more) and every comment,
    /// with links to comments, related issues, projects and people.
    ///
    /// The issue_history template lays out the timeline, issue_history_entry
    /// each event, issue_history_change each change and issue_history_person
    /// each person or bot; with experimental templates enabled, override any
    /// of them. Inspect the shipped templates
    /// with `linear config get templates.issue_history --defaults`. Piped,
    /// the timeline is Markdown with links.
    #[command(after_long_help = ISSUE_REFERENCES)]
    History(IssueHistory),
    /// Create an issue
    #[command(after_long_help = LINEAR_MARKDOWN)]
    Create(IssueCreate),
    /// Update an issue
    #[command(after_long_help = LINEAR_MARKDOWN)]
    Update(IssueUpdate),
    /// Delete an issue (moves it to the trash)
    #[command(alias = "d", mut_arg("bulk", |arg| arg.help(BULK_ISSUES_HELP)))]
    Delete(IssueDelete),
    /// Archive an issue
    ///
    /// Linear archives closed issues on its own, so prefer closing an issue
    /// (`issue update --state`) and letting auto-archive run, or `issue delete`
    /// to trash it. Archived issues drop out of mine, query, and search results
    /// unless --include-archived is passed. See
    /// https://linear.app/docs/delete-archive-issues
    #[command(mut_arg("bulk", |arg| arg.help(BULK_ISSUES_HELP)))]
    Archive(IssueArchive),
    /// Unarchive an issue, or restore it from the trash
    ///
    /// Brings back an issue that was archived, by Linear or by `issue
    /// archive`, or deleted with `issue delete` while it is still in the
    /// trash. An issue that is neither is left as it is.
    #[command(mut_arg("bulk", |arg| arg.help(BULK_ISSUES_HELP)))]
    Unarchive(IssueUnarchive),
    /// Move an issue to its team's first started status
    ///
    /// Changes only the issue's status, like Linear's "Move issue to started
    /// status". An issue that is already started, completed, canceled or a
    /// duplicate is left as it is. Nothing is done to the repository: use
    /// `issue git start` or `issue jj start` to prepare a branch or change
    /// too, and `issue update --state` for any other status.
    ///
    /// Pre-write hooks on issue.update see the move as an update that sets
    /// only stateId. An issue left as it is runs no hook, and --dry-run only
    /// says so on stderr.
    Start(IssueStart),
    /// Move an issue to its team's completed status
    ///
    /// An issue that is already completed is left as it is. When the team
    /// has several completed statuses, name one with `issue update --state`.
    ///
    /// Pre-write hooks on issue.update see the move as an update that sets
    /// only stateId. An issue left as it is runs no hook, and --dry-run only
    /// says so on stderr.
    Complete(IssueTransition),
    /// Move an issue to its team's canceled status
    ///
    /// An issue that is already canceled is left as it is. When the team
    /// has several canceled statuses, name one with `issue update --state`.
    ///
    /// Pre-write hooks on issue.update see the move as an update that sets
    /// only stateId. An issue left as it is runs no hook, and --dry-run only
    /// says so on stderr.
    Cancel(IssueTransition),
    /// Work on issues in a git repository
    Git(IssueGit),
    /// Work on issues in a jj repository
    Jj(IssueJj),
    /// Print the issue IDs an issue argument resolves to
    ///
    /// Prints one ID per line. Useful to see what `@git` or `@jj` stands for
    /// before passing it to a command that changes something. Needs no
    /// credentials unless the argument is a URL.
    #[command(after_long_help = ISSUE_REFERENCES)]
    Id(IssueId),
    /// Print an issue's title
    Title(IssueTitle),
    /// Print an issue's URL
    Url(IssueUrl),
    /// Render an issue's commit message with templates.commit_description
    ///
    /// The default prints the title and Linear-issue trailers. The same
    /// template describes changes made by `issue jj start`.
    Describe(IssueDescribe),
    /// Open GitHub pull requests for issues
    Gh(IssueGh),
    // `issue gh pull-request` since 4.0; still parsed so that running it
    // says where it went.
    #[command(
        name = "pull-request",
        alias = "pr",
        hide = true,
        disable_help_flag = true
    )]
    MovedPullRequest(Moved),
    // Removed in 4.0; still parsed so that running it says what to use
    // instead.
    #[command(name = "commits", hide = true, disable_help_flag = true)]
    RemovedCommits(Moved),
    /// Add, list, edit, and delete comments on an issue
    Comment(IssueComment),
    /// Upload a file and attach it to an issue
    ///
    /// The file is listed in the issue's sidebar; images do not render inline.
    /// To show an image in the conversation, use `issue comment add --attach`.
    ///
    /// The command proposes up to three writes, and pre-write hooks check
    /// each before anything is sent: file.upload (the file's name, size and
    /// type), with --comment a comment.create (whose hooks may rewrite its
    /// text), then attachment.create, which carries the comment as its hooks
    /// left it. --dry-run prints one envelope per write, in that order, and
    /// uploads nothing.
    Attach(IssueAttach),
    /// Link a URL to an issue
    ///
    /// Name both the issue and the URL: `linear issue link ENG-123
    /// https://example.com/doc`.
    Link(IssueLink),
    /// Manage relations between issues, like blocks and duplicates
    Relation(IssueRelation),
    /// Inspect agent sessions on an issue
    AgentSession(IssueAgentSession),
}

#[derive(Debug, Args)]
pub struct IssueMine {
    /// Show issues in this state: a type (triage, backlog, unstarted, started,
    /// completed, canceled), name, or ID; repeatable
    #[arg(long, short, value_parser = NonBlank, default_values = ["unstarted"])]
    pub state: Vec<String>,
    /// Show issues in every state
    #[arg(long, conflicts_with = "state")]
    pub all_states: bool,
    /// Sort order [default: the issue_sort setting, or priority]
    #[arg(long)]
    pub sort: Option<crate::config::IssueSort>,
    /// Show this team's issues (key, name, or ID); defaults to the configured team
    #[arg(long, value_parser = NonBlank)]
    pub team: Option<String>,
    #[command(flatten)]
    pub filters: IssueFilters,
    /// Open the list in the browser
    #[arg(long, short, conflicts_with_all = ["columns", "format", "json"])]
    pub web: bool,
    /// Open the list in the Linear app
    #[arg(long, short, conflicts_with_all = ["columns", "format", "json"])]
    pub app: bool,
    #[command(flatten)]
    pub output: IssueListOutput,
}

/// Filters `issue mine` and `issue query` share.
#[derive(Debug, Args)]
pub struct IssueFilters {
    /// Show only issues assigned to this user: a username, email, name, or @me
    #[arg(long, value_name = "USER")]
    pub assignee: Option<UserRef>,
    /// Show issues of every assignee
    #[arg(long, short = 'A', conflicts_with_all = ["assignee", "unassigned"])]
    pub all_assignees: bool,
    /// Show only unassigned issues
    #[arg(long, short = 'U', conflicts_with = "assignee")]
    pub unassigned: bool,
    /// Show only this project's issues (ID, slug, or name)
    #[arg(long, value_parser = NonBlank)]
    pub project: Option<String>,
    /// Show only issues in projects with this project label
    #[arg(long, value_name = "LABEL", conflicts_with_all = ["project", "milestone"], value_parser = NonBlank)]
    pub project_label: Option<String>,
    /// Show only this cycle's issues: a name, number, `active`, `next`,
    /// `previous`, or an offset like +1 or -1
    #[arg(long, allow_negative_numbers = true, value_parser = NonBlank)]
    pub cycle: Option<String>,
    /// Show only this milestone's issues (ID, or name with --project)
    #[arg(long, value_parser = NonBlank)]
    pub milestone: Option<String>,
    /// Show only issues with this label; repeat to require several
    #[arg(long, short, value_parser = NonBlank)]
    pub label: Vec<String>,
    /// Show only issues created after this date (YYYY-MM-DD or RFC 3339)
    #[arg(long, value_name = "DATE", value_parser = super::values::date_or_datetime)]
    pub created_after: Option<DateTime<Utc>>,
    /// Show only issues updated after this date (YYYY-MM-DD or RFC 3339)
    #[arg(long, value_name = "DATE", value_parser = super::values::date_or_datetime)]
    pub updated_after: Option<DateTime<Utc>>,
    /// Maximum number of issues to show (a number or `all`)
    #[arg(long, value_parser = super::limit::parse, default_value = "50")]
    pub limit: super::Limit,
}

// Every assignee and every state are what `issue query` shows by default;
// the flags stay accepted but are not offered.
#[derive(Debug, Args)]
#[command(
    mut_arg("all_assignees", |arg| arg.hide(true)),
    mut_arg("all_states", |arg| arg.hide(true)),
)]
pub struct IssueQuery {
    /// Search issue titles and descriptions for this text
    #[arg(long, value_name = "TEXT", value_parser = NonBlank, conflicts_with = "milestone")]
    pub search: Option<String>,
    /// Also search comments (with --search)
    #[arg(long, requires = "search")]
    pub search_comments: bool,
    /// Show this team's issues (key, name, or ID); repeatable [default: the configured team]
    #[arg(long, value_parser = NonBlank)]
    pub team: Vec<String>,
    /// Show every team's issues
    #[arg(long, conflicts_with = "team")]
    pub all_teams: bool,
    /// Show issues in this state: a type (triage, backlog, unstarted, started,
    /// completed, canceled), name, or ID; repeatable
    #[arg(long, short, value_parser = NonBlank)]
    pub state: Vec<String>,
    #[arg(long, conflicts_with = "state")]
    pub all_states: bool,
    /// Sort order, except with --search [default: the issue_sort setting, or priority]
    #[arg(long, conflicts_with = "search")]
    pub sort: Option<crate::config::IssueSort>,
    #[command(flatten)]
    pub filters: IssueFilters,
    /// Include archived issues (excluded by default)
    #[arg(long)]
    pub include_archived: bool,
    #[command(flatten)]
    pub output: IssueListOutput,
}

#[derive(Debug, Args)]
pub struct IssueListOutput {
    /// Print JSON
    #[arg(long, short)]
    pub json: bool,
    /// Show only these table columns, in the given comma-separated order
    #[arg(
        long,
        value_enum,
        value_delimiter = ',',
        value_name = "COLUMN,...",
        conflicts_with = "json"
    )]
    pub columns: Vec<IssueColumn>,
    /// Render each issue with a named row template (experimental)
    #[arg(long_help = concat!(
        "Render each issue on its own line with a name from [template-aliases].\n\n",
        "Experimental. Enable with --experimental-templates or with templates = true under ",
        "[experimental] in Linear config. This option may change or be removed in a minor release.\n\n",
        "The issue object has the fields shown by --json plus issue.project.url and issue.workspace_url_key ",
        "(from the issue URL, or none). Use format_issue_id(issue) for the configured ID label. ",
        "Use format_project_name(issue.project) for the configured project label. ",
        "Use literal tabs for tab-delimited fields.\n\nField names and types: ",
        env!("CARGO_PKG_REPOSITORY"), "/blob/main/docs/templating.md#issue-row-fields",
    ))]
    #[arg(long, value_name = "NAME", value_parser = NonBlank, conflicts_with_all = ["json", "columns"])]
    pub format: Option<String>,
    /// Do not page long output
    #[arg(long)]
    pub no_pager: bool,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, ValueEnum)]
pub enum IssueColumn {
    /// Priority glyph
    Priority,
    /// Formatted issue identifier and lifecycle marker
    Id,
    /// Team key
    Team,
    /// Issue title
    Title,
    /// Comma-separated label names
    Labels,
    /// Marker for an issue blocked by unfinished work
    Blocked,
    /// Estimated points
    Estimate,
    /// Cycle relative to the team's active cycle, or cycle number
    Cycle,
    /// Assignee initials
    Assignee,
    /// Workflow state name
    State,
    /// Time since the last update
    Updated,
}

const BULK_ISSUES_HELP: &str =
    "Act on several issue IDs at once instead of one (IDs only: not @git or @jj)";

/// How `@git` and `@jj` are read, for the help of commands that take them.
pub const ISSUE_REFERENCES: &str = "\
Issue references:
  Wherever a command takes an ISSUE (and for --parent and document
  --issue), `@git` and `@jj` read it from the repository instead. Nothing is read from the repository
  otherwise.
  @git  the first issue ID in the current git branch's name
  @jj   every issue named by the `Linear-issue` trailers of the changes in
        trunk()..@ (refused when trunk() is the root commit)
  The issues a reference names are printed on stderr before anything is
  sent. A command that acts on one issue refuses a reference that names
  several. In PowerShell, quote them: '@git'.";

#[derive(Debug, Args)]
pub struct IssueId {
    /// Issue ID like ENG-123, a URL, a number in the configured team, @git
    /// or @jj
    #[arg(value_name = "REF")]
    pub reference: IssueRef,
}

#[derive(Debug, Args)]
pub struct IssueTitle {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
}

/// The issue to start, and the picker's filters when none is named.
#[derive(Debug, Args)]
pub struct StartTarget {
    /// Issue ID like ENG-123, a URL, @git or @jj; asked for when omitted
    #[arg(value_name = "ISSUE")]
    pub issue_id: Option<IssueRef>,
    /// Team to pick from, and the team of a bare issue number (key, name, or
    /// ID); defaults to the configured team
    #[arg(long, value_parser = NonBlank)]
    pub team: Option<String>,
    /// Offer issues of every assignee in the picker
    #[arg(long, short = 'A')]
    pub all_assignees: bool,
    /// Offer only unassigned issues in the picker
    #[arg(long, short = 'U', conflicts_with = "all_assignees")]
    pub unassigned: bool,
}

#[derive(Debug, Args)]
pub struct IssueStart {
    #[command(flatten)]
    pub target: StartTarget,
    #[command(flatten)]
    pub hook: super::HookArgs,
    // `issue git start` takes these since 4.0; they are still parsed here so
    // that passing them says where they went.
    #[arg(long, short, hide = true, value_name = "REF")]
    pub from_ref: Option<String>,
    #[arg(long, short, hide = true)]
    pub branch: Option<String>,
}

#[derive(Debug, Args)]
pub struct IssueTransition {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct IssueGit {
    #[command(subcommand)]
    pub command: IssueGitCommand,
}

#[derive(Debug, Subcommand)]
pub enum IssueGitCommand {
    /// Create or switch to a git branch, then start the issue and report both results
    ///
    /// Runs these steps in order, printing one line on stdout for each as it
    /// is done:
    ///
    /// 1. Creates the branch Linear suggests for the issue (or --branch) from
    ///    --from-ref, which defaults to HEAD, and switches to it. If the local
    ///    branch exists, asks whether to switch to it or to create a suffixed
    ///    branch; switching leaves its history unchanged and does not use
    ///    --from-ref.
    ///
    /// 2. Moves the issue to its team's first started status, as `issue start`
    ///    does. An issue that is already started or closed keeps its status.
    ///
    /// The lines name the actual branch, the ref and commit it was created
    /// from or the checkout it replaced, and whether the Linear status
    /// changed:
    ///
    ///   ✓ Created and switched to git branch "eng-7" from "HEAD" (0123456789ab); previous branch: "main"
    ///   ✓ Moved Linear issue ENG-7 from "Todo" to "In Progress"
    ///
    /// If starting the issue fails, the branch stays and the lines already
    /// printed say what was done.
    ///
    /// Pre-write hooks on issue.update approve the status change before
    /// step 1, so a refusal or --dry-run leaves the repository alone. An
    /// issue that keeps its status runs no hook, and --dry-run only says so
    /// on stderr.
    #[command(verbatim_doc_comment)]
    Start(IssueGitStart),
}

#[derive(Debug, Args)]
pub struct IssueGitStart {
    #[command(flatten)]
    pub target: StartTarget,
    /// Git ref to create a new branch from; unused when switching to an existing branch [default: HEAD]
    #[arg(long, short, value_name = "REF", value_parser = NonBlank)]
    pub from_ref: Option<String>,
    /// Branch name to use instead of the one Linear suggests
    #[arg(long, short, value_parser = NonBlank)]
    pub branch: Option<String>,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct IssueJj {
    #[command(subcommand)]
    pub command: IssueJjCommand,
}

#[derive(Debug, Subcommand)]
pub enum IssueJjCommand {
    /// Describe a new or reused jj change, then start the issue and report both results
    ///
    /// Runs these steps in order, printing what it did on stdout as each is
    /// done:
    ///
    /// 1. Creates a new change on the current one (`jj new`), or reuses the
    ///    current change when it is empty and undescribed.
    ///
    /// 2. Writes "<ID> <issue title>" as that change's description, with
    ///    "Linear-issue: Fixes <ID>" and "Linear-issue-url: <URL>" trailers.
    ///    Keep the Linear-issue trailer when rewording if you want @jj to
    ///    find the issue. `@` stays on this change: run `jj new` before
    ///    editing to keep new edits out of it.
    ///    templates.commit_description customizes this text, shared with
    ///    `issue describe`. It must render nonblank text before any jj change
    ///    is prepared. A custom template must keep Linear-issue trailers to
    ///    retain @jj issue discovery. Only trailers actually written are reported.
    ///
    /// 3. Moves the issue to its team's first started status, as `issue start`
    ///    does. An issue that is already started or closed keeps its status.
    ///
    /// No bookmark is created and nothing is pushed. The lines name the full
    /// change ID, show the description and trailers written, and say whether
    /// the Linear status changed:
    ///
    ///   ✓ Created and switched to jj change <NEW> from <PREVIOUS>
    ///   ✓ Wrote jj change <NEW> description: "ENG-7 Fix the widget"
    ///   ✓ Wrote trailers (keep Linear-issue when rewording to use @jj):
    ///     Linear-issue: Fixes ENG-7
    ///     Linear-issue-url: https://linear.app/acme/issue/ENG-7/fix-the-widget
    ///   ✓ @ is now the described change; run jj new to edit in an empty change on top
    ///   ✓ Moved Linear issue ENG-7 from "Todo" to "In Progress"
    ///
    /// The first line is "✓ Reused empty, undescribed jj change <ID>" when
    /// the change is reused. If starting the issue fails, the change stays
    /// and the lines already printed say what was done.
    ///
    /// Pre-write hooks on issue.update approve the status change before
    /// step 1, so a refusal or --dry-run leaves the repository alone. An
    /// issue that keeps its status runs no hook, and --dry-run only says so
    /// on stderr.
    #[command(verbatim_doc_comment)]
    Start(IssueJjStart),
}

#[derive(Debug, Args)]
pub struct IssueJjStart {
    #[command(flatten)]
    pub target: StartTarget,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueView {
    /// Issue IDs like ENG-123, URLs, @git or @jj (which may name several)
    #[arg(value_name = "ISSUE", required = true)]
    pub issue_ids: Vec<IssueRef>,
    /// Open the issues in the browser
    #[arg(long, short)]
    pub web: bool,
    /// Open the issues in the Linear app
    #[arg(long, short)]
    pub app: bool,
    /// Leave out comments
    #[arg(long)]
    pub no_comments: bool,
    /// Include resolved comment threads
    #[arg(long)]
    pub show_resolved_threads: bool,
    /// Do not page long output
    #[arg(long)]
    pub no_pager: bool,
    /// Print JSON: an object for one issue, an array for multiple issues
    /// (counted after @git and @jj are read)
    #[arg(long, short)]
    pub json: bool,
    /// Keep remote image and file URLs instead of downloading them (and so
    /// draw no images inline)
    #[arg(long)]
    pub no_download: bool,
}

#[derive(Debug, Args)]
pub struct IssueHistory {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
    /// Leave out comments
    #[arg(long)]
    pub no_comments: bool,
    /// Do not page long output
    #[arg(long)]
    pub no_pager: bool,
    /// Print JSON: the issue with its `history` records and `comments`, each
    /// oldest first, in Linear's field names (`comments` is left out with
    /// --no-comments)
    #[arg(long, short)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct IssueUrl {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
}

#[derive(Debug, Args)]
pub struct IssueDescribe {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
    /// Write "References" instead of "Fixes" in the trailer
    #[arg(long, short, visible_alias = "ref")]
    pub references: bool,
}

/// Whatever followed a command that has moved or been removed.
#[derive(Debug, Args)]
pub struct Moved {
    #[arg(hide = true, trailing_var_arg = true, allow_hyphen_values = true)]
    pub rest: Vec<String>,
}

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct IssueGh {
    #[command(subcommand)]
    pub command: IssueGhCommand,
}

#[derive(Debug, Subcommand)]
pub enum IssueGhCommand {
    /// Open a GitHub pull request for one or more issues with gh
    ///
    /// Before `--` is what linear builds from the issues: the title and the
    /// body. Everything after `--` is passed to `gh pr create` as it is,
    /// after linear's --title and --body, so a flag given there wins.
    ///
    /// The title is --title exactly as given, or templates.pr_title. Its
    /// default is "<ID> <issue title>" for one issue and needs --title for
    /// several; a custom template can summarize several issues. The body is
    /// templates.pr_body, whose default is --body or --body-file, then a
    /// "Fixes ENG-1, ENG-2, and ENG-3" clause that Linear
    /// reads to close the issues on merge, then each issue URL on its own
    /// line. --references writes a non-closing "References <IDs>" clause
    /// instead. Repeated issues are included once, in the order first named,
    /// and every issue is fetched before gh runs. The issues are always
    /// named: IDs, or `@git` or `@jj` to read them from the repository.
    /// Both templates must render nonblank text before gh runs. --body and
    /// --body-file provide description data to the body template; a custom
    /// body template controls whether issue links are included.
    ///
    /// A --title or --body after `--` replaces linear's, issue links
    /// included. gh's own --template cannot be used, since linear always
    /// passes a body. See `gh pr create --help` for everything after `--`:
    ///
    ///   linear issue gh pr ENG-7 -- --draft --base main
    ///   linear issue gh pr ENG-7 -F body.md            # your own description
    ///   linear issue gh pr ENG-7 -- --editor           # edit it all before creating
    ///   linear issue gh pr ENG-7 -- --web              # finish in the browser
    ///   linear issue gh pr ENG-7 -- --reviewer alice
    ///
    /// linear itself never creates, moves or pushes a branch or bookmark.
    /// Without `-- --head`, gh opens the pull request from the current git
    /// branch, and in a terminal it may offer to push that branch, or to fork
    /// the repository, first. `-- --head <BRANCH>` names a branch that is
    /// already pushed and turns gh's pushing and forking off.
    ///
    /// From jj, push a bookmark first. @- assumes @ is an empty scratch
    /// change on top of the finished one; right after `issue jj start`, @ is
    /// the described change, so run `jj new` first (or push @):
    ///
    ///   branch=$(linear issue view ENG-7 --json | jq -r .branchName)
    ///   jj git push --named "$branch=@-"
    ///   linear issue gh pr ENG-7 -- --head "$branch"
    ///
    /// Later, `jj git push --bookmark "$branch"` updates the pull request.
    /// The bookmark follows a rewritten change on its own; after adding new
    /// commits on top, first run `jj bookmark move "$branch" --to @-`.
    ///
    /// Add --remote <REMOTE> to `jj git push` for a remote other than jj's
    /// default. Without a git checkout (a non-colocated jj repository), also
    /// pass `-- --repo OWNER/REPO`. For a fork, push the branch there and
    /// pass `-- --repo upstream/project --head alice:topic`.
    #[command(verbatim_doc_comment)]
    #[command(
        alias = "pr",
        override_usage = "linear issue gh pull-request [OPTIONS] <ISSUE>... [-- <GH_ARGS>...]",
        after_long_help = ISSUE_REFERENCES
    )]
    PullRequest(IssuePullRequest),
}

#[derive(Debug, Args)]
pub struct IssuePullRequest {
    /// Issue IDs like ENG-123, URLs, numbers in the configured team, @git or
    /// @jj (which may name several); at least one
    // Optional to clap only so that leaving it out can say how to name it.
    #[arg(value_name = "ISSUE")]
    pub issue_ids: Vec<IssueRef>,
    /// Title, used exactly as given; overrides templates.pr_title [default:
    /// "<ID> <issue title>" for one issue, --title required for several]
    #[arg(long, short, value_parser = NonBlank)]
    pub title: Option<String>,
    /// Markdown description for templates.pr_body; its default appends issue links
    #[arg(long, short, value_name = "TEXT", value_parser = NonBlank, conflicts_with = "body_file")]
    pub body: Option<String>,
    /// Read description data for templates.pr_body from a Markdown file (- for stdin)
    #[arg(long, short = 'F', value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub body_file: Option<TextSource>,
    /// Write a non-closing "References" clause instead of "Fixes"
    #[arg(long, short, visible_alias = "ref")]
    pub references: bool,
    /// Arguments for `gh pr create`, passed after linear's --title and
    /// --body, unchanged
    #[arg(last = true, value_name = "GH_ARGS")]
    pub gh_args: Vec<String>,
    // The 3.x flags that now go to gh after `--`; still parsed so that
    // using one says so.
    #[arg(long, hide = true, value_name = "BRANCH")]
    pub base: Option<String>,
    #[arg(long, hide = true)]
    pub draft: bool,
    #[arg(long, hide = true)]
    pub web: bool,
    #[arg(long, hide = true, value_name = "BRANCH")]
    pub head: Option<String>,
    // The 3.x template flags, retired with pr_template; still parsed so
    // that using one says what to use instead.
    #[arg(long, short = 'T', hide = true, value_name = "FILE")]
    pub template: Option<String>,
    #[arg(long, hide = true)]
    pub no_template: bool,
}

#[derive(Debug, Args)]
pub struct IssueArchive {
    /// Issue ID like ENG-123, a URL, @git or @jj; required unless a --bulk
    /// option is given
    #[arg(
        value_name = "ISSUE",
        conflicts_with_all = ["bulk", "bulk_file", "bulk_stdin"],
        required_unless_present_any = ["bulk", "bulk_file", "bulk_stdin"]
    )]
    pub issue_id: Option<IssueRef>,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub bulk: super::BulkArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueUnarchive {
    /// Issue ID like ENG-123, a URL, @git or @jj; required unless a --bulk
    /// option is given
    #[arg(
        value_name = "ISSUE",
        conflicts_with_all = ["bulk", "bulk_file", "bulk_stdin"],
        required_unless_present_any = ["bulk", "bulk_file", "bulk_stdin"]
    )]
    pub issue_id: Option<IssueRef>,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub bulk: super::BulkArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueDelete {
    /// Issue ID like ENG-123, a URL, @git or @jj; required unless a --bulk
    /// option is given
    #[arg(
        value_name = "ISSUE",
        conflicts_with_all = ["bulk", "bulk_file", "bulk_stdin"],
        required_unless_present_any = ["bulk", "bulk_file", "bulk_stdin"]
    )]
    pub issue_id: Option<IssueRef>,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub bulk: super::BulkArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueCreate {
    /// Issue title
    #[arg(long, short, value_parser = NonBlank)]
    pub title: Option<String>,
    /// Issue description, in Markdown
    #[arg(long, short)]
    pub description: Option<String>,
    /// Read the description from a Markdown file (- for stdin)
    #[arg(long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub description_file: Option<TextSource>,
    /// Team (key, name, or ID); defaults to the configured team
    #[arg(long, value_parser = NonBlank)]
    pub team: Option<String>,
    /// Assignee: a username, email, name, or @me
    #[arg(long, short, value_name = "USER")]
    pub assignee: Option<UserRef>,
    /// Delegate the issue to an agent: its username, email, name, or ID
    ///
    /// The delegate is an agent user working on the issue, separate from
    /// the assignee.
    #[arg(long, value_name = "AGENT")]
    pub delegate: Option<UserRef>,
    /// Workflow state, by name or type
    #[arg(long, short, value_parser = NonBlank)]
    pub state: Option<String>,
    /// Priority, by name or number (0 none, 1 urgent to 4 low)
    #[arg(long, short, ignore_case = true)]
    pub priority: Option<super::values::Priority>,
    /// Estimate, in points
    #[arg(long, value_name = "POINTS", value_parser = super::values::estimate, allow_negative_numbers = true)]
    pub estimate: Option<i32>,
    /// Label; repeat for several labels
    #[arg(long, short, value_parser = NonBlank)]
    pub label: Vec<String>,
    /// Due date (YYYY-MM-DD)
    #[arg(long, value_name = "DATE", value_parser = super::values::date)]
    pub due_date: Option<NaiveDate>,
    /// Parent issue: an ID like ENG-123, a URL, @git or @jj
    #[arg(long, value_name = "ISSUE")]
    pub parent: Option<IssueRef>,
    /// Project (ID, slug, or name)
    #[arg(long, value_parser = NonBlank)]
    pub project: Option<String>,
    /// Project milestone (ID, or name with --project)
    #[arg(long, value_parser = NonBlank)]
    pub milestone: Option<String>,
    /// Cycle: a name, number, `active`, `next`, `previous`, or an offset like
    /// +1 or -1
    #[arg(long, allow_negative_numbers = true, value_parser = NonBlank)]
    pub cycle: Option<String>,
    /// Start from this issue template (name or ID) instead of the team's default
    ///
    /// The team's templates and workspace templates are searched. The template
    /// fills in anything you do not pass: flags override it, --label adds to
    /// its labels, and --description replaces its body. With a template,
    /// --title is optional.
    #[arg(long, value_parser = NonBlank)]
    pub template: Option<String>,
    /// Do not apply the team's default template
    #[arg(long)]
    pub no_use_default_template: bool,
    /// Create the issue in the team's first started status, assigned to you
    #[arg(long, conflicts_with = "state")]
    pub start: bool,
    /// Ask for every field instead of taking them as flags
    ///
    /// Only --parent and --project can be combined with it.
    #[arg(long, short, conflicts_with_all = [
        "title", "description", "description_file", "team", "assignee", "delegate", "state", "priority",
        "estimate", "label", "due_date", "milestone", "cycle", "template", "start",
    ])]
    pub interactive: bool,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueUpdate {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
    /// New title
    #[arg(long, short, value_parser = NonBlank)]
    pub title: Option<String>,
    /// New description, in Markdown
    #[arg(long, short)]
    pub description: Option<String>,
    /// Read the new description from a Markdown file (- for stdin)
    #[arg(long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub description_file: Option<TextSource>,
    /// Move the issue to this team (key, name, or ID)
    #[arg(long, value_parser = NonBlank)]
    pub team: Option<String>,
    /// Assignee: a username, email, name, or @me
    #[arg(long, short, value_name = "USER")]
    pub assignee: Option<UserRef>,
    /// Remove the assignee
    #[arg(long)]
    pub unassign: bool,
    /// Delegate the issue to an agent: its username, email, name, or ID
    ///
    /// The delegate is an agent user working on the issue, separate from
    /// the assignee.
    #[arg(long, value_name = "AGENT")]
    pub delegate: Option<UserRef>,
    /// Remove the delegate
    #[arg(long, alias = "undelegate")]
    pub clear_delegate: bool,
    /// Workflow state, by name or type
    #[arg(long, short, value_parser = NonBlank)]
    pub state: Option<String>,
    /// Priority, by name or number (0 none, 1 urgent to 4 low)
    #[arg(long, short, ignore_case = true)]
    pub priority: Option<super::values::Priority>,
    /// Estimate, in points
    #[arg(long, value_name = "POINTS", value_parser = super::values::estimate, allow_negative_numbers = true)]
    pub estimate: Option<i32>,
    /// Remove the estimate
    #[arg(long)]
    pub clear_estimate: bool,
    /// Set the labels, replacing the current ones; repeatable
    #[arg(long, short, value_parser = NonBlank)]
    pub label: Vec<String>,
    /// Add a label, keeping the others; repeatable
    #[arg(long, value_name = "LABEL", value_parser = NonBlank)]
    pub add_label: Vec<String>,
    /// Remove a label, keeping the others; repeatable
    #[arg(long, value_name = "LABEL", value_parser = NonBlank)]
    pub remove_label: Vec<String>,
    /// Due date (YYYY-MM-DD)
    #[arg(long, value_name = "DATE", value_parser = super::values::date)]
    pub due_date: Option<NaiveDate>,
    /// Remove the due date
    #[arg(long)]
    pub clear_due_date: bool,
    /// Parent issue: an ID like ENG-123, a URL, @git or @jj
    #[arg(long, value_name = "ISSUE")]
    pub parent: Option<IssueRef>,
    /// Remove the parent
    #[arg(long)]
    pub clear_parent: bool,
    /// Project (ID, slug, or name)
    #[arg(long, value_parser = NonBlank)]
    pub project: Option<String>,
    /// Remove the issue from its project
    #[arg(long)]
    pub clear_project: bool,
    /// Project milestone (ID, or name within --project or the issue's project)
    #[arg(long, value_parser = NonBlank)]
    pub milestone: Option<String>,
    /// Remove the issue from its milestone
    #[arg(long)]
    pub clear_milestone: bool,
    /// Cycle: a name, number, `active`, `next`, `previous`, or an offset like
    /// +1 or -1
    #[arg(long, allow_negative_numbers = true, value_parser = NonBlank)]
    pub cycle: Option<String>,
    /// Remove the issue from its cycle
    #[arg(long)]
    pub clear_cycle: bool,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct IssueComment {
    #[command(subcommand)]
    pub command: IssueCommentCommand,
}

#[derive(Debug, Subcommand)]
pub enum IssueCommentCommand {
    /// Comment on an issue, or reply to a comment
    ///
    /// Images uploaded with --attach render inline.
    #[command(
        after_long_help = LINEAR_MARKDOWN,
        mut_arg("dry_run", |arg| arg.long_help(super::DRY_RUN_WITH_ATTACH))
    )]
    Add(IssueCommentAdd),
    /// List an issue's comments
    List(IssueCommentList),
    /// Edit a comment
    #[command(after_long_help = LINEAR_MARKDOWN)]
    Update(IssueCommentUpdate),
    /// Delete a comment
    Delete(IssueCommentDelete),
    /// Resolve comment threads
    ///
    /// Name each thread by its top-level comment's ID, as `issue comment list
    /// --json` shows it. A reply's ID is refused, and the error names its
    /// thread's top-level comment. Nothing is asked before resolving. A thread
    /// that is already resolved is left as it is, unless --with names a
    /// different reply.
    #[command(mut_arg("bulk", |arg| arg.help(BULK_COMMENTS_HELP).value_parser(super::values::comment_id)))]
    Resolve(IssueCommentResolve),
    /// Reopen resolved comment threads
    ///
    /// Name each thread by its top-level comment's ID, as `issue comment list
    /// --json` shows it. A reply's ID is refused, and the error names its
    /// thread's top-level comment. A thread that is already open is left as
    /// it is.
    #[command(
        visible_alias = "reopen",
        mut_arg("bulk", |arg| arg.help(BULK_COMMENTS_HELP).value_parser(super::values::comment_id))
    )]
    Unresolve(IssueCommentUnresolve),
}

const BULK_COMMENTS_HELP: &str = "More comment IDs; IDs from every source are combined";

#[derive(Debug, Args)]
pub struct IssueCommentAdd {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
    /// Comment text, in Markdown
    #[arg(long, short, value_name = "TEXT", value_parser = NonBlank)]
    pub body: Option<String>,
    /// Read the comment from a Markdown file (- for stdin)
    #[arg(long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub body_file: Option<TextSource>,
    /// Reply to this top-level comment (by ID)
    #[arg(long, short = 'p', visible_alias = "parent", value_name = "COMMENT", value_parser = super::values::parent_comment_id)]
    pub reply_to: Option<String>,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    /// ID for the new comment (a UUID you choose)
    #[arg(long, hide = true, value_name = "UUID", value_parser = NonBlank)]
    pub id: Option<String>,
    /// Upload a file and link it in the comment (images render inline); repeatable
    #[arg(long, short, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub attach: Vec<PathBuf>,
    /// Make uploaded files public instead of visible to workspace members only
    #[arg(long)]
    pub public: bool,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueCommentDelete {
    /// Comment ID
    #[arg(value_name = "COMMENT", value_parser = super::values::comment_id)]
    pub comment_id: String,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueCommentResolve {
    /// Top-level comment ID of each thread to resolve
    #[arg(value_name = "COMMENT", value_parser = super::values::comment_id)]
    pub comment_ids: Vec<String>,
    /// Record this reply as the one that resolved the thread (one thread only)
    #[arg(
        long = "with",
        visible_alias = "resolving-comment",
        value_name = "REPLY",
        value_parser = super::values::comment_id
    )]
    pub with: Option<String>,
    #[command(flatten)]
    pub bulk: super::BulkArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueCommentUnresolve {
    /// Top-level comment ID of each thread to reopen
    #[arg(value_name = "COMMENT", value_parser = super::values::comment_id)]
    pub comment_ids: Vec<String>,
    #[command(flatten)]
    pub bulk: super::BulkArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueCommentUpdate {
    /// Comment ID
    #[arg(value_name = "COMMENT", value_parser = super::values::comment_id)]
    pub comment_id: String,
    /// New text, in Markdown
    #[arg(long, short, value_name = "TEXT", value_parser = NonBlank)]
    pub body: Option<String>,
    /// Read the new text from a Markdown file (- for stdin)
    #[arg(long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub body_file: Option<TextSource>,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueCommentList {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
    /// Maximum number of comments to show (a number or `all`); with --resolved
    /// or --unresolved it counts the comments left, so it can cut a thread short
    #[arg(long, value_parser = super::limit::parse, default_value = "all")]
    pub limit: super::Limit,
    /// Show only resolved threads, with their replies
    #[arg(long, conflicts_with = "unresolved")]
    pub resolved: bool,
    /// Show only open threads, with their replies
    #[arg(long)]
    pub unresolved: bool,
    /// Print JSON
    #[arg(long, short)]
    pub json: bool,
    /// Do not page long output
    #[arg(long)]
    pub no_pager: bool,
}

#[derive(Debug, Args)]
pub struct IssueAttach {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
    /// File to upload
    #[arg(value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub filepath: PathBuf,
    /// Attachment title [default: the file name]
    #[arg(long, short, value_parser = NonBlank)]
    pub title: Option<String>,
    /// Also add a comment with this text, linked to the attachment
    #[arg(long, short, value_name = "TEXT", value_parser = NonBlank)]
    pub comment: Option<String>,
    /// Make the upload public instead of visible to workspace members only
    #[arg(long)]
    pub public: bool,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueLink {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
    /// URL to link (http:// or https://)
    #[arg(value_name = "URL", value_parser = NonBlank)]
    pub url: String,
    /// Link title
    #[arg(long, short, value_parser = NonBlank)]
    pub title: Option<String>,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct IssueRelation {
    #[command(subcommand)]
    pub command: IssueRelationCommand,
}

#[derive(Debug, Subcommand)]
pub enum IssueRelationCommand {
    /// Relate two issues
    Add(IssueRelationAdd),
    /// Remove a relation between two issues
    Delete(IssueRelationDelete),
    /// List an issue's relations
    List(IssueRelationList),
}

/// How one issue relates to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum RelationType {
    Blocks,
    BlockedBy,
    Related,
    Duplicate,
}

impl RelationType {
    pub fn spelling(self) -> &'static str {
        match self {
            Self::Blocks => "blocks",
            Self::BlockedBy => "blocked-by",
            Self::Related => "related",
            Self::Duplicate => "duplicate",
        }
    }
}

#[derive(Debug, Args)]
pub struct IssueRelationAdd {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
    /// How ISSUE relates to RELATED
    #[arg(value_name = "RELATION", ignore_case = true)]
    pub relation_type: RelationType,
    /// The other issue: an ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "RELATED")]
    pub related_issue_id: IssueRef,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueRelationDelete {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
    /// How ISSUE relates to RELATED
    #[arg(value_name = "RELATION", ignore_case = true)]
    pub relation_type: RelationType,
    /// The other issue: an ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "RELATED")]
    pub related_issue_id: IssueRef,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
    #[command(flatten)]
    pub hook: super::HookArgs,
}

#[derive(Debug, Args)]
pub struct IssueRelationList {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
}

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct IssueAgentSession {
    #[command(subcommand)]
    pub command: IssueAgentSessionCommand,
}

#[derive(Debug, Subcommand)]
pub enum IssueAgentSessionCommand {
    /// List an issue's agent sessions
    List(IssueAgentSessionList),
    /// Show an agent session and its activity
    #[command(alias = "v")]
    View(IssueAgentSessionView),
}

#[derive(Debug, Args)]
pub struct IssueAgentSessionList {
    /// Issue ID like ENG-123, a URL, @git or @jj
    #[arg(value_name = "ISSUE")]
    pub issue_id: IssueRef,
    /// Maximum number of sessions to show (a number or `all`)
    #[arg(long, value_parser = super::limit::parse, default_value = "all")]
    pub limit: super::Limit,
    /// Print JSON
    #[arg(long, short)]
    pub json: bool,
    /// Show only sessions with this status
    #[arg(long)]
    pub status: Option<super::AgentSessionStatus>,
}

#[derive(Debug, Args)]
pub struct IssueAgentSessionView {
    /// Agent session ID
    #[arg(value_name = "SESSION")]
    pub session_id: String,
    /// Print JSON
    #[arg(long, short)]
    pub json: bool,
    /// Do not page long output
    #[arg(long)]
    pub no_pager: bool,
}
