//! The `initiative-update` and `project-update` command groups (timeline status posts).
use serde_json::{Value, json};

use crate::support::{Cli, MockLinear, Run, assert_json, hooks};

const INITIATIVE_ID: &str = "6a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
const PROJECT_ID: &str = "85d3dad6-136e-49ff-9593-33dc4b22b5ee";

fn initiative_created(health: Value) -> Value {
    json!({
        "initiativeUpdateCreate": {
            "success": true,
            "initiativeUpdate": {
                "id": "update-1", "body": "Shipped", "health": health,
                "url": "https://linear.app/acme/initiative/roadmap/updates#update-1",
                "createdAt": "2026-03-01T00:00:00.000Z",
                "initiative": { "name": "Roadmap", "slugId": "1a2b3c4d5e6f" }
            }
        }
    })
}

fn project_created(health: Value) -> Value {
    json!({
        "projectUpdateCreate": {
            "success": true,
            "projectUpdate": {
                "id": "update-2", "body": "Shipped", "health": health,
                "url": "https://linear.app/acme/project/mobile/updates#update-2",
                "createdAt": "2026-03-01T00:00:00.000Z",
                "project": { "name": "Mobile", "slugId": "mobile-abc" }
            }
        }
    })
}

#[test]
fn initiative_create_posts_body_and_health() {
    let api = MockLinear::start();
    api.on(
        "CreateInitiativeUpdate",
        initiative_created(json!("atRisk")),
    );
    Cli::for_api(&api)
        .run(&[
            "initiative-update",
            "create",
            INITIATIVE_ID,
            "--body",
            "Shipped",
            "--health",
            "atRisk",
        ])
        .success()
        .stdout_has("Roadmap")
        .stdout_has("https://linear.app/acme/initiative/roadmap/updates#update-1");
    assert_eq!(api.operations(), ["CreateInitiativeUpdate"]);
    assert_eq!(
        api.variables("CreateInitiativeUpdate"),
        json!({ "input": { "initiativeId": INITIATIVE_ID, "body": "Shipped", "health": "atRisk" } })
    );
}

#[test]
fn initiative_create_resolves_names_and_reads_body_files() {
    let api = MockLinear::start();
    api.on(
        "ResolveInitiativeBySlug",
        json!({ "initiatives": { "nodes": [] } }),
    )
    .on(
        "ResolveInitiativeByName",
        json!({ "initiatives": { "nodes": [
            { "id": INITIATIVE_ID, "name": "Roadmap", "slugId": "1a2b3c4d5e6f" }
        ] } }),
    )
    .on("CreateInitiativeUpdate", initiative_created(Value::Null));
    Cli::for_api(&api)
        .file("cwd/update.md", "## Progress\n\n- shipped, finally\n")
        .run(&[
            "initiative-update",
            "create",
            "Roadmap",
            "--body-file",
            "update.md",
        ])
        .success();
    assert_eq!(
        api.variables("ResolveInitiativeBySlug"),
        json!({ "slugId": "Roadmap", "includeArchived": false })
    );
    assert_eq!(
        api.variables("ResolveInitiativeByName"),
        json!({ "name": "Roadmap", "includeArchived": false })
    );
    let input = &api.variables("CreateInitiativeUpdate")["input"];
    assert_eq!(input["initiativeId"], INITIATIVE_ID);
    assert_eq!(
        input["body"].as_str().map(str::trim_end),
        Some("## Progress\n\n- shipped, finally")
    );
}

#[test]
fn initiative_create_rejects_unknown_health_before_any_request() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&[
            "initiative-update",
            "create",
            INITIATIVE_ID,
            "--body",
            "x",
            "--health",
            "great",
        ])
        .usage_error()
        .stderr_has("great");
    assert!(api.requests().is_empty());
}

#[test]
fn project_create_rejects_unknown_health_before_any_request() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&[
            "project-update",
            "create",
            PROJECT_ID,
            "--body",
            "x",
            "--health",
            "great",
        ])
        .usage_error()
        .stderr_has("great");
    assert!(api.requests().is_empty());
}

#[test]
fn initiative_create_interactive_requires_a_terminal() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&[
            "initiative-update",
            "create",
            INITIATIVE_ID,
            "--interactive",
        ])
        .usage_error()
        .stderr_has("terminal");
    assert!(api.requests().is_empty());
}

