//! Project and initiative status updates: creation and shared table/JSON output.
use chrono::{DateTime, Local, Utc};
use serde::Serialize;

use crate::cli::project_update::{Health, StatusUpdateArgs, StatusUpdateEdit};
use crate::cli::values::TextSource;
use crate::client::LinearClient;
use crate::commands::relative_time::ago;
use crate::commands::table::{Cell, Column, Table};
use crate::commands::text_input;
use crate::commands::{comment_add, confirm, outcome};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::graphql::operations::initiative::InitiativeUpdateHealthType;
use crate::graphql::operations::project::ProjectUpdateHealthType;
use crate::graphql::operations::status_update::{
    CreateInitiativeUpdate, CreateProjectUpdate, GetInitiativeUpdateBody, GetProjectUpdateBody,
    InitiativeEditInput, InitiativeEditVariables, InitiativeHealthInput, InitiativeInput,
    InitiativePayload, InitiativeVariables, ProjectEditInput, ProjectEditVariables,
    ProjectHealthInput, ProjectInput, ProjectPayload, ProjectVariables, StatusUpdateIdVariables,
    UpdateInitiativeUpdate, UpdateProjectUpdate, UpdateUser,
};
use crate::platform::prompt::{Choice, Prompter, Text};
use crate::platform::style;
use crate::refs::{self, initiative::InitiativeReference, project::ProjectReference};

