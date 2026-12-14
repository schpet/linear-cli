//! The `project` command group.
use serde_json::{Value, json};

use crate::support::{Cli, MockLinear, assert_json, hooks};

const ID: &str = "85d3dad6-136e-49ff-9593-33dc4b22b5ee";
const TEAM_ID: &str = "00000000-0000-4000-9000-000000002501";

fn page(nodes: Value) -> Value {
    json!({ "nodes": nodes, "pageInfo": { "hasNextPage": false, "endCursor": null } })
}

fn team(key: &str, id: &str) -> Value {
    json!({ "teams": { "nodes": [{ "id": id, "key": key, "name": format!("Team {key}") }] } })
}

fn ids(id: &str) -> Value {
    json!({ "projects": { "nodes": [{ "id": id }] } })
}

fn no_ids() -> Value {
    json!({ "projects": { "nodes": [] } })
}

fn list_node(name: &str) -> Value {
    json!({
        "id": "project-1", "name": name, "description": "Short description",
        "slugId": "roadmap-abc123", "icon": null, "color": "#cccccc", "sortOrder": 1,
        "status": { "id": "status-1", "name": "Started", "color": "#abc", "type": "started" },
        "lead": { "name": "Ada Lovelace", "displayName": "ada", "initials": "AL" },
        "priority": 2, "health": "onTrack", "startDate": "2024-02-01", "targetDate": null,
        "startedAt": null, "completedAt": null, "canceledAt": null,
        "createdAt": "2024-01-01T00:00:00.000Z", "updatedAt": "2024-01-02T00:00:00.000Z",
        "url": "https://linear.app/acme/project/roadmap-abc123",
        "teams": { "nodes": [{ "key": "ENG" }] }
    })
}

fn details() -> Value {
    let empty = page(json!([]));
    json!({
        "id": ID, "name": "Simple Project", "identifier": null,
        "description": "One line summary", "content": "## Overview\n\nThe plan.",
        "slugId": "simple-abc123def456", "icon": null, "color": "#64748b",
        "progress": 0.5, "scope": 4, "url": "https://linear.app/acme/project/simple-abc123def456",
        "priority": 0, "health": null, "healthUpdatedAt": null,
        "startDate": null, "startDateResolution": null,
        "targetDate": null, "targetDateResolution": null,
        "startedAt": null, "completedAt": null, "canceledAt": null,
        "archivedAt": null, "autoArchivedAt": null,
        "createdAt": "2024-01-20T12:00:00.000Z", "updatedAt": "2024-01-20T12:00:00.000Z",
        "status": { "id": "s1", "name": "Backlog", "color": "#94a3b8", "type": "backlog", "position": 0 },
        "creator": null,
        "lead": { "id": "user-1", "name": "ada", "displayName": "Ada Lovelace" },
        "teams": page(json!([{ "id": TEAM_ID, "key": "ENG", "name": "Engineering" }])),
        "labels": empty, "members": empty, "initiatives": empty, "projectMilestones": empty,
        "externalLinks": empty, "documents": empty, "attachments": empty, "relations": empty,
        "inverseRelations": empty, "issues": empty, "lastUpdate": null
    })
}

fn created() -> Value {
    json!({
        "projectCreate": {
            "success": true,
            "project": {
                "id": ID, "slugId": "fixture-project", "name": "Fixture project",
                "url": "https://linear.app/acme/project/fixture-project"
            }
        }
    })
}

/// `created()` with the ID the CLI chose for the project, as Linear
/// creates a project under the `id` it is given.
fn created_as_chosen(variables: &Value) -> Value {
    let mut data = created();
    data["projectCreate"]["project"]["id"] = variables["input"]["id"].clone();
    data
}

fn updated() -> Value {
    json!({
        "projectUpdate": {
            "success": true,
            "project": {
                "id": ID, "slugId": "fixture-project", "name": "Fixture project",
                "description": "returned", "url": "https://linear.app/acme/project/fixture-project",
                "updatedAt": "2026-09-30T00:00:00.000Z"
            }
        }
    })
}

fn comment_created() -> Value {
    json!({
        "commentCreate": {
            "success": true,
            "comment": { "id": "comment-1", "url": "https://linear.app/acme/comment/c0de" }
        }
    })
}

fn comment(id: &str, body: &str, parent: Option<&str>) -> Value {
    json!({
        "id": id, "body": body, "quotedText": null,
        "createdAt": "2020-01-02T12:00:00.000Z", "updatedAt": "2020-02-01T00:00:00.000Z", "editedAt": null,
        "url": format!("https://linear.app/acme/project/simple/activity#{id}"),
        "user": { "id": "user-1", "name": "ada", "displayName": "Ada Lovelace" },
        "externalUser": null, "botActor": null,
        "parent": parent.map(|id| json!({ "id": id, "resolvedAt": null })),
        "resolvedAt": null, "resolvingCommentId": null, "resolvingUser": null
    })
}

#[test]
fn list_json_filters_by_team_and_status() {
    let api = MockLinear::start();
    api.on("ResolveTeam", team("ENG", TEAM_ID)).on(
        "GetProjects",
        json!({ "projects": page(json!([list_node("Roadmap")])) }),
    );
    let run = Cli::for_api(&api).run(&[
        "project",
        "list",
        "--team",
        "ENG",
        "--status",
        "In Progress",
        "--json",
    ]);
    assert_json(
        &Value::Array(run.success().json_nodes()),
        &json!([list_node("Roadmap")]),
    );
    assert_eq!(api.variables("ResolveTeam")["reference"], "ENG");
    assert_eq!(
        api.variables("GetProjects"),
        json!({
            "filter": {
                "accessibleTeams": { "some": { "key": { "eq": "ENG" } } },
                "status": { "type": { "eq": "started" } }
            },
            "first": 100
        })
    );
}

#[test]
fn list_defaults_to_the_configured_team() {
    let api = MockLinear::start();
    api.on("GetProjects", json!({ "projects": page(json!([])) }));
    Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "ENG")
        .run(&["project", "list", "--json"])
        .success();
    assert_eq!(
        api.variables("GetProjects"),
        json!({ "filter": { "accessibleTeams": { "some": { "key": { "eq": "ENG" } } } }, "first": 100 })
    );
}