fn initiative_updates() -> Value {
    json!({
        "initiative": {
            "name": "Roadmap", "slugId": "1a2b3c4d5e6f",
            "initiativeUpdates": { "nodes": [
                {
                    "id": "update-1", "body": "Shipped the beta", "health": "onTrack",
                    "url": "https://linear.app/acme/initiative/roadmap/updates#update-1",
                    "createdAt": "2026-03-01T00:00:00.000Z", "user": { "name": "Ada", "displayName": "ada" }
                },
                {
                    "id": "update-0", "body": "Kickoff", "health": "atRisk",
                    "url": "https://linear.app/acme/initiative/roadmap/updates#update-0",
                    "createdAt": "2026-02-01T00:00:00.000Z", "user": null
                }
            ], "pageInfo": { "hasNextPage": false, "endCursor": null } }
        }
    })
}

#[test]
fn initiative_list_json_returns_updates() {
    let api = MockLinear::start();
    api.on("ListInitiativeUpdates", initiative_updates());
    let run = Cli::for_api(&api).run(&[
        "initiative-update",
        "list",
        INITIATIVE_ID,
        "--limit",
        "5",
        "--json",
    ]);
    assert_update_keys(&run);
    assert_json(
        &run.success().json(),
        &initiative_updates()["initiative"]["initiativeUpdates"]["nodes"],
    );
    assert_eq!(
        api.variables("ListInitiativeUpdates"),
        json!({ "id": INITIATIVE_ID, "first": 5 })
    );
}

#[test]
fn initiative_list_text_shows_updates() {
    let api = MockLinear::start();
    api.on("ListInitiativeUpdates", initiative_updates());
    Cli::for_api(&api)
        .run(&["initiative-update", "list", INITIATIVE_ID])
        .success()
        .stdout_has("Shipped the beta")
        .stdout_has("Kickoff");
    assert_eq!(
        api.variables("ListInitiativeUpdates"),
        json!({ "id": INITIATIVE_ID, "first": 10 })
    );
}

#[test]
fn list_rejects_a_zero_limit() {
    let cli = Cli::new();
    cli.run(&["initiative-update", "list", INITIATIVE_ID, "--limit", "0"])
        .usage_error();
    cli.run(&["project-update", "list", PROJECT_ID, "--limit", "0"])
        .usage_error();
}

#[test]
fn project_create_posts_body_and_health() {
    let api = MockLinear::start();
    api.on("CreateProjectUpdate", project_created(json!("offTrack")));
    Cli::for_api(&api)
        .run(&[
            "project-update",
            "create",
            PROJECT_ID,
            "--body",
            "Shipped",
            "--health",
            "offTrack",
        ])
        .success()
        .stdout_has("https://linear.app/acme/project/mobile/updates#update-2");
    assert_eq!(
        api.variables("CreateProjectUpdate"),
        json!({ "input": { "projectId": PROJECT_ID, "body": "Shipped", "health": "offTrack" } })
    );
}

#[test]
fn project_create_resolves_project_names() {
    let api = MockLinear::start();
    api.on(
        "GetProjectIdByName",
        json!({ "projects": { "nodes": [{ "id": PROJECT_ID }] } }),
    )
    .on("CreateProjectUpdate", project_created(Value::Null));
    Cli::for_api(&api)
        .run(&["project-update", "create", "Mobile", "--body", "Shipped"])
        .success();
    assert_eq!(
        api.variables("GetProjectIdByName"),
        json!({ "name": "Mobile" })
    );
    assert_eq!(
        api.variables("CreateProjectUpdate")["input"]["projectId"],
        PROJECT_ID
    );
}

#[test]
fn project_create_reads_a_piped_body() {
    let api = MockLinear::start();
    api.on("CreateProjectUpdate", project_created(Value::Null));
    Cli::for_api(&api)
        .stdin(b"Shipped\n")
        .run(&["project-update", "create", PROJECT_ID])
        .success();
    let input = &api.variables("CreateProjectUpdate")["input"];
    assert_eq!(input["body"].as_str().map(str::trim_end), Some("Shipped"));
}

#[test]
fn project_create_reports_graphql_errors() {
    let api = MockLinear::start();
    api.on_error("CreateProjectUpdate", "Project is archived");
    Cli::for_api(&api)
        .run(&["project-update", "create", PROJECT_ID, "--body", "x"])
        .failure()
        .stderr_has("Project is archived");
}

