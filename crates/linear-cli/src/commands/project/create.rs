//! `project create`: fields from flags or prompts, then one mutation, then
//! the optional initiative link.
use chrono::NaiveDate;

use super::common;
use crate::cli::project::{ProjectCreate, Status};
use crate::cli::values::{self, Priority};
use crate::client::LinearClient;
use crate::commands::outcome;
use crate::commands::team_key::configured_team_key;
use crate::commands::{confirm, lookup_prompt};
use crate::ctx::Ctx;
use crate::error::{Error, Failure, Result, ResultExt};
use crate::graphql::operations::initiative::{
    AddProjectToInitiative, AddVariables, InitiativeToProjectCreateInput,
};
use crate::graphql::operations::project::ProjectStatusType;
use crate::graphql::operations::project::{
    CreateProject, CreateProjectVariables, CreatedProject, ProjectCreateInput,
};
use crate::graphql::scalars::TimelessDate;
use crate::hook::{Batch, Op, Prepared};
use crate::platform::prompt::{Choice, Prompter, Text};
use crate::platform::style;
use crate::refs::{self, initiative::InitiativeReference, team::ResolvedTeam, user::UserChoice};

pub fn run(ctx: &Ctx, args: &ProjectCreate) -> Result<()> {
    create(ctx, args).context("Failed to create project")
}

/// The fields the prompts can fill in.
struct Draft {
    name: Option<String>,
    description: Option<String>,
    teams: Vec<String>,
    status: Option<StatusChoice>,
    lead: Option<UserChoice>,
    start_date: Option<NaiveDate>,
    target_date: Option<NaiveDate>,
}

enum StatusChoice {
    /// The first status of this kind (from `--status`).
    Kind(Status),
    /// A status picked at the prompt.
    Id(String),
}

