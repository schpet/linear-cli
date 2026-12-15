//! `label create`: a workspace or team label, from flags or prompts.
use super::lookup;
use crate::cli::label::LabelCreate;
use crate::commands::color;
use crate::commands::confirm;
use crate::commands::team_key::configured_team_key;
use crate::ctx::Ctx;
use crate::error::{Error, Result, ResultExt};
use crate::graphql::operations::label::{
    CreateIssueLabel, CreateIssueLabelVariables, IssueLabelCreateInput,
};
use crate::hook::Op;
use crate::platform::prompt::{Choice, Prompter, Text};
use crate::refs::{self, team::ResolvedTeam, team::TeamReference};

/// Where the label lives.
enum Team {
    Workspace,
    /// A `--team` reference, resolved before the label is created.
    Reference(TeamReference),
    /// A team picked at the prompt.
    Picked(ResolvedTeam),
}

struct Fields {
    name: String,
    color: Option<String>,
    description: Option<String>,
    team: Team,
}

pub fn run(ctx: &Ctx, args: &LabelCreate) -> Result<()> {
    create(ctx, args).context("Failed to create label")
}

fn create(ctx: &Ctx, args: &LabelCreate) -> Result<()> {
    crate::hook::preflight(ctx, &args.hook, &[Op::LabelCreate], &[])?;
    let optional = ctx.optional_prompts(args.interactive)?;
    if args.name.is_none() && !ctx.interactive() {
        return Err(ctx.missing_value("Label name is required", "--name"));
    }
    let team = args
        .team
        .as_deref()
        .map(|team| TeamReference::parse(team, &ctx.scope()?))
        .transpose()?;
    let typed = args.name.is_none() || optional;
    let fields = if typed {
        prompt(ctx, args, team, optional)?
    } else {
        Fields {
            name: args.name.clone().expect("non-interactive runs have a name"),
            color: args.color.clone().map(String::from),
            description: args.description.clone(),
            team: team.map_or(Team::Workspace, Team::Reference),
        }
    };
    let question = format!("Create label \"{}\"?", fields.name);
    if typed && !confirm::proceed(ctx, args.confirm.yes, &args.hook, &question)? {
        return Ok(());
    }
    let client = ctx.client()?;
    let team = match fields.team {
        Team::Workspace => None,
        Team::Reference(lookup) => Some(ctx.spin(true, refs::team::resolve(client, &lookup))?),
        Team::Picked(team) => Some(team),
    };
    let parent = args
        .parent
        .as_deref()
        .map(|name| lookup::parent(ctx, name, team.as_ref().map(|t| t.key.as_str())))
        .transpose()?;
    let variables = CreateIssueLabelVariables {
        input: IssueLabelCreateInput {
            name: fields.name,
            color: fields
                .color
                .or_else(|| parent.as_ref().map(|p| p.color.clone()))
                .unwrap_or_else(|| color::INDIGO.to_owned()),
            description: fields.description,
            team_id: team.map(|t| t.id),
            parent_id: parent.map(|p| p.id.into_inner()),
            is_group: args.group.then_some(true),
            group_type: args.group_type.map(Into::into),
        },
    };
    let Some(write) = crate::hook::prepare::<CreateIssueLabel>(ctx, &args.hook, variables)? else {
        return Ok(());
    };
    let created: CreateIssueLabel = ctx.spin(true, async {
        client
            .mutate(write)
            .await
            .map_err(|failure| failure.into_create_error("label"))
    })?;
    if !created.issue_label_create.success {
        return Err(Error::new("Linear did not create the label"));
    }
    ctx.print(super::render(
        "Created",
        &created.issue_label_create.issue_label,
    ))
}

/// Asks for the name when it is missing, and with `optional` for every
/// other field not given as a flag. The team list is fetched between the
/// description and team prompts.
fn prompt(
    ctx: &Ctx,
    args: &LabelCreate,
    team: Option<TeamReference>,
    optional: bool,
) -> Result<Fields> {
    ctx.eprint("\nCreate a new label\n\n")?;
    let prompter = ctx.prompter()?;
    let name = match &args.name {
        Some(name) => name.clone(),
        None => prompter.text(Text::new("Name:").required())?,
    };
    let color = match &args.color {
        Some(color) => Some(color.clone().into()),
        None if optional => pick_color(&prompter, args.parent.is_some())?,
        None => None,
    };
    let description = match &args.description {
        Some(description) => Some(description.clone()),
        None if optional => Some(prompter.text(Text::new("Description (optional):"))?)
            .filter(|description| !description.is_empty()),
        None => None,
    };
    let team = match team {
        Some(lookup) => Team::Reference(lookup),
        None if optional => {
            let teams = ctx.spin(true, refs::team::fetch_all(ctx.client()?))?;
            pick_team(&prompter, teams, configured_team_key(ctx.options()))?
        }
        None => Team::Workspace,
    };
    Ok(Fields {
        name,
        color,
        description,
        team,
    })
}

/// A child defaults to its group's color. Other labels default to Indigo.
fn pick_color(prompter: &Prompter<'_>, has_parent: bool) -> Result<Option<String>> {
    enum Color {
        Palette(&'static str),
        Parent,
        Custom,
    }
    let mut choices: Vec<_> = color::PALETTE
        .iter()
        .map(|(name, hex)| Choice::new(color::label(name, hex), Color::Palette(hex)))
        .collect();
    choices.push(Choice::new("Custom color", Color::Custom));
    let indigo = color::PALETTE
        .iter()
        .position(|(_, hex)| *hex == color::INDIGO)
        .expect("the palette has indigo");
    let default = if has_parent {
        choices.insert(0, Choice::new("Use the group's color", Color::Parent));
        0
    } else {
        indigo
    };
    match prompter.select_from("Color:", choices, default)? {
        Color::Palette(hex) => Ok(Some(hex.to_owned())),
        Color::Parent => Ok(None),
        Color::Custom => color::custom(prompter).map(Some),
    }
}

/// The workspace first, then the teams; the configured team is the default.
fn pick_team(
    prompter: &Prompter<'_>,
    teams: Vec<ResolvedTeam>,
    configured_key: Option<String>,
) -> Result<Team> {
    let start = configured_key
        .and_then(|key| teams.iter().position(|team| team.key == key))
        .map_or(0, |index| index + 1);
    let mut choices = vec![Choice::new(
        "Workspace (shared by all teams)",
        Team::Workspace,
    )];
    choices.extend(
        teams
            .into_iter()
            .map(|team| Choice::new(format!("{} ({})", team.name, team.key), Team::Picked(team))),
    );
    prompter.select_from("Team:", choices, start)
}