fn project_updates(has_next: bool) -> Value {
    json!({
        "project": {
            "name": "Mobile", "slugId": "mobile-abc",
            "projectUpdates": {
                "nodes": [{
                    "id": "update-2", "body": "Beta is out", "health": "onTrack",
                    "url": "https://linear.app/acme/project/mobile/updates#update-2",
                    "createdAt": "2026-03-01T00:00:00.000Z",
                    "user": { "name": "Ada Lovelace", "displayName": "ada" }
                }],
                "pageInfo": { "hasNextPage": has_next, "endCursor": "cursor-1" }
            }
        }
    })
}

#[test]
fn project_list_json_returns_updates() {
    let api = MockLinear::start();
    api.on("ListProjectUpdates", project_updates(false));
    let run = Cli::for_api(&api).run(&["project-update", "list", PROJECT_ID, "--json"]);
    assert_update_keys(&run);
    assert_json(
        &run.success().json(),
        &project_updates(false)["project"]["projectUpdates"]["nodes"],
    );
    assert_eq!(
        api.variables("ListProjectUpdates"),
        json!({ "id": PROJECT_ID, "first": 10 })
    );
}

#[test]
fn project_list_text_shows_updates() {
    let api = MockLinear::start();
    api.on("ListProjectUpdates", project_updates(true));
    Cli::for_api(&api)
        .run(&["project-update", "list", PROJECT_ID, "--limit", "1"])
        .success()
        .stdout_has("Beta is out");
    assert_eq!(
        api.variables("ListProjectUpdates"),
        json!({ "id": PROJECT_ID, "first": 1 })
    );
}

#[test]
fn project_list_unknown_project_fails() {
    let api = MockLinear::start();
    api.on("ListProjectUpdates", json!({ "project": null }));
    Cli::for_api(&api)
        .run(&["project-update", "list", PROJECT_ID])
        .not_found()
        .stderr_has(PROJECT_ID);
}

#[test]
fn both_lists_render_the_same_table() {
    let api = MockLinear::start();
    api.on("ListInitiativeUpdates", initiative_updates())
        .on("ListProjectUpdates", project_updates(false));
    let cli = Cli::for_api(&api);
    let initiative = cli.run(&["initiative-update", "list", INITIATIVE_ID]);
    let project = cli.run(&["project-update", "list", PROJECT_ID]);
    let lines = |run: &Run| -> Vec<String> {
        run.success()
            .stdout
            .lines()
            .map(|line| line.trim_end().to_owned())
            .collect()
    };
    let initiative = lines(&initiative);
    let project = lines(&project);
    let cells = |line: &str| -> Vec<String> {
        line.split("  ")
            .map(str::trim)
            .filter(|cell| !cell.is_empty())
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        cells(&initiative[0]),
        ["DATE", "HEALTH", "AUTHOR", "UPDATE"]
    );
    assert_eq!(
        cells(&initiative[1])[1..],
        ["On Track", "ada", "Shipped the beta"]
    );
    assert_eq!(cells(&initiative[2])[1..], ["At Risk", "-", "Kickoff"]);
    assert_eq!(initiative.len(), 3, "{initiative:?}");
    assert_eq!(cells(&project[0]), cells(&initiative[0]));
    assert_eq!(cells(&project[1])[1..], ["On Track", "ada", "Beta is out"]);
}

#[test]
fn create_reads_a_missing_body_file_as_an_error_before_any_request() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&[
            "project-update",
            "create",
            PROJECT_ID,
            "--body-file",
            "missing.md",
        ])
        .failure()
        .stderr_has("missing.md");
    assert!(api.requests().is_empty());
}

#[test]
fn initiative_create_reports_lookup_failures() {
    let api = MockLinear::start();
    api.on_error("ResolveInitiativeBySlug", "Rate limited");
    Cli::for_api(&api)
        .run(&["initiative-update", "create", "Roadmap", "--body", "x"])
        .failure()
        .stderr_has("Rate limited");
    assert!(
        !api.operations()
            .contains(&"CreateInitiativeUpdate".to_owned())
    );
}

#[test]
fn create_warns_that_an_unreadable_reply_may_have_created_it() {
    let api = MockLinear::start();
    api.on_raw("CreateInitiativeUpdate", 200, "not json");
    Cli::for_api(&api)
        .run(&[
            "initiative-update",
            "create",
            INITIATIVE_ID,
            "--body",
            "Shipped",
        ])
        .failure()
        .stderr_has("status update may already exist");
}

fn assert_update_keys(run: &Run) {
    let json = run.success().json();
    let row = json[0].as_object().expect("update object");
    assert_eq!(
        row.keys().map(String::as_str).collect::<Vec<_>>(),
        ["id", "body", "health", "url", "createdAt", "user"]
    );
    if let Some(user) = row["user"].as_object() {
        assert_eq!(
            user.keys().map(String::as_str).collect::<Vec<_>>(),
            ["name", "displayName"]
        );
    }
}