/// What a status update is posted to, as the user named it.
#[derive(Clone, Copy)]
pub enum Target<'a> {
    Project(&'a str),
    Initiative(&'a str),
}

enum Reference {
    Project(ProjectReference),
    Initiative(InitiativeReference),
}

/// The text `--body` or `--body-file` gives, if either does. An empty file
/// is an error.
fn explicit_body(body: Option<&str>, file: Option<&TextSource>) -> Result<Option<String>> {
    match (body, file) {
        (Some(body), _) => Ok(Some(body.to_owned())),
        (None, Some(source)) => {
            let body = text_input::read_source(source).map_err(|error| {
                Error::new(format!("Failed to read body file {source}: {error}")).with_source(error)
            })?;
            body.map(Some).ok_or_else(|| {
                Error::invalid(format!("Body file is empty: {source}"))
                    .with_hint("Write the update into the file, or use --body.")
            })
        }
        (None, None) => Ok(None),
    }
}

/// Posts a status update: content from the flags, piped stdin, the editor,
/// or (with `--interactive`) prompts, after the target is found.
pub fn create(ctx: &Ctx, target: Target<'_>, args: &StatusUpdateArgs) -> Result<()> {
    let terminal = ctx.interactive();
    let interactive = ctx.optional_prompts(args.interactive)?;
    let body = match explicit_body(args.body.as_deref(), args.body_file.as_ref())? {
        Some(body) => Some(body),
        None if !ctx.stdin_tty() => text_input::read_stdin(std::io::stdin().lock())?,
        None => None,
    };
    if body.as_deref().is_some_and(|body| body.trim().is_empty()) {
        return Err(Error::invalid("The update body is empty").with_hint(
            "Write the update with --body or --body-file, or pass neither to write it in your editor.",
        ));
    }
    if body.is_none() && !terminal {
        return Err(Error::invalid("No update body given")
            .with_hint("Pass --body or --body-file, or pipe the text on stdin."));
    }
    let (original, reference) = match target {
        Target::Project(original) => (
            original,
            Reference::Project(ProjectReference::parse(original, &ctx.scope()?)?),
        ),
        Target::Initiative(original) => (
            original,
            Reference::Initiative(InitiativeReference::parse(original, &ctx.scope()?)?),
        ),
    };
    let client = ctx.client()?;
    // Content typed on the terminal is confirmed, naming the target.
    let asks = !args.confirm.yes && (interactive || (body.is_none() && terminal));
    let (id, shown) = ctx.spin(true, async {
        let (id, shown) = match &reference {
            Reference::Project(reference) => {
                let id = refs::project::resolve(client, reference).await?;
                let shown = if asks {
                    Some(format!(
                        "project \"{}\"",
                        refs::project::name(client, &id).await?
                    ))
                } else {
                    None
                };
                (id, shown)
            }
            Reference::Initiative(reference) => {
                let id = refs::initiative::resolve(
                    client,
                    reference,
                    refs::initiative::Archived::Exclude,
                )
                .await?;
                let shown = if asks {
                    Some(format!(
                        "initiative \"{}\"",
                        refs::initiative::name(client, &id).await?
                    ))
                } else {
                    None
                };
                (id, shown)
            }
        };
        Ok::<_, Error>((id, shown))
    })?;
    let (body, health, typed) = if interactive {
        let (body, health) = prompt(ctx, &ctx.prompter()?, body, args.health)?;
        (body, health, true)
    } else if body.is_none() && terminal {
        ctx.eprint("Opening editor for the update content...\n")?;
        let Some(body) = text_input::edited_markdown(&ctx.edit_text("")?) else {
            ctx.eprint("No content entered.\n")?;
            return outcome::canceled(ctx);
        };
        let health = match args.health {
            Some(health) => Some(health),
            None => ask_health(&ctx.prompter()?)?,
        };
        (Some(body), health, true)
    } else {
        (body, args.health, false)
    };
    if typed
        && !confirm::proceed(
            ctx,
            args.confirm.yes,
            &format!(
                "Post this update to {}?",
                shown.as_deref().unwrap_or(original)
            ),
        )?
    {
        return Ok(());
    }
    let body = body.filter(|body| !body.trim().is_empty());
    let created = ctx.spin(true, submit(client, target, &id, body, health))?;
    let mut output = outcome::done(
        "Created",
        "status update for",
        created.name.as_deref().unwrap_or(original),
        Some(&created.url),
    );
    if let Some(health) = created.health {
        output.push_str(&format!("  Health: {}\n", health.label()));
    }
    ctx.print(output)
}

struct Created {
    name: Option<String>,
    health: Option<UpdateHealth>,
    url: String,
}

async fn submit(
    client: &LinearClient,
    target: Target<'_>,
    id: &str,
    body: Option<String>,
    health: Option<Health>,
) -> Result<Created> {
    let (success, created) = match target {
        Target::Project(_) => {
            let data: CreateProjectUpdate = client
                .mutate(ProjectVariables {
                    input: ProjectInput {
                        project_id: id.to_owned(),
                        body,
                        health: health.map(ProjectHealthInput::from),
                    },
                })
                .await
                .map_err(|failure| failure.into_create_error("status update"))?;
            let payload = data.project_update_create;
            let update = payload.project_update;
            (
                payload.success,
                Created {
                    name: update.project.map(|project| project.name),
                    health: update.health.as_ref().map(UpdateHealth::from),
                    url: update.url,
                },
            )
        }
        Target::Initiative(_) => {
            let data: CreateInitiativeUpdate = client
                .mutate(InitiativeVariables {
                    input: InitiativeInput {
                        initiative_id: id.to_owned(),
                        body,
                        health: health.map(InitiativeHealthInput::from),
                    },
                })
                .await
                .map_err(|failure| failure.into_create_error("status update"))?;
            let payload = data.initiative_update_create;
            let update = payload.initiative_update;
            (
                payload.success,
                Created {
                    name: update.initiative.map(|initiative| initiative.name),
                    health: update.health.as_ref().map(UpdateHealth::from),
                    url: update.url,
                },
            )
        }
    };
    if !success {
        return Err(Error::new("Linear did not create the status update"));
    }
    Ok(created)
}

impl From<Health> for ProjectHealthInput {
    fn from(health: Health) -> Self {
        match health {
            Health::OnTrack => Self::OnTrack,
            Health::AtRisk => Self::AtRisk,
            Health::OffTrack => Self::OffTrack,
        }
    }
}

impl From<Health> for InitiativeHealthInput {
    fn from(health: Health) -> Self {
        match health {
            Health::OnTrack => Self::OnTrack,
            Health::AtRisk => Self::AtRisk,
            Health::OffTrack => Self::OffTrack,
        }
    }
}

/// Which kind of status update an edit changes.
#[derive(Clone, Copy)]
pub enum Kind {
    Project,
    Initiative,
}

/// Edits a status update: what the flags give, else piped stdin, else the
/// current text in the editor. `--health` alone changes only the health.
pub fn edit(ctx: &Ctx, kind: Kind, args: &StatusUpdateEdit) -> Result<()> {
    let id = args.update_id.as_str();
    let body = match (
        explicit_body(args.body.as_deref(), args.body_file.as_ref())?,
        args.health,
    ) {
        (Some(body), _) => Some(body),
        (None, Some(_)) => None,
        (None, None) if !ctx.stdin_tty() => Some(
            text_input::read_stdin(std::io::stdin().lock())?.ok_or_else(|| {
                Error::invalid("No update body given")
                    .with_hint("Pass --body, --body-file or --health, or pipe the text on stdin.")
            })?,
        ),
        (None, None) => {
            if !ctx.interactive() {
                return Err(
                    ctx.missing_value("Nothing to update", "--body, --body-file or --health")
                );
            }
            let client = ctx.client()?;
            let existing = ctx.spin(true, existing_body(client, kind, id))?;
            match comment_add::write_in_editor(
                ctx,
                &existing,
                args.confirm.yes,
                "Save the edited update?",
            )? {
                Some(body) => Some(body),
                None => return Ok(()),
            }
        }
    };
    let client = ctx.client()?;
    let edited = ctx.spin(true, submit_edit(client, kind, id, body, args.health))?;
    let mut output = outcome::done(
        "Updated",
        "status update for",
        edited.name.as_deref().unwrap_or(id),
        Some(&edited.url),
    );
    if let Some(health) = edited.health {
        output.push_str(&format!("  Health: {}\n", health.label()));
    }
    ctx.print(output)
}

async fn existing_body(client: &LinearClient, kind: Kind, id: &str) -> Result<String> {
    let variables = StatusUpdateIdVariables { id: id.to_owned() };
    let found = match kind {
        Kind::Project => client
            .query::<GetProjectUpdateBody, _>(variables)
            .await
            .map(|data| data.project_update.body),
        Kind::Initiative => client
            .query::<GetInitiativeUpdateBody, _>(variables)
            .await
            .map(|data| data.initiative_update.body),
    };
    found.map_err(|failure| failure.or_not_found("Status update", id))
}

async fn submit_edit(
    client: &LinearClient,
    kind: Kind,
    id: &str,
    body: Option<String>,
    health: Option<Health>,
) -> Result<Created> {
    let sent = match kind {
        Kind::Project => client
            .mutate::<UpdateProjectUpdate, _>(ProjectEditVariables {
                id: id.to_owned(),
                input: ProjectEditInput {
                    body,
                    health: health.map(ProjectHealthInput::from),
                },
            })
            .await
            .map(|data| project_result(data.project_update_update)),
        Kind::Initiative => client
            .mutate::<UpdateInitiativeUpdate, _>(InitiativeEditVariables {
                id: id.to_owned(),
                input: InitiativeEditInput {
                    body,
                    health: health.map(InitiativeHealthInput::from),
                },
            })
            .await
            .map(|data| initiative_result(data.initiative_update_update)),
    };
    let (success, edited) = sent.map_err(|failure| {
        let uncertain = failure.outcome_unknown();
        let mut error = failure.or_not_found("Status update", id);
        if uncertain {
            error.push_message("; the status update may already be updated");
        }
        error
    })?;
    if !success {
        return Err(Error::new("Linear did not update the status update"));
    }
    Ok(edited)
}

fn project_result(payload: ProjectPayload) -> (bool, Created) {
    let update = payload.project_update;
    (
        payload.success,
        Created {
            name: update.project.map(|project| project.name),
            health: update.health.as_ref().map(UpdateHealth::from),
            url: update.url,
        },
    )
}

fn initiative_result(payload: InitiativePayload) -> (bool, Created) {
    let update = payload.initiative_update;
    (
        payload.success,
        Created {
            name: update.initiative.map(|initiative| initiative.name),
            health: update.health.as_ref().map(UpdateHealth::from),
            url: update.url,
        },
    )
}

/// Asks for the health and the content the flags left out.
fn prompt(
    ctx: &Ctx,
    prompter: &Prompter<'_>,
    body: Option<String>,
    health: Option<Health>,
) -> Result<(Option<String>, Option<Health>)> {
    let health = match health {
        Some(health) => Some(health),
        None => ask_health(prompter)?,
    };
    if body.is_some() {
        return Ok((body, health));
    }
    let method = prompter.select(
        "Content:",
        vec![
            Choice::new("Skip (no content)", Content::Skip),
            Choice::new("Enter inline", Content::Inline),
            Choice::new("Open editor", Content::Editor),
            Choice::new("Read from file", Content::File),
        ],
    )?;
    let body = match method {
        Content::Skip => None,
        Content::Inline => {
            text_input::edited_body(&prompter.text(Text::new("Content (markdown):"))?)
        }
        Content::File => {
            let path = prompter.text(Text::new("File path:").required())?;
            text_input::read_text_file(&path).map_err(|error| {
                Error::new(format!("Failed to read {path}: {error}")).with_source(error)
            })?
        }
        Content::Editor => {
            let body = text_input::edited_markdown(&ctx.edit_text("")?);
            if let Some(body) = &body {
                ctx.eprint(format!(
                    "Content entered ({} characters)\n",
                    body.chars().count()
                ))?;
            }
            body
        }
    };
    Ok((body, health))
}

/// The health of a new update. Linear has no "no health" for an update, so
/// there is no skip; on track, its default, comes first.
fn ask_health(prompter: &Prompter<'_>) -> Result<Option<Health>> {
    let health = prompter.select(
        "Health:",
        vec![
            Choice::new("On Track", Health::OnTrack),
            Choice::new("At Risk", Health::AtRisk),
            Choice::new("Off Track", Health::OffTrack),
        ],
    )?;
    Ok(Some(health))
}

/// Where prompted content comes from.
enum Content {
    Skip,
    Inline,
    Editor,
    File,
}

/// A status update's health as Linear reports it.
pub enum UpdateHealth {
    OnTrack,
    AtRisk,
    OffTrack,
    /// A health value newer than this program, shown as Linear spells it.
    Other(String),
}

impl UpdateHealth {
    /// A table cell for `health`, colored by how the work is going; `-`
    /// when there is none.
    pub fn cell(health: Option<Self>) -> Cell {
        match health {
            Some(health) => {
                let label = health.label().to_owned();
                Cell::styled(label, move |text, on| health.paint(text, on))
            }
            None => Cell::from("-"),
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::OnTrack => "On Track",
            Self::AtRisk => "At Risk",
            Self::OffTrack => "Off Track",
            Self::Other(value) => value,
        }
    }

    fn paint(&self, text: &str, color: bool) -> String {
        match self {
            Self::OnTrack => style::green(text, color),
            Self::AtRisk => style::yellow(text, color),
            Self::OffTrack => style::red(text, color),
            Self::Other(_) => text.to_owned(),
        }
    }
}

impl From<&ProjectUpdateHealthType> for UpdateHealth {
    fn from(health: &ProjectUpdateHealthType) -> Self {
        match health {
            ProjectUpdateHealthType::OnTrack => Self::OnTrack,
            ProjectUpdateHealthType::AtRisk => Self::AtRisk,
            ProjectUpdateHealthType::OffTrack => Self::OffTrack,
            ProjectUpdateHealthType::Unknown(value) => Self::Other(value.clone()),
        }
    }
}

impl From<&InitiativeUpdateHealthType> for UpdateHealth {
    fn from(health: &InitiativeUpdateHealthType) -> Self {
        match health {
            InitiativeUpdateHealthType::OnTrack => Self::OnTrack,
            InitiativeUpdateHealthType::AtRisk => Self::AtRisk,
            InitiativeUpdateHealthType::OffTrack => Self::OffTrack,
            InitiativeUpdateHealthType::Unknown(value) => Self::Other(value.clone()),
        }
    }
}

/// The fields returned by both status-update list commands.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct JsonUpdate<'a> {
    pub(super) id: &'a cynic::Id,
    pub(super) body: &'a str,
    pub(super) health: Option<&'a str>,
    pub(super) url: &'a str,
    pub(super) created_at: &'a crate::graphql::scalars::DateTime,
    pub(super) user: Option<JsonUser<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct JsonUser<'a> {
    name: &'a str,
    display_name: &'a str,
}