#[test]
fn list_all_teams_follows_pages() {
    let api = MockLinear::start();
    let first = json!({
        "projects": {
            "nodes": [list_node("First")],
            "pageInfo": { "hasNextPage": true, "endCursor": "cursor-1" }
        }
    });
    api.on("GetProjects", first).on(
        "GetProjects",
        json!({ "projects": page(json!([list_node("Second")])) }),
    );
    let run =
        Cli::for_api(&api)
            .env("LINEAR_TEAM_ID", "ENG")
            .run(&["project", "list", "--all-teams"]);
    run.success().stdout_has("First").stdout_has("Second");
    let variables: Vec<Value> = api.requests().into_iter().map(|r| r.variables).collect();
    assert_eq!(
        variables,
        [
            json!({ "first": 100 }),
            json!({ "first": 100, "after": "cursor-1" })
        ]
    );
}

#[test]
fn list_formats_the_name_cell_to_fit_the_output() {
    use unicode_width::UnicodeWidthStr;

    const WIDTH: u16 = 36;
    let project = list_node("Roadmap");
    let url = project["url"].as_str().expect("project URL");
    let api = MockLinear::start();
    for _ in 0..4 {
        api.on("GetProjects", json!({ "projects": page(json!([project])) }));
    }
    let args = ["project", "list", "--all-teams"];
    let cli = Cli::for_api(&api).env_remove("NO_COLOR");
    let builtin = cli.run_tty(&args, &[]);
    builtin.success().stdout_has("Roadmap");
    assert!(
        builtin
            .terminal
            .contains(&format!("\x1b]8;;{url}\x1b\\Roadmap\x1b]8;;\x1b\\")),
        "{builtin}"
    );

    let cli = cli.file(
        "cwd/.linear.toml",
        r#"[experimental]
templates = true
[templates]
format_project_name = '{{ hyperlink(project.url, "界界界界界界界界界界" ~ project.name, "[" ~ project.name ~ "](literal)") }}'
"#,
    );
    let styled = cli.run_tty_with_width(&args, &[], Some(WIDTH));
    assert!(
        styled
            .success()
            .stdout
            .lines()
            .all(|line| line.width() <= usize::from(WIDTH)),
        "{styled}"
    );
    let (_, link) = styled
        .terminal
        .split_once(&format!("\x1b]8;;{url}\x1b\\"))
        .expect("project URL opens the name link");
    let (label, after) = link.split_once("\x1b]8;;\x1b\\").expect("name link closes");
    assert!(
        !label.is_empty() && label.chars().all(|ch| ch == '界'),
        "{styled}"
    );
    assert!(after.starts_with('…'), "{styled}");

    let piped = cli.run(&args);
    piped.success().stdout_has("[Roadmap](literal)");
    assert!(!piped.stdout.contains("\x1b]8;;"), "{piped}");
    let json_args = [&args[..], &["--json"]].concat();
    assert_json(
        &Value::Array(cli.run(&json_args).success().json_nodes()),
        &json!([project]),
    );
}

#[test]
fn view_json_by_id_returns_the_project() {
    let api = MockLinear::start();
    api.on("GetProjectDetails", json!({ "project": details() }));
    let run = Cli::for_api(&api).run(&["project", "view", ID, "--json"]);
    assert_json(&run.success().json(), &details());
    assert_eq!(
        api.variables("GetProjectDetails"),
        json!({ "id": ID, "first": 250 })
    );
}

#[test]
fn view_formats_the_heading_and_both_related_project_names() {
    let mut project = details();
    project["identifier"] = json!("PRJ");
    let outgoing_url = "https://linear.app/acme/project/outgoing-abc123def456";
    let incoming_url = "https://linear.app/acme/project/incoming-abcdef123456";
    project["relations"] = page(json!([{
        "id": "outgoing", "type": "dependency", "anchorType": "end", "relatedAnchorType": "start",
        "projectMilestone": { "id": "milestone-1", "name": "Ship" },
        "relatedProject": { "id": "project-out", "name": "Feature", "url": outgoing_url },
        "relatedProjectMilestone": null
    }]));
    project["inverseRelations"] = page(json!([{
        "id": "incoming", "type": "dependency", "anchorType": "end", "relatedAnchorType": "start",
        "projectMilestone": null,
        "project": { "id": "project-in", "name": "Foundation", "url": incoming_url },
        "relatedProjectMilestone": null
    }]));
    let api = MockLinear::start();
    for _ in 0..4 {
        api.on("GetProjectDetails", json!({ "project": project }));
    }
    let cli = Cli::for_api(&api).env_remove("NO_COLOR").file(
        "cwd/.linear.toml",
        r#"[experimental]
templates = true
[templates]
format_project_name = '{{ hyperlink(project.url, "[<" ~ (project.name | upper) ~ ">](*)", "_[" ~ project.name ~ "]_") }}'
"#,
    );
    let args = ["project", "view", ID, "--no-pager"];
    let tty = cli.run_tty_with_width(&args, &[], Some(120));
    tty.success()
        .stdout_has("[<SIMPLE PROJECT>](*) [PRJ]")
        .stdout_has("Blocks [<FEATURE>](*):")
        .stdout_has("Blocked by [<FOUNDATION>](*):");
    for (url, expected_label) in [
        (
            project["url"].as_str().expect("project URL"),
            "[<SIMPLE PROJECT>](*)",
        ),
        (outgoing_url, "[<FEATURE>](*)"),
        (incoming_url, "[<FOUNDATION>](*)"),
    ] {
        tty.assert_link_label(url, expected_label);
    }

    let piped = cli.run(&args);
    piped
        .success()
        .stdout_has("# _[Simple Project]_ [PRJ]")
        .stdout_has(&format!(
            "- **Blocks** _[Feature]_: {outgoing_url} _(from milestone Ship)_"
        ))
        .stdout_has(&format!("- **Blocked by** _[Foundation]_: {incoming_url}"));
    assert!(!piped.stdout.contains("\x1b]8;;"), "{piped}");

    let json_args = [&args[..], &["--json"]].concat();
    assert_json(&cli.run(&json_args).success().json(), &project);

    let plain = cli
        .env("NO_COLOR", "1")
        .run_tty_with_width(&args, &[], Some(120));
    plain
        .success()
        .stdout_has("_[Simple Project]_ [PRJ]")
        .stdout_has("Blocks _[Feature]_:")
        .stdout_has("Blocked by _[Foundation]_:");
    assert!(!plain.terminal.contains("\x1b]8;;"), "{plain}");
}