#[test]
fn lists_preserve_unknown_health_and_author_fallbacks() {
    for (command, id, operation, parent, connection) in [
        (
            "project-update",
            PROJECT_ID,
            "ListProjectUpdates",
            "project",
            "projectUpdates",
        ),
        (
            "initiative-update",
            INITIATIVE_ID,
            "ListInitiativeUpdates",
            "initiative",
            "initiativeUpdates",
        ),
    ] {
        for (user, author) in [
            (
                json!({"name": "Full Name", "displayName": "handle"}),
                "handle",
            ),
            (json!({"name": "Full Name", "displayName": ""}), "Full Name"),
            (json!({"name": "", "displayName": ""}), "-"),
            (Value::Null, "-"),
        ] {
            let mut reply = if parent == "project" {
                project_updates(false)
            } else {
                initiative_updates()
            };
            reply[parent][connection]["nodes"][0]["health"] = json!("futureHealth");
            reply[parent][connection]["nodes"][0]["user"] = user.clone();
            let api = MockLinear::start();
            api.on(operation, reply.clone())
                .on(operation, reply.clone());
            let cli = Cli::for_api(&api);
            let run = cli.run(&[command, "list", id, "--json"]);
            assert_update_keys(&run);
            assert_json(&run.success().json(), &reply[parent][connection]["nodes"]);
            let text = cli.run(&[command, "list", id]);
            let first = text
                .success()
                .stdout
                .lines()
                .nth(1)
                .expect("first update row");
            let columns: Vec<_> = first
                .split("  ")
                .map(str::trim)
                .filter(|cell| !cell.is_empty())
                .collect();
            assert_eq!(columns[1], "futureHealth", "{first}");
            assert_eq!(columns[2], author, "{first}");
        }
    }
}

#[test]
fn project_list_preserves_null_health_and_user() {
    let mut reply = project_updates(false);
    reply["project"]["projectUpdates"]["nodes"][0]["health"] = Value::Null;
    reply["project"]["projectUpdates"]["nodes"][0]["user"] = Value::Null;
    let api = MockLinear::start();
    api.on("ListProjectUpdates", reply.clone())
        .on("ListProjectUpdates", reply.clone());
    let cli = Cli::for_api(&api);
    let run = cli.run(&["project-update", "list", PROJECT_ID, "--json"]);
    assert_json(
        &run.success().json(),
        &reply["project"]["projectUpdates"]["nodes"],
    );
    assert_update_keys(&run);
    let run = cli.run(&["project-update", "list", PROJECT_ID]);
    let row = run.success().stdout.lines().nth(1).expect("update row");
    let columns: Vec<_> = row
        .split("  ")
        .map(str::trim)
        .filter(|cell| !cell.is_empty())
        .collect();
    assert_eq!(columns[1], "-", "missing health: {row}");
    assert_eq!(columns[2], "-", "missing author: {row}");
}

/// An editor that writes `Shipped the beta` into the file it is given.
const EDITOR: &str = "printf 'Shipped the beta\\n' > \"$1\"";

fn editor_cli(api: &MockLinear, script: &str) -> Cli {
    Cli::for_api(api)
        .stub_bin("editor", script)
        .env("VISUAL", "editor")
}

fn project_name(api: &MockLinear) {
    api.on(
        "GetProjectName",
        json!({ "project": { "id": PROJECT_ID, "name": "Mobile" } }),
    );
}

#[test]
fn project_create_on_a_terminal_asks_for_health_and_confirms_after_the_editor() {
    let api = MockLinear::start();
    project_name(&api);
    api.on("CreateProjectUpdate", project_created(json!("atRisk")));
    editor_cli(&api, EDITOR)
        .run_tty(
            &["project-update", "create", PROJECT_ID],
            &[
                // The second choice, At Risk.
                ("Health:", "\x1b[B\r"),
                ("Post this update to project \"Mobile\"? (y/N)", "y\r"),
            ],
        )
        .success()
        .stdout_has("Created status update for Mobile");
    assert_eq!(
        api.variables("CreateProjectUpdate"),
        json!({ "input": { "projectId": PROJECT_ID, "body": "Shipped the beta", "health": "atRisk" } })
    );
}