impl<'a> From<&'a UpdateUser> for JsonUser<'a> {
    fn from(user: &'a UpdateUser) -> Self {
        Self {
            name: &user.name,
            display_name: &user.display_name,
        }
    }
}

pub(super) fn author(user: Option<&UpdateUser>) -> &str {
    user.map_or("", |user| {
        if user.display_name.is_empty() {
            &user.name
        } else {
            &user.display_name
        }
    })
}

/// One status update in a `list` table.
pub struct Row<'a> {
    pub health: Option<UpdateHealth>,
    pub created_at: DateTime<Utc>,
    pub author: &'a str,
    pub body: &'a str,
}

/// Status updates as a table, newest first as Linear returns them, with the
/// content collapsed to one line.
pub fn table(rows: Vec<Row<'_>>, now: DateTime<Utc>) -> Table {
    let mut table = Table::new([
        Column::fixed("DATE"),
        Column::fixed("HEALTH"),
        Column::fixed("AUTHOR").droppable(1),
        Column::flexible("UPDATE"),
    ]);
    for row in rows {
        table.row([
            Cell::styled(ago(row.created_at, now, &Local), style::gray),
            UpdateHealth::cell(row.health),
            Cell::from(if row.author.is_empty() {
                "-"
            } else {
                row.author
            }),
            Cell::from(row.body.split_whitespace().collect::<Vec<_>>().join(" ")),
        ]);
    }
    table
}