#[test]
fn an_empty_project_name_template_keeps_the_identifier_and_relation_url() {
    let related_url = "https://linear.app/acme/project/feature-abc123def456";
    let mut project = details();
    project["relations"] = page(json!([{
        "id": "outgoing", "type": "dependency", "anchorType": "end", "relatedAnchorType": "start",
        "projectMilestone": null,
        "relatedProject": { "id": "project-out", "name": "Feature", "url": related_url },
        "relatedProjectMilestone": null
    }]));
    let api = MockLinear::start();
    api.on(
        "GetProjects",
        json!({ "projects": page(json!([list_node("Roadmap")])) }),
    )
    .on("GetProjectDetails", json!({ "project": project }));
    project["identifier"] = json!("PRJ");
    api.on("GetProjectDetails", json!({ "project": project }));
    let cli = Cli::for_api(&api).file(
        "cwd/.linear.toml",
        "[experimental]\ntemplates = true\n[templates]\nformat_project_name = ''\n",
    );

    let list = cli.run(&["project", "list", "--all-teams"]);
    let row = list.success().stdout.lines().nth(1).expect("project row");
    assert_eq!(
        row.split_whitespace().take(2).collect::<Vec<_>>(),
        ["roadmap-abc123", "Started"],
        "{list}"
    );

    let args = ["project", "view", ID, "--no-pager"];
    let without_id = cli.run(&args);
    without_id
        .success()
        .stdout_has(&format!("- **Blocks** {related_url}"));
    assert!(
        without_id.stdout.starts_with("**Status:** Backlog"),
        "{without_id}"
    );
    let with_id = cli.run(&args);
    assert!(
        with_id.success().stdout.starts_with("# PRJ\n\n"),
        "{with_id}"
    );
}

#[test]
fn view_json_warns_when_a_nested_list_was_cut_off() {
    let mut project = details();
    project["labels"] = json!({
        "nodes": [], "pageInfo": { "hasNextPage": true, "endCursor": "more" }
    });
    let api = MockLinear::start();
    api.on("GetProjectDetails", json!({ "project": project }));
    Cli::for_api(&api)
        .run(&["project", "view", ID, "--json"])
        .success()
        .stderr_has("Only the first 250 labels are included.");
}

#[test]
fn view_resolves_urls_by_slug_and_shows_details() {
    let api = MockLinear::start();
    api.on("GetProjectIdBySlugId", ids(ID))
        .on("GetProjectDetails", json!({ "project": details() }));
    Cli::for_api(&api)
        .run(&[
            "project",
            "view",
            "https://linear.app/acme/project/simple-abc123def456",
            "--no-pager",
        ])
        .success()
        .stdout_has("Simple Project")
        .stdout_has("The plan.");
    assert_eq!(
        api.variables("GetProjectIdBySlugId"),
        json!({ "slugId": "abc123def456" })
    );
    assert_eq!(api.variables("GetProjectDetails")["id"], ID);
}

#[test]
fn view_resolves_names_then_slugs() {
    let api = MockLinear::start();
    api.on("GetProjectIdByName", no_ids())
        .on("GetProjectIdBySlugId", ids(ID))
        .on("GetProjectDetails", json!({ "project": details() }));
    Cli::for_api(&api)
        .run(&["project", "view", "abc123def456", "--json"])
        .success();
    assert_eq!(
        api.operations(),
        [
            "GetProjectIdByName",
            "GetProjectIdBySlugId",
            "GetProjectDetails"
        ]
    );
    assert_eq!(
        api.variables("GetProjectIdByName"),
        json!({ "name": "abc123def456" })
    );
}

#[test]
fn view_unknown_project_fails() {
    let api = MockLinear::start();
    api.on("GetProjectIdByName", no_ids())
        .on("GetProjectIdBySlugId", no_ids());
    Cli::for_api(&api)
        .run(&["project", "view", "nosuchproject", "--json"])
        .not_found()
        .stderr_has("nosuchproject");
}

#[test]
fn create_sends_input_and_prints_json() {
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID))
        .on("CreateProject", created());
    let run = Cli::for_api(&api).run(&[
        "project",
        "create",
        "--name",
        "New",
        "--team",
        "SRC",
        "--description",
        "Short",
        "--content",
        "# Overview",
        "--json",
    ]);
    assert_json(
        &run.success().json(),
        &created()["projectCreate"]["project"],
    );
    assert_eq!(api.variables("ResolveTeam")["reference"], "SRC");
    assert_eq!(
        api.variables("CreateProject"),
        json!({
            "input": {
                "name": "New", "teamIds": [TEAM_ID],
                "description": "Short", "content": "# Overview"
            }
        })
    );
}

#[test]
fn create_reads_bodies_from_files_and_reports_the_url() {
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID))
        .on("CreateProject", created());
    Cli::for_api(&api)
        .file("cwd/description.txt", "From a file")
        .file("cwd/content.md", "## Plan\n")
        .run(&[
            "project",
            "create",
            "-n",
            "Files",
            "-t",
            "SRC",
            "--description-file",
            "description.txt",
            "--content-file",
            "content.md",
        ])
        .success()
        .stdout_has("Fixture project")
        .stdout_has("https://linear.app/acme/project/fixture-project");
    let input = &api.variables("CreateProject")["input"];
    assert_eq!(input["description"], "From a file");
    assert_eq!(input["content"], "## Plan");
}

#[test]
fn create_counts_the_description_limit_in_utf16_units() {
    let api = MockLinear::start();
    // 128 characters, but 256 UTF-16 units: over Linear's 255 limit.
    let description = "🚀".repeat(128);
    Cli::for_api(&api)
        .run(&[
            "project",
            "create",
            "-n",
            "X",
            "-t",
            "SRC",
            "--description",
            &description,
        ])
        .failure()
        .stderr_has("over Linear's limit of 255");
    assert!(api.requests().is_empty());
}