#[test]
fn project_create_on_a_terminal_posts_nothing_unless_confirmed() {
    let api = MockLinear::start();
    project_name(&api);
    editor_cli(&api, EDITOR)
        .run_tty(
            &[
                "project-update",
                "create",
                PROJECT_ID,
                "--health",
                "on-track",
            ],
            &[("(y/N)", "\r")],
        )
        .success()
        .stdout_has("Canceled.");
    assert_eq!(api.operations(), ["GetProjectName"]);
}

#[test]
fn initiative_create_cancels_when_the_editor_is_left_empty() {
    let api = MockLinear::start();
    api.on(
        "GetInitiativeName",
        json!({ "initiative": { "id": INITIATIVE_ID, "name": "Roadmap", "slugId": "1a2b3c4d5e6f" } }),
    );
    editor_cli(&api, ": > \"$1\"")
        .run_tty(&["initiative-update", "create", INITIATIVE_ID], &[])
        .success()
        .stdout_has("No content entered.")
        .stdout_has("Canceled.");
    assert_eq!(api.operations(), ["GetInitiativeName"]);
}

#[test]
fn create_with_yes_posts_the_edited_update_without_asking() {
    let api = MockLinear::start();
    api.on("CreateProjectUpdate", project_created(json!("onTrack")));
    let run = editor_cli(&api, EDITOR).run_tty(
        &[
            "project-update",
            "create",
            PROJECT_ID,
            "--health",
            "on-track",
            "--yes",
        ],
        &[],
    );
    run.success();
    assert!(!run.stdout.contains("(y/N)"), "{run}");
    assert_eq!(api.operations(), ["CreateProjectUpdate"]);
}

#[test]
fn create_rejects_a_blank_body_before_any_request() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api).file("cwd/empty.md", "\n  \n");
    cli.run(&[
        "project-update",
        "create",
        PROJECT_ID,
        "--body-file",
        "empty.md",
    ])
    .usage_error()
    .stderr_has("Body file is empty: empty.md");
    cli.run(&[
        "initiative-update",
        "create",
        INITIATIVE_ID,
        "--body",
        "   ",
    ])
    .usage_error()
    .stderr_has("only whitespace");
    assert!(api.requests().is_empty());
}

#[test]
fn create_without_a_body_is_a_usage_error_before_any_request() {
    let api = MockLinear::start();
    for stdin in [&b""[..], b"\n", b"  \n\t\n"] {
        Cli::for_api(&api)
            .stdin(stdin)
            .run(&[
                "project-update",
                "create",
                PROJECT_ID,
                "--health",
                "onTrack",
            ])
            .usage_error()
            .stderr_has("No update body given")
            .stderr_has("--body-file");
    }
    Cli::for_api(&api)
        .run(&["initiative-update", "create", INITIATIVE_ID, "--no-input"])
        .usage_error()
        .stderr_has("No update body given");
    assert!(api.requests().is_empty());
}

#[test]
fn create_reads_the_body_from_stdin_with_a_dash() {
    let api = MockLinear::start();
    api.on("CreateInitiativeUpdate", initiative_created(Value::Null));
    Cli::for_api(&api)
        .stdin(b"\xef\xbb\xbfShipped it\n")
        .run(&[
            "initiative-update",
            "create",
            INITIATIVE_ID,
            "--body-file",
            "-",
        ])
        .success();
    assert_eq!(
        api.variables("CreateInitiativeUpdate")["input"]["body"],
        "Shipped it"
    );
    Cli::for_api(&api)
        .stdin(b" \n")
        .run(&["project-update", "create", PROJECT_ID, "--body-file", "-"])
        .usage_error()
        .stderr_has("Body file is empty: stdin");
}

// Editing a status update.

const UPDATE_ID: &str = "0f9e8d7c-6b5a-4c3d-8e2f-1a0b9c8d7e6f";

fn project_edited(health: Value) -> Value {
    json!({
        "projectUpdateUpdate": {
            "success": true,
            "projectUpdate": {
                "health": health,
                "url": "https://linear.app/acme/project/mobile/updates#update-2",
                "project": { "name": "Mobile" }
            }
        }
    })
}

fn initiative_edited(health: Value) -> Value {
    json!({
        "initiativeUpdateUpdate": {
            "success": true,
            "initiativeUpdate": {
                "health": health,
                "url": "https://linear.app/acme/initiative/roadmap/updates#update-1",
                "initiative": { "name": "Roadmap" }
            }
        }
    })
}

