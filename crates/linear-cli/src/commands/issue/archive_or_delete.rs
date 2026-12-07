//! What `issue archive`, `issue unarchive` and `issue delete` share: one
//! issue or a bulk list, confirmed unless `--yes` is given.
use crate::cli::values::IssueRef;
use crate::client::{LinearClient, RequestError};
use crate::graphql::operations::common::IdVariables;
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
}

pub fn run(ctx: &Ctx, mode: Mode, request: &Request<'_>) -> Result<()> {
    if !request.yes {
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
    if mode.leaves(details.archived) {
        let state = match mode {
            Mode::Unarchive => "not archived",
            Mode::Archive | Mode::Delete => "already archived",
        };
        return ctx.print(format!("Issue \"{}\" is {state}.\n", details.name()));
    }
    let (title, done) = mode.action(details.trashed);
    let question = format!("{title} issue \"{}\"?", details.name());
    if !request.yes && !ctx.confirm(&question, "--yes")? {
        return outcome::canceled(ctx);
    }
    ctx.spin(true, submit_single(client, &identifier, mode))?;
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
    if !request.yes && !ctx.confirm(&question, "--yes")? {
        return outcome::canceled(ctx);
    }
    let mut results = bulk::run(ctx, found, |found| apply_item(client, found, mode))?;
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
    const fn action(self, trashed: bool) -> (&'static str, &'static str) {
        match (self, trashed) {
            (Self::Archive, _) => ("Archive", "Archived"),
            (Self::Unarchive, false) => ("Unarchive", "Unarchived"),
            (Self::Unarchive, true) => ("Restore", "Restored"),
            (Self::Delete, _) => ("Delete", "Deleted"),
        }
    }
    /// Whether this mode changes nothing on an issue: archiving an archived
    /// issue, or unarchiving one that is not archived. Linear reports success
    /// for both, so they are answered without a request.
    const fn leaves(self, archived: bool) -> bool {
        match self {
            Self::Archive => archived,
            Self::Unarchive => !archived,
            Self::Delete => false,
        }
    }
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
    archived: bool,
    trashed: bool,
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
        archived: issue.archived_at.is_some(),
        trashed: issue.trashed == Some(true),
    }))
}
async fn single_details(client: &LinearClient, id: &str) -> Result<Details, Error> {
    summary(client, id)
        .await?
        .ok_or_else(|| Error::not_found("Issue", id))
}
/// Archives, unarchives or deletes issue `id`; `true` when Linear reports success.
async fn mutate(client: &LinearClient, id: &str, mode: Mode) -> Result<bool, RequestError> {
    let variables = IdVariables { id: id.to_owned() };
    Ok(match mode {
        Mode::Archive => {
            let data: ArchiveIssue = client.mutate(variables).await?;
            data.issue_archive.success
        }
        Mode::Unarchive => {
            let data: UnarchiveIssue = client.mutate(variables).await?;
            data.issue_unarchive.success
        }
        Mode::Delete => {
            let data: DeleteIssue = client.mutate(variables).await?;
            data.issue_delete.success
        }
    })
}
async fn submit_single(client: &LinearClient, id: &str, mode: Mode) -> Result<(), Error> {
    let success = mutate(client, id, mode)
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
/// A listed issue: its identifier, and whether it is archived.
struct Listed {
    id: String,
    archived: bool,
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
            name: match (mode, details.archived, details.trashed) {
                (Mode::Archive, true, _) => format!("{} (already archived)", details.name()),
                (Mode::Unarchive, false, _) => format!("{} (not archived)", details.name()),
                (Mode::Unarchive, true, true) => format!("{} (in trash)", details.name()),
                (Mode::Archive, false, _) | (Mode::Unarchive, true, false) | (Mode::Delete, ..) => {
                    details.name()
                }
            },
            original: target.original,
            item: Listed {
                id,
                archived: details.archived,
            },
        }),
        Ok(None) => Err(not_found()),
        Err(error) => Err(Skipped::failed(target.original, &error)),
    }
}

/// Archives, unarchives or deletes one looked-up issue; an issue the mode
/// [leaves](Mode::leaves) as it is succeeds with no request.
async fn apply_item(client: &LinearClient, found: Found<Listed>, mode: Mode) -> BulkResult {
    if mode.leaves(found.item.archived) {
        return found.result(Ok(()));
    }
    let outcome = match mutate(client, &found.item.id, mode).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(Error::new(format!("{} operation failed", mode.title()))),
        Err(failure) => Err(Error::from(failure)),
    };
    found.result(outcome)
}