#[test]
fn create_adds_the_project_to_an_initiative() {
    let initiative = "00000000-0000-4000-9000-000000002509";
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID))
        .on_with("CreateProject", created_as_chosen)
        .on(
            "AddProjectToInitiative",
            json!({ "initiativeToProjectCreate": { "success": true } }),
        );
    Cli::for_api(&api)
        .run(&[
            "project",
            "create",
            "-n",
            "X",
            "-t",
            "SRC",
            "--initiative",
            initiative,
        ])
        .success();
    // The link names the ID the project was created under.
    let chosen = api.variables("CreateProject")["input"]["id"].clone();
    let chosen_id = chosen
        .as_str()
        .expect("the project is created under a chosen ID");
    assert_eq!(chosen_id.len(), 36, "{chosen_id}");
    assert_eq!(
        chosen_id.as_bytes()[14],
        b'4',
        "a version 4 UUID: {chosen_id}"
    );
    assert_eq!(
        api.variables("AddProjectToInitiative"),
        json!({ "input": { "initiativeId": initiative, "projectId": chosen } })
    );
}

/// The link follows the ID a hook gives the project, and needs one.
#[test]
fn create_links_the_project_under_the_id_its_hooks_left() {
    let initiative = "00000000-0000-4000-9000-000000002509";
    let chosen = "00000000-0000-4000-9000-00000000beef";
    let args = [
        "project",
        "create",
        "-n",
        "X",
        "-t",
        "SRC",
        "--initiative",
        initiative,
    ];
    let hooked = |api: &MockLinear, id: &str| {
        Cli::for_api(api)
            .file(
                "home/.config/linear/linear.toml",
                "[hooks.id]\non = [\"project.create\"]\nrewrite = \"~/id/run\"\n",
            )
            .script(
                "home/id/run",
                &format!("echo '{{\"input\":{{\"id\":{id}}}}}'"),
            )
    };
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID));
    let envelopes = hooks::dry_run(&api, &hooked(&api, &format!("\"{chosen}\"")), &args);
    assert_eq!(envelopes[0]["input"]["id"], chosen);
    assert_eq!(envelopes[1]["input"]["projectId"], chosen);

    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID));
    hooked(&api, "null")
        .run(&args)
        .failure()
        .stderr_has("A hook removed the new project's `id`");
    assert!(!api.operations().contains(&"CreateProject".to_owned()));
}

#[test]
fn create_without_an_initiative_lets_linear_choose_the_id() {
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID))
        .on("CreateProject", created());
    Cli::for_api(&api)
        .run(&["project", "create", "-n", "X", "-t", "SRC"])
        .success();
    assert!(api.variables("CreateProject")["input"].get("id").is_none());
}

#[test]
fn create_does_not_link_a_project_linear_created_under_another_id() {
    let initiative = "00000000-0000-4000-9000-000000002509";
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID))
        .on("CreateProject", created());
    Cli::for_api(&api)
        .run(&[
            "project",
            "create",
            "-n",
            "X",
            "-t",
            "SRC",
            "--initiative",
            initiative,
        ])
        .failure()
        .stdout_has("✓ Created project Fixture project")
        .stderr_has(&format!("Linear created the project as {ID}"))
        .stderr_has("--add-initiative");
    assert!(
        !api.operations()
            .contains(&"AddProjectToInitiative".to_owned())
    );
}

#[test]
fn create_requires_a_name_and_team_before_any_request() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    cli.run(&["project", "create", "--team", "SRC"])
        .usage_error()
        .stderr_has("--name");
    cli.run(&["project", "create", "--name", "New"])
        .usage_error()
        .stderr_has("--team");
    assert!(api.requests().is_empty());
}

#[test]
fn update_sends_fields_and_clears() {
    let api = MockLinear::start();
    api.on("UpdateProject", updated());
    Cli::for_api(&api)
        .file("cwd/content.md", "Overview")
        .run(&[
            "project",
            "update",
            ID,
            "--name",
            "Renamed",
            "--description",
            "New summary",
            "--content-file",
            "content.md",
            "--clear-lead",
            "--clear-start-date",
            "--target-date",
            "2025-03-01",
        ])
        .success()
        .stdout_has("Fixture project");
    assert_eq!(
        api.variables("UpdateProject"),
        json!({
            "id": ID,
            "input": {
                "name": "Renamed", "description": "New summary", "content": "Overview",
                "startDate": null, "targetDate": "2025-03-01", "leadId": null
            }
        })
    );
}

#[test]
fn update_changes_teams_incrementally() {
    let project = "00000000-0000-4000-9000-000000002508";
    let api = MockLinear::start();
    api.on("ResolveTeam", team("NEW", "team-new"))
        .on("ResolveTeam", team("SRC", "team-src"))
        .on(
            "GetProjectTeamsForUpdate",
            json!({
                "project": {
                    "teams": {
                        "nodes": [
                            { "id": "team-src", "key": "SRC", "name": "Team SRC" },
                            { "id": "team-other", "key": "OTHER", "name": "Team OTHER" }
                        ],
                        "pageInfo": { "hasNextPage": false, "endCursor": null }
                    }
                }
            }),
        )
        .on("UpdateProject", updated());
    Cli::for_api(&api)
        .run(&[
            "project",
            "update",
            project,
            "--add-team",
            "NEW",
            "--remove-team",
            "SRC",
        ])
        .success();
    assert_eq!(
        api.variables("UpdateProject"),
        json!({ "id": project, "input": { "teamIds": ["team-other", "team-new"] } })
    );
}

#[test]
fn update_rejects_conflicting_flags_before_any_request() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    let run = cli.run(&["project", "update", ID, "--lead", "@me", "--clear-lead"]);
    run.usage_error();
    let run = cli.run(&[
        "project",
        "update",
        ID,
        "--team",
        "ENG",
        "--add-team",
        "OPS",
    ]);
    run.usage_error();
    assert!(api.requests().is_empty());
}

#[test]
fn delete_with_yes_deletes_by_id_or_url() {
    let deleted = json!({ "projectDelete": { "success": true, "entity": { "id": ID, "name": "Mobile App" } } });
    let api = MockLinear::start();
    api.on("GetProjectName", project_name())
        .on("DeleteProject", deleted.clone())
        .on("GetProjectIdBySlugId", ids(ID))
        .on("GetProjectName", project_name())
        .on("DeleteProject", deleted);
    let cli = Cli::for_api(&api);
    cli.run(&["project", "delete", ID, "--yes"])
        .success()
        .stdout_has("Mobile App");
    cli.run(&[
        "project",
        "delete",
        "https://linear.app/acme/project/mobile-app-abc123def456",
        "--yes",
    ])
    .success();
    let deletes: Vec<Value> = api
        .requests()
        .into_iter()
        .filter(|r| r.operation.as_deref() == Some("DeleteProject"))
        .map(|r| r.variables)
        .collect();
    assert_eq!(deletes, [json!({ "id": ID }), json!({ "id": ID })]);
    assert_eq!(
        api.variables("GetProjectIdBySlugId"),
        json!({ "slugId": "abc123def456" })
    );
}