#[test]
fn project_update_edits_only_the_body() {
    let api = MockLinear::start();
    api.on("UpdateProjectUpdate", project_edited(json!("onTrack")));
    Cli::for_api(&api)
        .run(&[
            "project-update",
            "update",
            UPDATE_ID,
            "--body",
            "Shipped the beta",
        ])
        .success()
        .stdout_has("Updated status update for Mobile")
        .stdout_has("https://linear.app/acme/project/mobile/updates#update-2")
        .stdout_has("Health: On Track");
    assert_eq!(api.operations(), ["UpdateProjectUpdate"]);
    assert_eq!(
        api.variables("UpdateProjectUpdate"),
        json!({ "id": UPDATE_ID, "input": { "body": "Shipped the beta" } })
    );
}

#[test]
fn initiative_update_with_only_health_ignores_piped_text() {
    let api = MockLinear::start();
    api.on(
        "UpdateInitiativeUpdate",
        initiative_edited(json!("offTrack")),
    );
    Cli::for_api(&api)
        .stdin(b"not the update\n")
        .run(&[
            "initiative-update",
            "update",
            UPDATE_ID,
            "--health",
            "offTrack",
        ])
        .success()
        .stdout_has("Updated status update for Roadmap");
    assert_eq!(api.operations(), ["UpdateInitiativeUpdate"]);
    assert_eq!(
        api.variables("UpdateInitiativeUpdate"),
        json!({ "id": UPDATE_ID, "input": { "health": "offTrack" } })
    );
}

#[test]
fn update_sends_a_body_file_and_health_in_one_write() {
    let api = MockLinear::start();
    api.on("UpdateProjectUpdate", project_edited(json!("atRisk")));
    Cli::for_api(&api)
        .file(
            "cwd/update.md",
            "\u{feff}Slipping a week\n\n  - waiting on review\n",
        )
        .run(&[
            "project-update",
            "update",
            UPDATE_ID,
            "--body-file",
            "update.md",
            "--health",
            "at-risk",
        ])
        .success();
    assert_eq!(
        api.variables("UpdateProjectUpdate"),
        json!({ "id": UPDATE_ID, "input": {
            "body": "Slipping a week\n\n  - waiting on review",
            "health": "atRisk"
        } })
    );
}

#[test]
fn update_reads_piped_text_when_given_no_flags() {
    let api = MockLinear::start();
    api.on("UpdateInitiativeUpdate", initiative_edited(Value::Null));
    Cli::for_api(&api)
        .stdin(b"Back on track\n")
        .run(&["initiative-update", "update", UPDATE_ID])
        .success();
    assert_eq!(
        api.variables("UpdateInitiativeUpdate"),
        json!({ "id": UPDATE_ID, "input": { "body": "Back on track" } })
    );
    Cli::for_api(&api)
        .stdin(b" \n")
        .run(&["project-update", "update", UPDATE_ID])
        .usage_error()
        .stderr_has("No update body given");
    assert_eq!(api.operations(), ["UpdateInitiativeUpdate"]);
}

#[test]
fn update_refuses_bad_input_before_any_request() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&["project-update", "update", "update-2", "--body", "x"])
        .usage_error()
        .stderr_has("invalid value 'update-2' for '<UPDATE-ID>': not a status update ID")
        .stderr_has("list <PROJECT or INITIATIVE> --json");
    // Before any config is read.
    Cli::for_api(&api)
        .run(&[
            "--config-file",
            "missing.toml",
            "project-update",
            "update",
            "update-2",
            "--health",
            "on-track",
        ])
        .usage_error()
        .stderr_has("not a status update ID");
    Cli::for_api(&api)
        .file("cwd/empty.md", "\n")
        .run(&[
            "initiative-update",
            "update",
            UPDATE_ID,
            "--body-file",
            "empty.md",
            "--health",
            "onTrack",
        ])
        .usage_error()
        .stderr_has("Body file is empty: empty.md");
    Cli::for_api(&api)
        .run_tty(&["project-update", "update", UPDATE_ID, "--no-input"], &[])
        .usage_error()
        .stdout_has("Nothing to update");
    assert!(api.requests().is_empty());
}

