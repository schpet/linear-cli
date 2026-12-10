//! What `issue archive`, `issue unarchive` and `issue delete` share: one
//! issue or a bulk list, confirmed unless `--yes` is given.
use crate::cli::HookArgs;
use crate::cli::values::IssueRef;
use crate::client::{LinearClient, RequestError};
use crate::graphql::operations::common::IdVariables;
use crate::hook::{self, Approval, Batch, Op, Prepared};
use crate::{
    commands::bulk::{self, BulkInput, BulkResult, Found, Skipped, Verb},
    commands::outcome,
    commands::team_key::configured_team_key,
    ctx::Ctx,
    error::{Error, Result},
    graphql::operations::issue::*,
    refs::{self, WorkspaceScope},
};

pub struct Request<'a> {
    pub issue_id: Option<&'a IssueRef>,
    /// `--yes`: no prompt.
    pub yes: bool,
    pub bulk: BulkInput<'a>,
    pub hook: &'a HookArgs,
}

pub fn run(ctx: &Ctx, mode: Mode, request: &Request<'_>) -> Result<()> {
    mode.preflight(ctx, request.hook)?;
    if !request.yes && !request.hook.dry_run {
        ctx.require_tty("for confirmation", "--yes")?;
    }
    if request.bulk.requested() {
        return run_bulk(ctx, mode, request);
    }
    // clap requires an issue unless a bulk option is given.
    let input = request.issue_id.ok_or_else(|| {
        Error::invalid("Issue ID required").with_hint("Pass an issue ID, or several after --bulk.")
    })?;
    let identifier = match mode {
        Mode::Archive | Mode::Unarchive => super::require(ctx, input)?,
        Mode::Delete => super::resolve(ctx, input)?
            .ok_or_else(|| Error::not_found("Issue", &input.to_string()))?,
    };
    let client = ctx.client()?;
    let details = ctx.spin(true, single_details(client, &identifier))?;
    if mode.leaves(details.state) {
        let state = match mode {
            Mode::Unarchive => "neither archived nor deleted",
            Mode::Archive | Mode::Delete => "already archived",
        };
        return outcome::unchanged(
            ctx,
            request.hook.dry_run,
            &format!("Issue \"{}\" is {state}.\n", details.name()),
        );
    }
    let (title, done) = mode.action(details.state);
    let question = format!("{title} issue \"{}\"?", details.name());
    if !request.yes && !request.hook.dry_run && !ctx.confirm(&question, "--yes")? {
        return outcome::canceled(ctx);
    }
    let mut batch = Batch::new(ctx, request.hook)?;
    // The identifier Linear gives, not the one typed: a moved issue's old
    // identifier still finds it, but hooks see where it is now.
    let pending = Pending::add(&mut batch, mode, &details.identifier)?;
    let Some(approval) = batch.finish()? else {
        return Ok(());
    };
    ctx.spin(
        true,
        submit_single(client, &details.identifier, pending.approve(&approval)),
    )?;
    ctx.print(outcome::done(done, "issue", &details.name(), None))
}