fn project_name() -> Value {
    json!({ "project": { "id": ID, "name": "Mobile App" } })
}

#[test]
fn delete_without_confirmation_does_not_delete() {
    let api = MockLinear::start();
    api.on("GetProjectName", project_name());
    Cli::for_api(&api)
        .run(&["project", "delete", ID])
        .usage_error()
        .stderr_has("--yes");
    assert_eq!(api.operations(), ["GetProjectName"]);
}

#[test]
fn delete_asks_with_the_project_name_after_resolving_it() {
    let api = MockLinear::start();
    api.on("GetProjectIdByName", ids(ID))
        .on("GetProjectName", project_name());
    Cli::for_api(&api)
        .run_tty(
            &["project", "delete", "mobile app"],
            &[("Delete project \"Mobile App\"? (y/N)", "\r")],
        )
        .success()
        .stdout_has("Canceled.");
    assert_eq!(api.operations(), ["GetProjectIdByName", "GetProjectName"]);
}

#[test]
fn delete_reports_an_unknown_project_without_asking() {
    let api = MockLinear::start();
    api.on("GetProjectIdByName", no_ids())
        .on("GetProjectIdBySlugId", no_ids());
    Cli::for_api(&api)
        .run(&["project", "delete", "Nope"])
        .not_found()
        .stderr_has("not found");
    assert_eq!(
        api.operations(),
        ["GetProjectIdByName", "GetProjectIdBySlugId"]
    );
}

#[test]
fn comment_add_resolves_the_project_and_posts_the_body() {
    let api = MockLinear::start();
    api.on("GetProjectIdByName", ids(ID))
        .on("AddComment", comment_created());
    Cli::for_api(&api)
        .run(&["project", "comment", "add", "Roadmap", "--body", "Hello"])
        .success()
        .stdout_has("https://linear.app/acme/comment/c0de");
    assert_eq!(
        api.variables("GetProjectIdByName"),
        json!({ "name": "Roadmap" })
    );
    assert_eq!(
        api.variables("AddComment"),
        json!({ "input": { "body": "Hello", "projectId": ID } })
    );
}

#[test]
fn comment_add_replies_with_a_body_file() {
    let api = MockLinear::start();
    api.on(
        "GetReplyParent",
        json!({ "comment": {
            "parentId": null, "issueId": null, "projectId": ID,
            "initiativeId": null, "documentContentId": null
        } }),
    )
    .on("AddComment", comment_created());
    Cli::for_api(&api)
        .file("cwd/reply.md", "**Bold** reply\n")
        .run(&[
            "project",
            "comment",
            "add",
            ID,
            "--body-file",
            "reply.md",
            "--parent",
            "c0000000-0000-4000-8000-0000000000a1",
        ])
        .success();
    let input = &api.variables("AddComment")["input"];
    assert_eq!(input["projectId"], ID);
    assert_eq!(input["parentId"], "c0000000-0000-4000-8000-0000000000a1");
    assert_eq!(
        input["body"].as_str().map(str::trim_end),
        Some("**Bold** reply")
    );
}

#[test]
fn comment_add_reports_a_comment_linear_did_not_create() {
    let api = MockLinear::start();
    api.on(
        "AddComment",
        json!({ "commentCreate": {
            "success": false,
            "comment": { "id": "comment-1", "url": "https://linear.app/acme/comment/c0de" }
        } }),
    );
    Cli::for_api(&api)
        .run(&["project", "comment", "add", ID, "--body", "Hi"])
        .failure()
        .stderr_has("Failed to create comment");
}

#[test]
fn comment_add_without_a_returned_comment_is_not_retried() {
    let api = MockLinear::start();
    api.on(
        "AddComment",
        json!({ "commentCreate": { "success": true, "comment": null } }),
    );
    Cli::for_api(&api)
        .run(&["project", "comment", "add", ID, "--body", "Hi"])
        .failure()
        .stderr_has("comment may already exist");
    assert_eq!(api.operations(), ["AddComment"]);
}

#[test]
fn comment_list_json_returns_comments() {
    let comments = json!([
        comment("comment-1", "Root A", None),
        comment("comment-2", "Reply B", Some("comment-1"))
    ]);
    let api = MockLinear::start();
    api.on(
        "GetProjectComments",
        json!({
            "project": { "id": ID, "name": "Mobile App" },
            "comments": { "nodes": comments, "pageInfo": { "hasNextPage": false, "endCursor": "end" } }
        }),
    );
    let run = Cli::for_api(&api).run(&["project", "comment", "list", ID, "--json"]);
    assert_eq!(Value::Array(run.success().json_nodes()), comments);
    assert_eq!(
        api.variables("GetProjectComments"),
        json!({ "id": ID, "filterId": ID, "after": null, "first": 100 })
    );
}

#[test]
fn comment_list_shows_threads() {
    let api = MockLinear::start();
    api.on(
        "GetProjectComments",
        json!({
            "project": { "id": ID, "name": "Mobile App" },
            "comments": page(json!([
                comment("comment-1", "Root A", None),
                comment("comment-2", "Reply B", Some("comment-1"))
            ]))
        }),
    );
    Cli::for_api(&api)
        .run(&["project", "comment", "list", ID])
        .success()
        .stdout_has("Root A")
        .stdout_has("Reply B");
}

#[test]
fn update_sets_priority_status_and_dates() {
    let api = MockLinear::start();
    api.on(
        "GetProjectStatuses",
        json!({ "projectStatuses": { "nodes": [
            { "id": "status-planned", "name": "Planned", "type": "planned" },
            { "id": "status-started", "name": "In Progress", "type": "started" }
        ] } }),
    )
    .on("UpdateProject", updated());
    Cli::for_api(&api)
        .run(&[
            "project",
            "update",
            ID,
            "--priority",
            "High",
            "--status",
            "in-progress",
            "--start-date",
            "2025-01-31",
        ])
        .success();
    assert_eq!(
        api.variables("UpdateProject"),
        json!({
            "id": ID,
            "input": { "priority": 2, "statusId": "status-started", "startDate": "2025-01-31" }
        })
    );
}