#[test]
fn update_reports_a_missing_update_and_an_unsuccessful_reply() {
    let api = MockLinear::start();
    api.on_error("UpdateProjectUpdate", "Entity not found: ProjectUpdate");
    Cli::for_api(&api)
        .run(&["project-update", "update", UPDATE_ID, "--health", "onTrack"])
        .not_found()
        .stderr_has("Failed to update project update")
        .stderr_has(UPDATE_ID);
    let api = MockLinear::start();
    let mut reply = initiative_edited(Value::Null);
    reply["initiativeUpdateUpdate"]["success"] = json!(false);
    api.on("UpdateInitiativeUpdate", reply);
    let run = Cli::for_api(&api).run(&["initiative-update", "update", UPDATE_ID, "--body", "x"]);
    run.failure()
        .stderr_has("Linear did not update the status update");
    assert!(!run.stdout.contains("Updated"), "{run}");
    let api = MockLinear::start();
    api.on_raw("UpdateInitiativeUpdate", 200, "not json");
    Cli::for_api(&api)
        .run(&["initiative-update", "update", UPDATE_ID, "--body", "x"])
        .failure()
        .stderr_has("may already be updated");
    assert_eq!(api.operations(), ["UpdateInitiativeUpdate"]);
}

#[test]
fn update_without_a_parent_in_the_reply_names_the_update() {
    let api = MockLinear::start();
    let mut reply = project_edited(Value::Null);
    reply["projectUpdateUpdate"]["projectUpdate"]["project"] = Value::Null;
    api.on("UpdateProjectUpdate", reply);
    Cli::for_api(&api)
        .run(&["project-update", "update", UPDATE_ID, "--body", "x"])
        .success()
        .stdout_has(&format!("Updated status update for {UPDATE_ID}"))
        .stdout_has("updates#update-2");
}

/// An editor that appends a line to the text it is given.
const APPEND: &str = "printf '\\n  - and docs\\n' >> \"$1\"";

#[test]
fn update_on_a_terminal_edits_the_current_text() {
    let api = MockLinear::start();
    api.on(
        "GetProjectUpdateBody",
        json!({ "projectUpdate": { "body": "    make beta\n\nShipped\n\n  - the beta" } }),
    );
    api.on("UpdateProjectUpdate", project_edited(Value::Null));
    editor_cli(&api, APPEND)
        .run_tty(
            &["project-update", "update", UPDATE_ID],
            &[("Save the edited update? (y/N)", "y\r")],
        )
        .success()
        .stdout_has("Updated status update for Mobile");
    assert_eq!(
        api.operations(),
        ["GetProjectUpdateBody", "UpdateProjectUpdate"]
    );
    assert_eq!(
        api.variables("GetProjectUpdateBody"),
        json!({ "id": UPDATE_ID })
    );
    assert_eq!(
        api.variables("UpdateProjectUpdate"),
        json!({ "id": UPDATE_ID, "input": { "body": "    make beta\n\nShipped\n\n  - the beta\n  - and docs" } })
    );
}

/// The first line's indentation is Markdown, so changing only it is an edit.
#[test]
fn update_on_a_terminal_keeps_leading_indentation() {
    let api = MockLinear::start();
    api.on(
        "GetProjectUpdateBody",
        json!({ "projectUpdate": { "body": "    make beta" } }),
    );
    api.on("UpdateProjectUpdate", project_edited(Value::Null));
    editor_cli(&api, "printf '  make beta\\n' > \"$1\"")
        .run_tty(
            &["project-update", "update", UPDATE_ID],
            &[("Save the edited update? (y/N)", "y\r")],
        )
        .success();
    assert_eq!(
        api.variables("UpdateProjectUpdate")["input"]["body"],
        "  make beta"
    );
}

#[test]
fn update_on_a_terminal_sends_nothing_when_unchanged_or_declined() {
    let api = MockLinear::start();
    let current = json!({ "initiativeUpdate": { "body": "Shipped" } });
    api.on("GetInitiativeUpdateBody", current.clone())
        .on("GetInitiativeUpdateBody", current);
    editor_cli(&api, ":")
        .run_tty(&["initiative-update", "update", UPDATE_ID], &[])
        .success()
        .stdout_has("No changes");
    editor_cli(&api, APPEND)
        .run_tty(
            &["initiative-update", "update", UPDATE_ID],
            &[("(y/N)", "\r")],
        )
        .success()
        .stdout_has("Canceled.");
    assert_eq!(
        api.operations(),
        ["GetInitiativeUpdateBody", "GetInitiativeUpdateBody"]
    );
}