fn create(ctx: &Ctx, args: &ProjectCreate) -> Result<()> {
    let ops: &[Op] = match &args.initiative {
        Some(_) => &[Op::ProjectCreate, Op::InitiativeProjectCreate],
        None => &[Op::ProjectCreate],
    };
    crate::hook::preflight(ctx, &args.hook, ops, &[])?;
    let fields = &args.fields;
    let description = common::description(fields)?;
    let content = common::content(fields)?;
    common::plain_references(&args.label, "a project label name")?;
    common::plain_references(&args.template, "a template name or UUID")?;
    let scope = ctx.scope()?;
    let initiative = match args.initiative.as_deref() {
        Some(original) => Some((original, InitiativeReference::parse(original, &scope)?)),
        None => None,
    };
    let optional = ctx.optional_prompts(args.interactive)?;
    let configured_team = configured_team_key(ctx.options());
    let missing = fields.name.is_none() || (args.team.is_empty() && configured_team.is_none());
    let interactive = ctx.interactive() && (missing || optional);
    let mut draft = Draft {
        name: fields.name.clone(),
        description,
        teams: args.team.clone(),
        status: fields.status.map(StatusChoice::Kind),
        lead: fields.lead.clone().map(UserChoice::Given),
        start_date: fields.start_date,
        target_date: fields.target_date,
    };
    if interactive {
        ctx.eprint("\nCreate a new project\n\n")?;
        prompt(
            ctx,
            &ctx.prompter()?,
            &mut draft,
            fields.description_file.is_some(),
            optional,
        )?;
    }
    let name = draft
        .name
        .ok_or_else(|| Error::invalid("Project name is required").with_hint("Pass --name."))?;
    let teams = if draft.teams.is_empty() {
        vec![configured_team.ok_or_else(|| {
            Error::invalid("At least one team is required")
                .with_hint("Pass --team, or run `linear config` to set a default team.")
        })?]
    } else {
        draft.teams
    };
    let teams = common::prepare_teams(&teams, &scope)?;
    let question = format!("Create project \"{name}\"?");
    if interactive && !confirm::proceed(ctx, args.confirm.yes, &args.hook, &question)? {
        return Ok(());
    }
    let client = ctx.client()?;
    let (input, link) = ctx.spin(!args.json, async {
        let team_ids: Vec<_> = common::teams(client, &teams)
            .await?
            .into_iter()
            .map(|team| team.id)
            .collect();
        let initiative_id = match &initiative {
            Some((original, reference)) => Some((
                *original,
                refs::initiative::resolve(client, reference, refs::initiative::Archived::Exclude)
                    .await?,
            )),
            None => None,
        };
        let template_id = match &args.template {
            Some(template) => Some(common::template(client, template, &team_ids).await?),
            None => None,
        };
        let lead_id = match draft.lead {
            Some(lead) => Some(lead.id(client, "Lead").await?),
            None => None,
        };
        let status_id = match draft.status {
            Some(StatusChoice::Kind(status)) => Some(common::status_id(client, status).await?),
            Some(StatusChoice::Id(id)) => Some(id),
            None => None,
        };
        let label_ids: Vec<_> = common::labels(client, &args.label)
            .await?
            .into_iter()
            .map(|label| label.id)
            .collect();
        let mut member_ids = Vec::new();
        for member in &args.member {
            member_ids.push(refs::user::resolve(client, member, "User").await?);
        }
        // The project's ID is chosen here when it is to be linked, so the
        // link's hooks can see it before the project exists.
        let link = match initiative_id {
            Some((original, initiative_id)) => {
                let project_id = refs::new_v4().map_err(|error| {
                    Error::new("Could not choose an ID for the new project").with_source(error)
                })?;
                Some((original, initiative_id, project_id))
            }
            None => None,
        };
        let input = ProjectCreateInput {
            id: link.as_ref().map(|(_, _, project_id)| project_id.clone()),
            name,
            team_ids,
            description: draft.description,
            content,
            lead_id,
            status_id,
            start_date: draft.start_date.map(TimelessDate::from),
            target_date: draft.target_date.map(TimelessDate::from),
            priority: fields.priority.map(Priority::number),
            label_ids: (!label_ids.is_empty()).then_some(label_ids),
            member_ids: (!member_ids.is_empty()).then_some(member_ids),
            icon: args.icon.clone(),
            color: args.color.clone().map(String::from),
            template_id,
        };
        Ok::<_, Error>((input, link))
    })?;
    // The project, then its link, pass their hooks before either is sent.
    let mut batch = Batch::new(ctx, &args.hook)?;
    let create = batch.add::<CreateProject>(CreateProjectVariables { input })?;
    let link = match link {
        Some((original, initiative_id, _)) => {
            // The ID the project's hooks left it with.
            let project_id = create.variables().input.id.clone().ok_or_else(|| {
                Error::new("A hook removed the new project's `id`, which its initiative link needs")
            })?;
            let variables = AddVariables {
                input: InitiativeToProjectCreateInput {
                    initiative_id,
                    project_id: project_id.clone(),
                    sort_order: None,
                },
            };
            Some((
                original,
                project_id,
                batch.add::<AddProjectToInitiative>(variables)?,
            ))
        }
        None => None,
    };
    let Some(approval) = batch.finish()? else {
        return Ok(());
    };
    let (project, linked) = ctx.spin(!args.json, async {
        let project = submit(client, create.approve(&approval)).await?;
        // The project exists now: a failed link is reported, not fatal to the output.
        let linked = match link {
            Some((original, chosen, pending)) => Some((
                original,
                self::link(client, &project, &chosen, pending.approve(&approval)).await,
            )),
            None => None,
        };
        Ok::<_, Error>((project, linked))
    })?;
    if args.json {
        ctx.print(crate::commands::json::render(&project))?;
    } else {
        ctx.print(outcome::done(
            "Created",
            "project",
            &project.name,
            Some(&project.url),
        ))?;
    }
    let Some((initiative, linked)) = linked else {
        return Ok(());
    };
    match linked {
        Ok(()) if args.json => Ok(()),
        Ok(()) => ctx.print(outcome::done(
            "Added",
            "project to initiative",
            initiative,
            None,
        )),
        Err(error) => {
            let color = ctx.terminal().stderr_color();
            ctx.eprint(format!(
                "{}\n{}\n",
                style::red(
                    &format!("✗ Failed to add the project to initiative {initiative}: {error}"),
                    color
                ),
                style::gray(
                    &format!(
                        "Run `linear project update {} --add-initiative {initiative}` to retry.",
                        project.slug_id
                    ),
                    color
                ),
            ))?;
            Err(Error::reported(error.failure().unwrap_or(Failure::General)))
        }
    }
}

async fn submit(client: &LinearClient, write: Prepared<CreateProject>) -> Result<CreatedProject> {
    let result: CreateProject = client
        .mutate(write)
        .await
        .map_err(|failure| failure.into_create_error("project"))?;
    let payload = result.project_create;
    match payload.project {
        Some(project) if payload.success => Ok(project),
        Some(_) | None => Err(Error::new("Linear did not create the project")),
    }
}