#[test]
fn create_and_update_reject_invalid_values_before_any_request() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    for args in [
        &[
            "project",
            "create",
            "-n",
            "X",
            "-t",
            "SRC",
            "--start-date",
            "tomorrow",
        ][..],
        &[
            "project",
            "create",
            "-n",
            "X",
            "-t",
            "SRC",
            "--priority",
            "9",
        ],
        &[
            "project", "create", "-n", "X", "-t", "SRC", "--status", "done",
        ],
        &[
            "project", "create", "-n", "X", "-t", "SRC", "--color", "blue",
        ],
        &["project", "update", ID, "--priority", "extreme"],
        &["project", "update", ID, "--target-date", "2025-02-30"],
        &[
            "project",
            "update",
            ID,
            "--description",
            "a",
            "--description-file",
            "b",
        ],
    ] {
        cli.run(args).usage_error();
    }
    assert!(api.requests().is_empty());
}

#[test]
fn update_without_changes_fails_before_any_request() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&["project", "update", ID])
        .usage_error()
        .stderr_has("No changes given");
    assert!(api.requests().is_empty());
}

#[test]
fn update_keeps_the_class_of_a_failed_initiative_link() {
    let first = "00000000-0000-4000-9000-00000000000a";
    let api = MockLinear::start();
    api.on(
        "GetInitiativeByIdForUpdate",
        json!({ "initiatives": { "nodes": [{ "id": first, "name": "Alpha" }] } }),
    )
    .on(
        "GetProjectInitiativeLinksForUpdate",
        json!({ "project": {
            "id": ID, "name": "Mobile App", "url": "https://linear.app/acme/project/mobile",
            "initiativeToProjects": page(json!([]))
        } }),
    )
    .on_text("AddProjectToInitiative", 503, "text/plain", "maintenance");
    Cli::for_api(&api)
        .run(&["project", "update", ID, "--add-initiative", first])
        .unavailable()
        .stderr_has("503");
}

#[test]
fn update_reports_partially_applied_initiative_links() {
    let first = "00000000-0000-4000-9000-00000000000a";
    let second = "00000000-0000-4000-9000-00000000000b";
    let initiative =
        |id: &str, name: &str| json!({ "initiatives": { "nodes": [{ "id": id, "name": name }] } });
    let api = MockLinear::start();
    api.on("GetInitiativeByIdForUpdate", initiative(first, "Alpha"))
        .on("GetInitiativeByIdForUpdate", initiative(second, "Beta"))
        .on(
            "GetProjectInitiativeLinksForUpdate",
            json!({ "project": {
                "id": ID, "name": "Mobile App", "url": "https://linear.app/acme/project/mobile",
                "initiativeToProjects": page(json!([]))
            } }),
        )
        .on(
            "AddProjectToInitiative",
            json!({ "initiativeToProjectCreate": { "success": true } }),
        )
        .on_error("AddProjectToInitiative", "Initiative is archived");
    let run = Cli::for_api(&api).run(&[
        "project",
        "update",
        ID,
        "--add-initiative",
        first,
        "--add-initiative",
        second,
    ]);
    run.failure()
        .stderr_has("after 1 of 2 changes")
        .stderr_has("Applied: added \"Alpha\"")
        .stderr_has("Initiative is archived")
        .stderr_has(&format!("--add-initiative {second}"));
    assert!(!api.operations().contains(&"UpdateProject".to_owned()));
}

#[test]
fn create_fails_before_creating_when_the_initiative_is_unknown() {
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID))
        .on(
            "ResolveInitiativeBySlug",
            json!({ "initiatives": { "nodes": [] } }),
        )
        .on(
            "ResolveInitiativeByName",
            json!({ "initiatives": { "nodes": [] } }),
        );
    Cli::for_api(&api)
        .run(&[
            "project",
            "create",
            "-n",
            "X",
            "-t",
            "SRC",
            "--initiative",
            "Nope",
        ])
        .not_found()
        .stderr_has("Nope");
    assert!(!api.operations().contains(&"CreateProject".to_owned()));
}

#[test]
fn create_reports_a_failed_initiative_link_after_creating() {
    let initiative = "00000000-0000-4000-9000-000000002509";
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID))
        .on_with("CreateProject", created_as_chosen)
        .on_error("AddProjectToInitiative", "Initiative is archived");
    Cli::for_api(&api)
        .run(&[
            "project",
            "create",
            "-n",
            "X",
            "-t",
            "SRC",
            "--initiative",
            initiative,
        ])
        .failure()
        .stdout_has("✓ Created project Fixture project")
        .stderr_has("Initiative is archived")
        .stderr_has("--add-initiative");
}

#[test]
fn an_unavailable_initiative_link_exits_5_after_creating() {
    let initiative = "00000000-0000-4000-9000-000000002509";
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID))
        .on_with("CreateProject", created_as_chosen)
        .on_text("AddProjectToInitiative", 503, "text/plain", "maintenance");
    Cli::for_api(&api)
        .run(&[
            "project",
            "create",
            "-n",
            "X",
            "-t",
            "SRC",
            "--initiative",
            initiative,
        ])
        .unavailable()
        .stdout_has("✓ Created project Fixture project");
}

#[test]
fn comment_add_without_a_body_needs_a_terminal_before_any_request() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&["project", "comment", "add", "Roadmap"])
        .usage_error()
        .stderr_has("--body");
    assert!(api.requests().is_empty());
}

#[test]
fn comment_list_follows_every_page() {
    let api = MockLinear::start();
    api.on(
        "GetProjectComments",
        json!({
            "project": { "id": ID, "name": "Mobile App" },
            "comments": {
                "nodes": [comment("comment-1", "Root A", None)],
                "pageInfo": { "hasNextPage": true, "endCursor": "cursor-1" }
            }
        }),
    )
    .on(
        "GetProjectComments",
        json!({
            "project": { "id": ID, "name": "Mobile App" },
            "comments": page(json!([comment("comment-2", "Root B", None)]))
        }),
    );
    Cli::for_api(&api)
        .run(&["project", "comment", "list", ID])
        .success()
        .stdout_has("Root A")
        .stdout_has("Root B");
    let afters: Vec<Value> = api
        .requests()
        .into_iter()
        .map(|request| request.variables["after"].clone())
        .collect();
    assert_eq!(afters, [Value::Null, json!("cursor-1")]);
}