#[test]
fn create_and_update_dry_runs_print_the_write_and_send_none() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &[
                "project-update",
                "create",
                PROJECT_ID,
                "--body",
                "Shipped",
                "--health",
                "offTrack",
            ]
        ),
        [
            json!({ "v": 1, "op": "project-update.create", "workspace": null, "input": {
            "projectId": PROJECT_ID, "body": "Shipped", "health": "offTrack"
        } })
        ]
    );
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &[
                "initiative-update",
                "create",
                INITIATIVE_ID,
                "--body",
                "Shipped"
            ]
        ),
        [
            json!({ "v": 1, "op": "initiative-update.create", "workspace": null, "input": {
            "initiativeId": INITIATIVE_ID, "body": "Shipped"
        } })
        ]
    );
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &["project-update", "update", UPDATE_ID, "--body", "Shipped"]
        ),
        [
            json!({ "v": 1, "op": "project-update.update", "workspace": null, "id": UPDATE_ID,
                 "input": { "body": "Shipped" } })
        ]
    );
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &[
                "initiative-update",
                "update",
                UPDATE_ID,
                "--health",
                "atRisk"
            ]
        ),
        [
            json!({ "v": 1, "op": "initiative-update.update", "workspace": null, "id": UPDATE_ID,
                 "input": { "health": "atRisk" } })
        ]
    );
}

#[test]
fn a_refusing_check_stops_a_status_update() {
    let api = MockLinear::start();
    let cli = hooks::refusing(
        Cli::for_api(&api),
        &["project-update.create", "initiative-update.update"],
    );
    cli.run(&["project-update", "create", PROJECT_ID, "--body", "Shipped"])
        .refused()
        .stderr_has("gate: Not today");
    cli.run(&[
        "initiative-update",
        "update",
        UPDATE_ID,
        "--health",
        "atRisk",
    ])
    .refused()
    .stderr_has("gate: Not today");
    assert!(api.requests().is_empty());
}

/// `cli` writing its temporary files to an empty `tmp`, and that directory.
pub fn sandbox_tmp(cli: Cli) -> (Cli, std::path::PathBuf) {
    let cli = cli.file("tmp/.keep", "");
    let tmp = cli.path("tmp");
    std::fs::remove_file(tmp.join(".keep")).expect("empty the temporary directory");
    let cli = cli.env("TMPDIR", &tmp.display().to_string());
    (cli, tmp)
}

/// The one draft saved in `tmp`, and its text.
pub fn only_draft(tmp: &std::path::Path) -> (String, String) {
    let drafts: Vec<_> = std::fs::read_dir(tmp)
        .expect("temporary directory")
        .map(|entry| entry.expect("entry").path())
        .collect();
    let [draft] = drafts.as_slice() else {
        panic!("one draft: {drafts:?}")
    };
    (
        draft.display().to_string(),
        std::fs::read_to_string(draft).expect("draft"),
    )
}

/// An update typed in the editor, new or edited, survives a refusal, saved
/// where the error says; one given as a flag is not saved.
#[test]
fn a_typed_status_update_is_saved_when_a_hook_refuses_it() {
    let api = MockLinear::start();
    let (cli, tmp) = sandbox_tmp(hooks::refusing(
        editor_cli(&api, EDITOR),
        &["project-update.create"],
    ));
    let run = cli.run_tty(
        &[
            "project-update",
            "create",
            PROJECT_ID,
            "--health",
            "on-track",
            "--yes",
        ],
        &[],
    );
    run.refused().stdout_has("Not today");
    let (path, text) = only_draft(&tmp);
    assert_eq!(text, "Shipped the beta");
    run.stdout_has(&format!(
        "Your status update is saved in {path}; to try again without retyping it, pass `--body-file {path}`."
    ));
    hooks::assert_no_writes(&api);

    let api = MockLinear::start();
    api.on(
        "GetInitiativeUpdateBody",
        json!({ "initiativeUpdate": { "body": "Shipped" } }),
    );
    let (cli, tmp) = sandbox_tmp(hooks::refusing(
        editor_cli(&api, APPEND),
        &["initiative-update.update"],
    ));
    let run = cli.run_tty(
        &["initiative-update", "update", UPDATE_ID],
        &[("Save the edited update? (y/N)", "y\r")],
    );
    run.refused().stdout_has("Your status update is saved in");
    assert_eq!(only_draft(&tmp).1, "Shipped\n  - and docs");
    hooks::assert_no_writes(&api);

    let api = MockLinear::start();
    let (cli, tmp) = sandbox_tmp(hooks::refusing(
        Cli::for_api(&api),
        &["project-update.create"],
    ));
    cli.run(&["project-update", "create", PROJECT_ID, "--body", "Shipped"])
        .refused();
    assert_eq!(std::fs::read_dir(&tmp).expect("tmp").count(), 0);
}