fn run_bulk(ctx: &Ctx, mode: Mode, request: &Request<'_>) -> Result<()> {
    let ids = bulk::collect_ids(&request.bulk, &mut std::io::stdin().lock())?;
    // A bulk write is never widened by what the repository says.
    if let Some(reference) = ids.iter().find(|id| id.starts_with('@')) {
        return Err(Error::invalid(format!(
            "Bulk input takes issue IDs, not references like {reference}"
        ))
        .with_hint(
            "List the issue IDs, like ENG-123. To see what @git or @jj names, run `linear issue id @jj`.",
        ));
    }
    if ids.is_empty() {
        return Err(Error::new(format!(
            "No issue identifiers provided for bulk {}",
            mode.verb()
        )));
    }
    let scope = ctx.scope()?;
    let team = configured_team_key(ctx.options());
    let targets: Vec<_> = ids
        .into_iter()
        .map(|id| Target::prepare(id, team.as_deref(), &scope))
        .collect();
    let client = ctx.client()?;
    let (found, missing) = bulk::look_up(ctx, targets, |target| look_up_item(client, target, mode));
    let verb = Verb {
        present: mode.verb(),
        past: mode.past(),
    };
    ctx.eprint(bulk::preview(&found, &missing, "issue", verb))?;
    if found.is_empty() {
        return Err(bulk::none_found(&missing, "issues"));
    }
    let question = format!("{} {}?", mode.title(), bulk::count(found.len(), "issue"));
    if !request.yes && !request.hook.dry_run && !ctx.confirm(&question, "--yes")? {
        return outcome::canceled(ctx);
    }
    // An issue the mode leaves as it is proposes no write, so no hook runs
    // for it; nor does an issue already named, under another identifier.
    let mut proposed = std::collections::HashSet::new();
    let Some((items, approval)) = bulk::prepare(
        ctx,
        request.hook,
        found,
        &missing,
        "issue",
        |batch, listed| {
            (!mode.leaves(listed.state) && proposed.insert(listed.id.clone()))
                .then(|| Pending::add(batch, mode, &listed.id))
                .transpose()
        },
    )?
    else {
        return Ok(());
    };
    let items: Vec<_> = items
        .into_iter()
        .map(|(found, pending)| (found, pending.map(|pending| pending.approve(&approval))))
        .collect();
    let mut results = bulk::run(ctx, items, |(found, write)| {
        apply_item(client, found, write)
    })?;
    results.extend(missing.into_iter().map(BulkResult::from));
    bulk::report(ctx, &results, "issue", verb)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Archive,
    Unarchive,
    Delete,
}
impl Mode {
    /// Archiving an archived issue, or unarchiving one that is neither
    /// archived nor in the trash, sends nothing, so their hooks are checked
    /// once the write is proposed.
    fn preflight(self, ctx: &Ctx, args: &HookArgs) -> Result<()> {
        match self {
            Self::Archive => hook::preflight(ctx, args, &[], &[Op::IssueArchive]),
            Self::Unarchive => hook::preflight(ctx, args, &[], &[Op::IssueUnarchive]),
            Self::Delete => hook::preflight(ctx, args, &[Op::IssueDelete], &[]),
        }
    }
    const fn verb(self) -> &'static str {
        match self {
            Self::Archive => "archive",
            Self::Unarchive => "unarchive",
            Self::Delete => "delete",
        }
    }
    const fn past(self) -> &'static str {
        match self {
            Self::Archive => "archived",
            Self::Unarchive => "unarchived",
            Self::Delete => "deleted",
        }
    }
    const fn title(self) -> &'static str {
        match self {
            Self::Archive => "Archive",
            Self::Unarchive => "Unarchive",
            Self::Delete => "Delete",
        }
    }
    /// The question and outcome verbs for one issue. Linear's
    /// `issueUnarchive` also takes an issue out of the trash, so that is
    /// worded as a restore.
    const fn action(self, state: State) -> (&'static str, &'static str) {
        match (self, state.trashed) {
            (Self::Archive, _) => ("Archive", "Archived"),
            (Self::Unarchive, false) => ("Unarchive", "Unarchived"),
            (Self::Unarchive, true) => ("Restore", "Restored"),
            (Self::Delete, _) => ("Delete", "Deleted"),
        }
    }
    /// Whether this mode changes nothing on an issue: archiving an archived
    /// issue, or unarchiving one that is neither archived nor in the trash.
    /// Linear reports success for both, so they are answered without a request.
    const fn leaves(self, state: State) -> bool {
        match self {
            Self::Archive => state.archived,
            Self::Unarchive => !state.archived && !state.trashed,
            Self::Delete => false,
        }
    }
}
/// Whether an issue is archived and whether it is in the trash. Linear
/// normally archives a deleted issue too, but `trashed` alone marks it as
/// deleted, as `Lifecycle::of` reads it.
#[derive(Clone, Copy)]
struct State {
    archived: bool,
    trashed: bool,
}
enum ReferenceOutcome {
    Resolved(String),
    Unresolved,
    Failed(Error),
}
struct Target {
    original: String,
    reference: ReferenceOutcome,
}
impl Target {
    fn prepare(original: String, team: Option<&str>, scope: &WorkspaceScope<'_>) -> Self {
        let reference = match refs::prepare_issue_reference(&original, team, scope) {
            Ok(Some(id)) => ReferenceOutcome::Resolved(id),
            Ok(None) => ReferenceOutcome::Unresolved,
            Err(error) => ReferenceOutcome::Failed(error),
        };
        Self {
            original,
            reference,
        }
    }
}
struct Details {
    identifier: String,
    title: String,
    state: State,
}
impl Details {
    fn name(&self) -> String {
        format!("{}: {}", self.identifier, self.title)
    }
}
/// The issue's identifier, title, archive and trash state; `None` when it does not exist.
async fn summary(client: &LinearClient, id: &str) -> Result<Option<Details>, Error> {
    let data: GetIssueSummary = match client.query(IdVariables { id: id.to_owned() }).await {
        Ok(data) => data,
        Err(failure) if failure.is_not_found() => return Ok(None),
        Err(failure) => return Err(failure.into()),
    };
    Ok(data.issue.map(|issue| Details {
        identifier: issue.identifier,
        title: issue.title,
        state: State {
            archived: issue.archived_at.is_some(),
            trashed: issue.trashed == Some(true),
        },
    }))
}
async fn single_details(client: &LinearClient, id: &str) -> Result<Details, Error> {
    summary(client, id)
        .await?
        .ok_or_else(|| Error::not_found("Issue", id))
}
/// The write of one issue, through its hooks and waiting for the rest of
/// the command's.
enum Pending {
    Archive(hook::Pending<ArchiveIssue>),
    Unarchive(hook::Pending<UnarchiveIssue>),
    Delete(hook::Pending<DeleteIssue>),
}
/// The write of one issue, approved.
enum Write {
    Archive(Prepared<ArchiveIssue>),
    Unarchive(Prepared<UnarchiveIssue>),
    Delete(Prepared<DeleteIssue>),
}
impl Pending {
    /// Runs the hooks on `mode`'s write of issue `id`.
    fn add(batch: &mut Batch<'_>, mode: Mode, id: &str) -> Result<Self> {
        let variables = IdVariables { id: id.to_owned() };
        Ok(match mode {
            Mode::Archive => Self::Archive(batch.add::<ArchiveIssue>(variables)?),
            Mode::Unarchive => Self::Unarchive(batch.add::<UnarchiveIssue>(variables)?),
            Mode::Delete => Self::Delete(batch.add::<DeleteIssue>(variables)?),
        })
    }
    fn approve(self, approval: &Approval) -> Write {
        match self {
            Self::Archive(pending) => Write::Archive(pending.approve(approval)),
            Self::Unarchive(pending) => Write::Unarchive(pending.approve(approval)),
            Self::Delete(pending) => Write::Delete(pending.approve(approval)),
        }
    }
}
impl Write {
    const fn mode(&self) -> Mode {
        match self {
            Self::Archive(_) => Mode::Archive,
            Self::Unarchive(_) => Mode::Unarchive,
            Self::Delete(_) => Mode::Delete,
        }
    }
}
/// Sends `write`; `true` when Linear reports success.
async fn mutate(client: &LinearClient, write: Write) -> Result<bool, RequestError> {
    Ok(match write {
        Write::Archive(write) => {
            let data: ArchiveIssue = client.mutate(write).await?;
            data.issue_archive.success
        }
        Write::Unarchive(write) => {
            let data: UnarchiveIssue = client.mutate(write).await?;
            data.issue_unarchive.success
        }
        Write::Delete(write) => {
            let data: DeleteIssue = client.mutate(write).await?;
            data.issue_delete.success
        }
    })
}
async fn submit_single(client: &LinearClient, id: &str, write: Write) -> Result<(), Error> {
    let mode = write.mode();
    let success = mutate(client, write)
        .await
        .map_err(|failure| failure.or_not_found("Issue", id))?;
    if !success {
        return Err(Error::new(format!(
            "Linear did not {} the issue",
            mode.verb()
        )));
    }
    Ok(())
}
/// A listed issue: its identifier, and whether it is archived or in the trash.
struct Listed {
    id: String,
    state: State,
}