#[test]
fn delete_resolves_names() {
    let api = MockLinear::start();
    api.on("GetProjectIdByName", ids(ID))
        .on("GetProjectName", project_name())
        .on(
        "DeleteProject",
        json!({ "projectDelete": { "success": true, "entity": { "id": ID, "name": "Mobile App" } } }),
    );
    Cli::for_api(&api)
        .run(&["project", "delete", "Mobile App", "--yes"])
        .success()
        .stdout_has("✓ Deleted project Mobile App");
    assert_eq!(api.variables("DeleteProject"), json!({ "id": ID }));
}

#[test]
fn create_warns_that_an_unreadable_reply_may_have_created_it() {
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID))
        .on_raw("CreateProject", 200, "not json");
    Cli::for_api(&api)
        .run(&["project", "create", "--name", "New", "--team", "SRC"])
        .failure()
        .stderr_has("project may already exist");
}

#[test]
fn an_ambiguous_name_lists_the_uuids_to_pass_instead() {
    let api = MockLinear::start();
    api.on(
        "GetProjectIdByName",
        json!({ "projects": { "nodes": [{ "id": ID }, { "id": "96e4ebe7-247f-4aa0-a6a4-44ed5c33c6ff" }] } }),
    );
    Cli::for_api(&api)
        .run(&["project", "delete", "Mobile App", "--yes"])
        .failure()
        .stderr_has(&format!("  {ID}\n  96e4ebe7-247f-4aa0-a6a4-44ed5c33c6ff"))
        .stderr_has("Pass one of these UUIDs instead.");
}

#[test]
fn comment_add_on_a_terminal_resolves_the_project_before_the_editor() {
    let api = MockLinear::start();
    api.on("GetProjectIdByName", no_ids())
        .on("GetProjectIdBySlugId", no_ids());
    let cli = Cli::for_api(&api)
        .stub_bin("editor", "printf 'Hi' > \"$1\"")
        .env("VISUAL", "editor");
    cli.run_tty(&["project", "comment", "add", "Nope"], &[])
        .not_found()
        .stdout_has("Project not found: Nope");
    assert!(cli.calls("editor").is_empty());
}

#[test]
fn comment_add_on_a_terminal_names_the_project_in_the_confirmation() {
    let api = MockLinear::start();
    api.on(
        "GetProjectName",
        json!({ "project": { "id": ID, "name": "Mobile app" } }),
    )
    .on(
        "AddComment",
        json!({ "commentCreate": { "success": true, "comment": {
            "id": "comment-new", "url": "https://linear.app/acme/comment-new"
        } } }),
    );
    Cli::for_api(&api)
        .stub_bin("editor", "printf 'Hi' > \"$1\"")
        .env("VISUAL", "editor")
        .run_tty(
            &["project", "comment", "add", ID],
            &[("Post this comment on project \"Mobile app\"? (y/N)", "y\r")],
        )
        .success();
    assert_eq!(api.operations(), ["GetProjectName", "AddComment"]);
}

/// A dry run of a comment typed in the editor asks for no confirmation and
/// prints the comment's envelope.
#[test]
fn comment_add_dry_run_from_the_editor_asks_nothing() {
    let api = MockLinear::start();
    api.on(
        "GetProjectName",
        json!({ "project": { "id": ID, "name": "Mobile app" } }),
    );
    let run = Cli::for_api(&api)
        .stub_bin("editor", "printf 'Hi' > \"$1\"")
        .env("VISUAL", "editor")
        .run_tty(&["project", "comment", "add", ID, "--dry-run"], &[]);
    run.success().stdout_has("\"op\": \"comment.create\"");
    assert!(!run.stdout.contains("Post this comment"), "{run}");
    hooks::assert_no_writes(&api);
}

#[test]
fn create_interactive_asks_for_the_lead_again_until_it_is_found() {
    let api = MockLinear::start();
    api.on("LookupUser", json!({ "users": { "nodes": [] } }))
        .on(
            "LookupUser",
            json!({ "users": { "nodes": [{
                "id": "user-ada", "email": "ada@example.com", "displayName": "ada", "name": "Ada Lovelace"
            }] } }),
        );
    let run = Cli::for_api(&api).run_tty(
        &[
            "project",
            "create",
            "-i",
            "--name",
            "Typed",
            "--team",
            "ENG",
            "--description",
            "Short",
            "--status",
            "planned",
            "--start-date",
            "2026-01-01",
            "--target-date",
            "2026-02-01",
        ],
        &[
            ("Lead", "nobody\r"),
            // Asked again with the refused answer to edit.
            ("Lead not found: nobody", "\u{15}ada\r"),
            ("Create project \"Typed\"? (y/N)", "\r"),
        ],
    );
    assert_eq!(run.code, 0, "{run}");
    assert!(run.stdout.contains("Canceled."), "{run}");
    assert_eq!(api.operations(), ["LookupUser", "LookupUser"]);
}

#[test]
fn health_reads_as_words_in_text() {
    let api = MockLinear::start();
    let mut project = details();
    project["health"] = json!("atRisk");
    api.on(
        "GetProjects",
        json!({ "projects": page(json!([list_node("Roadmap")])) }),
    )
    .on("GetProjectDetails", json!({ "project": project }));
    let cli = Cli::for_api(&api);
    let run = cli.run(&["project", "list", "--all-teams"]);
    run.success().stdout_has("On Track");
    assert!(!run.stdout.contains("onTrack"), "{run}");
    let run = cli.run(&["project", "view", ID, "--no-pager"]);
    run.success().stdout_has("At Risk");
    assert!(!run.stdout.contains("atRisk"), "{run}");
}

#[test]
fn view_tty_ends_with_the_project_url() {
    let api = MockLinear::start();
    api.on("GetProjectDetails", json!({ "project": details() }))
        .on("GetProjectDetails", json!({ "project": details() }));
    let cli = Cli::for_api(&api);
    cli.run_tty(&["project", "view", ID, "--no-pager"], &[])
        .success()
        .ends_with_footer(
            "View this project on Linear: https://linear.app/acme/project/simple-abc123def456",
        );
    let piped = cli.run(&["project", "view", ID]);
    assert!(!piped.success().stdout.contains("on Linear:"), "{piped}");
}