/// Sends the approved link of the new `project`, whose hooks saw it as the
/// project with ID `chosen`; a project Linear gave another ID is not linked.
async fn link(
    client: &LinearClient,
    project: &CreatedProject,
    chosen: &str,
    write: Prepared<AddProjectToInitiative>,
) -> Result<()> {
    let created = project.id.inner();
    if !created.eq_ignore_ascii_case(chosen) {
        return Err(Error::new(format!(
            "Linear created the project as {created}, not as the ID {chosen} its link was checked for, so it was not linked"
        )));
    }
    let result: AddProjectToInitiative = client.mutate(write).await?;
    if result.initiative_to_project_create.success {
        Ok(())
    } else {
        Err(Error::new("Linear rejected the link"))
    }
}

/// The team picker's choices (by key) and the configured team's position.
fn team_choices(
    teams: Vec<ResolvedTeam>,
    configured: Option<String>,
) -> Result<(Vec<Choice<String>>, usize)> {
    if teams.is_empty() {
        return Err(refs::team::none_accessible());
    }
    let start = teams
        .iter()
        .position(|team| Some(&team.key) == configured.as_ref())
        .unwrap_or(0);
    let choices = teams
        .into_iter()
        .map(|team| Choice::new(format!("{} ({})", team.name, team.key), team.key))
        .collect();
    Ok((choices, start))
}

/// Asks for the name and team when they are missing (a configured team
/// counts), and with `optional` for every other field the flags left out.
fn prompt(
    ctx: &Ctx,
    prompter: &Prompter<'_>,
    draft: &mut Draft,
    description_file: bool,
    optional: bool,
) -> Result<()> {
    if draft.name.is_none() {
        draft.name = Some(prompter.text(Text::new("Name:").required())?);
    }
    let default_team = configured_team_key(ctx.options());
    if draft.teams.is_empty() && (optional || default_team.is_none()) {
        let teams = ctx.spin(true, refs::team::fetch_all(ctx.client()?))?;
        let (choices, start) = team_choices(teams, default_team)?;
        draft.teams = vec![prompter.select_from("Team:", choices, start)?];
    }
    if !optional {
        return Ok(());
    }
    if draft.description.is_none() && !description_file {
        let description = prompter.text(Text::new("Description (optional):"))?;
        draft.description = (!description.is_empty()).then_some(description);
    }
    if draft.status.is_none() {
        let statuses = ctx.spin(true, common::statuses(ctx.client()?))?;
        if !statuses.is_empty() {
            let start = statuses
                .iter()
                .position(|status| status.status_type == ProjectStatusType::Planned)
                .unwrap_or(0);
            let choices = statuses
                .into_iter()
                .map(|status| Choice::new(status.name, status.id.into_inner()))
                .collect();
            let status = prompter.select_from("Status:", choices, start)?;
            draft.status = Some(StatusChoice::Id(status));
        }
    }
    if draft.lead.is_none() {
        draft.lead = lookup_prompt::ask_user(
            ctx,
            prompter,
            "Lead (username, email, or @me; optional):",
            "Lead",
        )?
        .map(UserChoice::Found);
    }
    for (field, message) in [
        (&mut draft.start_date, "Start date (YYYY-MM-DD, optional):"),
        (
            &mut draft.target_date,
            "Target date (YYYY-MM-DD, optional):",
        ),
    ] {
        if field.is_none() {
            *field = prompter.parsed(Text::new(message), &values::date)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::team_choices;
    use crate::refs::team::ResolvedTeam;

    #[test]
    fn no_accessible_teams_is_an_error_not_an_empty_picker() {
        let Err(error) = team_choices(Vec::new(), Some("ENG".to_owned())) else {
            panic!("an empty team list must not reach the picker");
        };
        assert_eq!(
            error.message(),
            "This workspace has no teams you can access"
        );
        assert!(error.hint().is_some());
    }

    #[test]
    fn the_picker_starts_on_the_configured_team() {
        let team = |key: &str| ResolvedTeam {
            id: format!("id-{key}"),
            key: key.to_owned(),
            name: key.to_owned(),
        };
        let (choices, start) =
            team_choices(vec![team("A"), team("ENG")], Some("ENG".to_owned())).expect("teams");
        assert_eq!(choices.len(), 2);
        assert_eq!(start, 1);
    }
}