async fn look_up_item(
    client: &LinearClient,
    target: Target,
    mode: Mode,
) -> Result<Found<Listed>, Skipped> {
    let not_found = || Skipped::not_found(target.original.clone(), "Issue");
    let id = match target.reference {
        ReferenceOutcome::Resolved(id) => id,
        ReferenceOutcome::Unresolved => return Err(not_found()),
        ReferenceOutcome::Failed(error) => return Err(Skipped::failed(target.original, &error)),
    };
    match summary(client, &id).await {
        Ok(Some(details)) => Ok(Found {
            name: match (mode, details.state.archived, details.state.trashed) {
                (Mode::Archive, true, _) => format!("{} (already archived)", details.name()),
                (Mode::Unarchive, false, false) => {
                    format!("{} (not archived or deleted)", details.name())
                }
                (Mode::Unarchive, _, true) => format!("{} (in trash)", details.name()),
                (Mode::Archive, false, _) | (Mode::Unarchive, true, false) | (Mode::Delete, ..) => {
                    details.name()
                }
            },
            original: target.original,
            item: Listed {
                // Where the issue is now, as hooks see it.
                id: details.identifier.clone(),
                state: details.state,
            },
        }),
        Ok(None) => Err(not_found()),
        Err(error) => Err(Skipped::failed(target.original, &error)),
    }
}

/// Archives, unarchives or deletes one looked-up issue; an issue the mode
/// [leaves](Mode::leaves) as it is has no write, and succeeds with no
/// request.
async fn apply_item(
    client: &LinearClient,
    found: Found<Listed>,
    write: Option<Write>,
) -> BulkResult {
    let Some(write) = write else {
        return found.result(Ok(()));
    };
    let mode = write.mode();
    let outcome = match mutate(client, write).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(Error::new(format!("{} operation failed", mode.title()))),
        Err(failure) => Err(Error::from(failure)),
    };
    found.result(outcome)
}