#[test]
fn create_with_an_initiative_previews_the_project_and_its_link_under_one_id() {
    let initiative = "00000000-0000-4000-9000-000000002509";
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID));
    let cli = Cli::for_api(&api);
    let envelopes = hooks::dry_run(
        &api,
        &cli,
        &[
            "project",
            "create",
            "-n",
            "X",
            "-t",
            "SRC",
            "--initiative",
            initiative,
        ],
    );
    let [project, link] = envelopes.as_slice() else {
        panic!("two writes: {envelopes:#?}")
    };
    let chosen = project["input"]["id"].clone();
    assert!(chosen.is_string(), "{project:#}");
    assert_eq!(
        *project,
        json!({ "v": 1, "op": "project.create", "workspace": null, "input": {
            "id": chosen, "name": "X", "teamIds": [TEAM_ID]
        } })
    );
    assert_eq!(
        *link,
        json!({ "v": 1, "op": "initiative-project.create", "workspace": null, "input": {
            "initiativeId": initiative, "projectId": chosen
        } })
    );
}

#[test]
fn update_and_delete_dry_runs_print_every_write_and_send_none() {
    let kept = "00000000-0000-4000-9000-00000000000a";
    let api = MockLinear::start();
    api.on(
        "GetInitiativeByIdForUpdate",
        json!({ "initiatives": { "nodes": [{ "id": kept, "name": "Alpha" }] } }),
    )
    .on(
        "GetProjectInitiativeLinksForUpdate",
        json!({ "project": {
            "id": ID, "name": "Mobile App", "url": "https://linear.app/acme/project/mobile",
            "initiativeToProjects": page(json!([
                { "id": "link-old", "initiative": { "id": "initiative-old", "name": "Old" } }
            ]))
        } }),
    );
    let cli = Cli::for_api(&api);
    // The field update comes first, then each link change.
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &[
                "project",
                "update",
                ID,
                "--name",
                "Renamed",
                "--initiative",
                kept
            ]
        ),
        [
            json!({ "v": 1, "op": "project.update", "workspace": null, "id": ID,
                    "input": { "name": "Renamed" } }),
            json!({ "v": 1, "op": "initiative-project.delete", "workspace": null,
                    "id": "link-old", "input": {} }),
            json!({ "v": 1, "op": "initiative-project.create", "workspace": null,
                    "input": { "initiativeId": kept, "projectId": ID } }),
        ]
    );
    // No --yes: a dry run asks nothing.
    api.on("GetProjectName", project_name());
    assert_eq!(
        hooks::dry_run(&api, &cli, &["project", "delete", ID]),
        [
            json!({ "v": 1, "op": "project.delete", "workspace": null, "id": ID,
                 "input": {} })
        ]
    );
}

#[test]
fn a_refused_link_stops_the_project_create_too() {
    let initiative = "00000000-0000-4000-9000-000000002509";
    let api = MockLinear::start();
    api.on("ResolveTeam", team("SRC", TEAM_ID));
    let cli = hooks::refusing(Cli::for_api(&api), &["initiative-project.create"]);
    cli.run(&[
        "project",
        "create",
        "-n",
        "X",
        "-t",
        "SRC",
        "--initiative",
        initiative,
    ])
    .refused()
    .stderr_has("gate: Not today");
    hooks::assert_no_writes(&api);
}

#[test]
fn a_refusing_check_stops_a_project_update() {
    let api = MockLinear::start();
    let cli = hooks::refusing(Cli::for_api(&api), &["project.update"]);
    cli.run(&["project", "update", ID, "--name", "Renamed"])
        .refused()
        .stderr_has("gate: Not today");
    assert!(api.requests().is_empty());
}

/// The link writes `project update` may propose follow its flags: adding an
/// initiative creates links and never deletes one, so a hook only on
/// deletes is not one `--skip-hook` can name.
#[test]
fn update_skip_hook_names_only_hooks_on_the_link_writes_the_flags_propose() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api).file(
        "home/.config/linear/linear.toml",
        "[hooks.unlink]\non = [\"initiative-project.delete\"]\ncheck = \"~/unlink/run\"\n\
         [hooks.link]\non = [\"initiative-project.create\"]\ncheck = \"~/link/run\"\n",
    );
    let initiative = "00000000-0000-4000-9000-0000000000aa";
    cli.run(&[
        "project",
        "update",
        ID,
        "--add-initiative",
        initiative,
        "--skip-hook",
        "unlink",
    ])
    .usage_error()
    .stderr_has("No hook unlink applies to initiative-project.create");
    cli.run(&[
        "project",
        "update",
        ID,
        "--remove-initiative",
        initiative,
        "--skip-hook",
        "link",
    ])
    .usage_error()
    .stderr_has("No hook link applies to initiative-project.delete");
    assert!(api.requests().is_empty());
}

/// A dry run that finds every initiative already linked proposes no write:
/// stdout stays empty, and stderr says why.
#[test]
fn update_dry_run_with_links_already_in_place_explains_on_stderr() {
    let linked = "00000000-0000-4000-9000-00000000000a";
    let api = MockLinear::start();
    api.on(
        "GetInitiativeByIdForUpdate",
        json!({ "initiatives": { "nodes": [{ "id": linked, "name": "Alpha" }] } }),
    )
    .on(
        "GetProjectInitiativeLinksForUpdate",
        json!({ "project": {
            "id": ID, "name": "Mobile App", "url": "https://linear.app/acme/project/mobile",
            "initiativeToProjects": page(json!([
                { "id": "link-a", "initiative": { "id": linked, "name": "Alpha" } }
            ]))
        } }),
    );
    let run = Cli::for_api(&api).run(&[
        "project",
        "update",
        ID,
        "--add-initiative",
        linked,
        "--dry-run",
    ]);
    run.success()
        .stderr_has("already has the initiatives given, so there is no write to preview");
    assert_eq!(run.stdout, "");
}

/// An empty text file changes nothing, so it is refused rather than sent as
/// an update with no fields.
#[test]
fn update_refuses_an_empty_content_file_before_any_request() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .file("cwd/empty.md", "")
        .run(&["project", "update", ID, "--content-file", "empty.md"])
        .usage_error()
        .stderr_has("--content-file empty.md is empty");
    assert!(api.requests().is_empty());
}
