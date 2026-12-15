//! The `label` command group.
use serde_json::{Value, json};

use crate::support::{Cli, MockLinear, hooks};
use crate::team::{resolve_vars, resolved};

const ENG_ID: &str = "team-eng-id";
const LABEL_UUID: &str = "abcdefab-1234-4678-90ab-abcdefabcdef";

pub(crate) fn label(id: &str, name: &str, team: Value) -> Value {
    json!({
        "id": id, "name": name, "description": null, "color": "#ff0000", "team": team,
        "isGroup": false, "groupType": null, "parent": null
    })
}

fn eng() -> Value {
    json!({ "key": "ENG", "name": "Engineering" })
}

fn labels(nodes: Vec<Value>, end_cursor: Value, has_next: bool) -> Value {
    json!({ "issueLabels": {
        "nodes": nodes,
        "pageInfo": { "hasNextPage": has_next, "endCursor": end_cursor }
    } })
}

fn team_or_workspace_filter() -> Value {
    json!({ "or": [{ "team": { "key": { "eq": "ENG" } } }, { "team": { "null": true } }] })
}

#[test]
fn list_json_follows_pages() {
    let api = MockLinear::start();
    let bug = label("l-bug", "Bug", eng());
    let shared = label("l-shared", "Shared", Value::Null);
    api.on(
        "GetIssueLabels",
        labels(vec![bug.clone()], json!("cursor-1"), true),
    )
    .on(
        "GetIssueLabels",
        labels(vec![shared.clone()], Value::Null, false),
    );
    let listed = Cli::for_api(&api)
        .run(&["label", "list", "--json"])
        .success()
        .json_nodes();
    let mut names: Vec<&str> = listed
        .iter()
        .map(|node| node["name"].as_str().expect("label name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Bug", "Shared"]);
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
fn list_text_shows_names_and_teams() {
    let api = MockLinear::start();
    api.on(
        "GetIssueLabels",
        labels(vec![label("l-bug", "Bug", eng())], Value::Null, false),
    );
    Cli::for_api(&api)
        .run(&["label", "list"])
        .success()
        .stdout_has("Bug")
        .stdout_has("ENG");
}

#[test]
fn list_scopes_to_the_configured_team_plus_workspace_labels() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved(ENG_ID, "ENG", "Engineering"))
        .on("GetIssueLabels", labels(vec![], Value::Null, false));
    Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "eng")
        .run(&["label", "list", "--json"])
        .success();
    assert_eq!(api.variables("ResolveTeam"), resolve_vars("ENG"));
    assert_eq!(
        api.variables("GetIssueLabels"),
        json!({ "first": 100, "filter": team_or_workspace_filter() })
    );
}

#[test]
fn list_scope_flags_conflict() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    cli.run(&["label", "list", "--workspace-only", "--all-teams"])
        .usage_error();
    cli.run(&["label", "list", "--all-teams", "--team", "ENG"])
        .usage_error();
}

#[test]
fn list_all_ignores_the_configured_team() {
    let api = MockLinear::start();
    api.on("GetIssueLabels", labels(vec![], Value::Null, false));
    Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "ENG")
        .run(&["label", "list", "--all-teams", "--json"])
        .success();
    assert_eq!(api.variables("GetIssueLabels"), json!({ "first": 100 }));
}

#[test]
fn list_team_flag_resolves_the_team() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved(ENG_ID, "ENG", "Engineering"))
        .on("GetIssueLabels", labels(vec![], Value::Null, false));
    Cli::for_api(&api)
        .run(&["label", "list", "--team", "Engineering", "--json"])
        .success();
    assert_eq!(api.variables("ResolveTeam"), resolve_vars("Engineering"));
    assert_eq!(
        api.variables("GetIssueLabels"),
        json!({ "first": 100, "filter": team_or_workspace_filter() })
    );
}

#[test]
fn list_workspace_only_filters_to_labels_without_a_team() {
    let api = MockLinear::start();
    api.on("GetIssueLabels", labels(vec![], Value::Null, false));
    Cli::for_api(&api)
        .run(&["label", "list", "--workspace-only", "--json"])
        .success();
    assert_eq!(
        api.variables("GetIssueLabels"),
        json!({ "first": 100, "filter": { "team": { "null": true } } })
    );
}

fn created(name: &str) -> Value {
    let mut created = label("l-new", name, eng());
    created["description"] = json!("Crashes");
    created["color"] = json!("#abcdef");
    json!({ "issueLabelCreate": { "success": true, "issueLabel": created } })
}

#[test]
fn create_team_label_sends_all_fields() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved(ENG_ID, "ENG", "Engineering"))
        .on("CreateIssueLabel", created("Bug"));
    Cli::for_api(&api)
        .run(&[
            "label", "create", "-n", "Bug", "-c", "#ABCDEF", "-d", "Crashes", "-t", "eng",
        ])
        .success()
        .stdout_has("Bug");
    assert_eq!(api.variables("ResolveTeam"), resolve_vars("eng"));
    assert_eq!(
        api.variables("CreateIssueLabel"),
        json!({ "input": {
            "name": "Bug", "color": "#ABCDEF", "description": "Crashes", "teamId": ENG_ID
        } })
    );
}

#[test]
fn create_workspace_label_defaults_the_color() {
    let api = MockLinear::start();
    api.on("CreateIssueLabel", created("Shared"));
    Cli::for_api(&api)
        .run(&["label", "create", "-n", "Shared"])
        .success();
    let input = &api.variables("CreateIssueLabel")["input"];
    assert_eq!(input["name"], "Shared");
    assert!(input["color"].is_string());
    assert!(input.get("teamId").is_none());
}

#[test]
fn create_reports_unsuccessful_mutations() {
    let api = MockLinear::start();
    api.on(
        "CreateIssueLabel",
        json!({ "issueLabelCreate": { "success": false, "issueLabel": null } }),
    );
    Cli::for_api(&api)
        .run(&["label", "create", "-n", "Bug"])
        .failure();
}

pub(crate) fn by_name(nodes: Vec<Value>) -> Value {
    labels(nodes, Value::Null, false)
}

fn deleted() -> Value {
    json!({ "issueLabelDelete": { "success": true } })
}

#[test]
fn delete_by_name_deletes_the_matching_label() {
    let api = MockLinear::start();
    api.on(
        "GetLabelByName",
        by_name(vec![label("l-bug", "Bug", eng())]),
    )
    .on("DeleteIssueLabel", deleted());
    Cli::for_api(&api)
        .run(&["label", "delete", "Bug", "--yes"])
        .success()
        .stdout_has("Bug");
    assert_eq!(
        api.variables("GetLabelByName"),
        json!({ "name": "Bug", "first":100 })
    );
    assert_eq!(api.variables("DeleteIssueLabel"), json!({ "id": "l-bug" }));
}

#[test]
fn delete_by_name_with_team_picks_that_teams_label() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved(ENG_ID, "ENG", "Engineering"))
        .on(
            "GetLabelByName",
            by_name(vec![
                label("l-shared", "Bug", Value::Null),
                label("l-eng", "Bug", eng()),
            ]),
        )
        .on("DeleteIssueLabel", deleted());
    Cli::for_api(&api)
        .run(&["label", "delete", "Bug", "--team", "ENG", "--yes"])
        .success();
    assert_eq!(api.variables("DeleteIssueLabel"), json!({ "id": "l-eng" }));
}

#[test]
fn delete_by_id_looks_the_label_up_directly() {
    let api = MockLinear::start();
    api.on(
        "GetLabelById",
        json!({ "issueLabel": label(LABEL_UUID, "Bug", eng()) }),
    )
    .on("DeleteIssueLabel", deleted());
    Cli::for_api(&api)
        .run(&["label", "delete", LABEL_UUID, "--yes"])
        .success();
    assert_eq!(api.variables("GetLabelById"), json!({ "id": LABEL_UUID }));
    assert_eq!(
        api.variables("DeleteIssueLabel"),
        json!({ "id": LABEL_UUID })
    );
}

#[test]
fn delete_ambiguous_name_fails_without_deleting() {
    let api = MockLinear::start();
    api.on(
        "GetLabelByName",
        by_name(vec![
            label("l-1", "Bug", eng()),
            label("l-2", "Bug", json!({ "key": "OPS", "name": "Ops" })),
        ]),
    );
    Cli::for_api(&api)
        .run(&["label", "delete", "Bug", "--yes"])
        .failure();
}

#[test]
fn delete_without_yes_refuses_before_any_request() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&["label", "delete", "Bug"])
        .usage_error()
        .stderr_has("--yes");
}

#[test]
fn delete_by_name_uses_the_configured_team() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved(ENG_ID, "ENG", "Engineering"))
        .on(
            "GetLabelByName",
            by_name(vec![
                label("l-ops", "Bug", json!({ "key": "OPS", "name": "Ops" })),
                label("l-eng", "Bug", eng()),
            ]),
        )
        .on("DeleteIssueLabel", deleted());
    Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "eng")
        .run(&["label", "delete", "Bug", "--yes"])
        .success()
        .stdout_has("Bug (ENG)");
    assert_eq!(api.variables("DeleteIssueLabel"), json!({ "id": "l-eng" }));
}

#[test]
fn delete_falls_back_to_the_workspace_label() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved(ENG_ID, "ENG", "Engineering"))
        .on(
            "GetLabelByName",
            by_name(vec![
                label("l-ops", "Bug", json!({ "key": "OPS", "name": "Ops" })),
                label("l-shared", "Bug", Value::Null),
            ]),
        )
        .on("DeleteIssueLabel", deleted());
    Cli::for_api(&api)
        .run(&["label", "delete", "Bug", "--team", "ENG", "--yes"])
        .success();
    assert_eq!(
        api.variables("DeleteIssueLabel"),
        json!({ "id": "l-shared" })
    );
}

#[test]
fn delete_missing_label_is_not_found() {
    let api = MockLinear::start();
    api.on("GetLabelByName", by_name(vec![]));
    Cli::for_api(&api)
        .run(&["label", "delete", "Nope", "--yes"])
        .not_found()
        .stderr_has("Label not found: Nope");
}

#[test]
fn create_without_a_name_needs_a_terminal() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&["label", "create", "-c", "#ABCDEF"])
        .usage_error()
        .stderr_has("--name");
}

#[test]
fn create_rejects_a_bad_color_before_any_request() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&["label", "create", "-n", "Bug", "-c", "red"])
        .usage_error();
}

#[test]
fn create_and_delete_dry_runs_print_the_write_and_send_none() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    api.on("ResolveTeam", resolved(ENG_ID, "ENG", "Engineering"));
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &["label", "create", "-n", "Bug", "-c", "#ABCDEF", "-t", "eng"]
        ),
        [
            json!({ "v": 1, "op": "label.create", "workspace": null, "input": {
            "name": "Bug", "color": "#ABCDEF", "teamId": ENG_ID
        } })
        ]
    );
    // No --yes: a dry run asks nothing.
    api.on(
        "GetLabelById",
        json!({ "issueLabel": label(LABEL_UUID, "Bug", eng()) }),
    );
    assert_eq!(
        hooks::dry_run(&api, &cli, &["label", "delete", LABEL_UUID]),
        [
            json!({ "v": 1, "op": "label.delete", "workspace": null, "id": LABEL_UUID,
                 "input": {} })
        ]
    );
}

#[test]
fn a_refusing_check_stops_a_label_write() {
    let api = MockLinear::start();
    let cli = hooks::refusing(
        Cli::for_api(&api),
        &["label.create", "label.update", "label.delete"],
    );
    cli.run(&["label", "create", "-n", "Bug"])
        .refused()
        .stderr_has("gate: Not today");
    api.on(
        "GetLabelById",
        json!({ "issueLabel": label(LABEL_UUID, "Bug", eng()) }),
    );
    cli.run(&["label", "update", LABEL_UUID, "--name", "Defect"])
        .refused()
        .stderr_has("gate: Not today");
    api.on("GetLabelById", json!({ "issueLabel": group(eng()) }));
    api.on(
        "GetGroupChildren",
        json!({"issueLabel":{"children":{"nodes":[]}}}),
    );
    cli.run(&["label", "delete", LABEL_UUID, "--yes"])
        .refused()
        .stderr_has("gate: Not today");
    hooks::assert_no_writes(&api);
}

pub(crate) fn group(team: Value) -> Value {
    let mut item = label(LABEL_UUID, "Area", team);
    item["isGroup"] = json!(true);
    item["groupType"] = json!("multiSelect");
    item
}

#[test]
fn group_filters_use_the_whole_list_before_limiting() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    let mut child = label("child", "API", eng());
    child["parent"] = json!({"id": LABEL_UUID, "name":"Area","groupType":"multiSelect"});
    for _ in 0..3 {
        api.on(
            "GetIssueLabels",
            labels(vec![child.clone()], json!("next"), true),
        )
        .on(
            "GetIssueLabels",
            labels(vec![group(eng())], Value::Null, false),
        );
    }
    cli.run(&["label", "list"])
        .success()
        .stdout_has("multi")
        .stdout_has("Area");
    let groups = cli
        .run(&["label", "list", "--groups-only", "--limit", "1", "--json"])
        .success()
        .json_nodes();
    assert_eq!(groups, [group(eng())]);
    let children = cli
        .run(&["label", "list", "--parent", "area", "--json"])
        .success()
        .json_nodes();
    assert_eq!(children, [child]);
}

#[test]
fn create_group_and_inherit_parent_color_in_the_right_scope() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &[
                "label",
                "create",
                "--name",
                "Area",
                "--group",
                "--group-type",
                "multi",
                "--color",
                "#abcdef"
            ]
        )[0]["input"],
        json!({"name":"Area","color":"#abcdef","isGroup":true,"groupType":"multiSelect"})
    );
    api.on("ResolveTeam", resolved(ENG_ID, "ENG", "Engineering"))
        .on(
            "GetLabelByName",
            by_name(vec![group(eng()), label("other", "Area", Value::Null)]),
        );
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &[
                "label", "create", "--name", "API", "--parent", "Area", "--team", "ENG"
            ]
        )[0]["input"],
        json!({"name":"API","color":"#ff0000","parentId":LABEL_UUID,"teamId":ENG_ID})
    );
}

#[test]
fn update_uses_the_targets_scope_and_clears_only_explicit_fields() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    let child = label("child", "API", eng());
    api.on("GetLabelByName", by_name(vec![child.clone()]))
        .on("GetLabelById", json!({"issueLabel":group(eng())}))
        .on("GetLabelByName", by_name(vec![child]));
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &["label", "update", "API", "--parent", LABEL_UUID]
        ),
        [
            json!({"op":"label.update","v":1,"id":"child","workspace":null,"input":{"parentId":LABEL_UUID}})
        ]
    );
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &[
                "label",
                "update",
                "API",
                "--clear-parent",
                "--clear-description"
            ]
        )[0]["input"],
        json!({"parentId":null,"description":null})
    );
}

#[test]
fn rename_and_change_selection_in_one_update() {
    let api = MockLinear::start();
    let mut result = group(eng());
    result["name"] = json!("Platform");
    result["groupType"] = json!("singleSelect");
    api.on("GetLabelByName", by_name(vec![group(eng())])).on(
        "UpdateIssueLabel",
        json!({"issueLabelUpdate":{"success":true,"issueLabel":result}}),
    );
    Cli::for_api(&api)
        .run(&[
            "label",
            "update",
            "Area",
            "--name",
            "Platform",
            "--group-type",
            "single",
        ])
        .success()
        .stdout_has("Platform")
        .stdout_has("single");
    assert_eq!(
        api.variables("UpdateIssueLabel"),
        json!({"id":LABEL_UUID,"input":{"name":"Platform","groupType":"singleSelect"}})
    );
}

#[test]
fn invalid_combinations_fail_before_lookup() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    for args in [
        &["label", "create", "--group", "--parent", "Area"][..],
        &["label", "create", "--group-type", "multi"],
        &["label", "update", "Area", "--team", "ENG"],
        &["label", "update", "Area", "--group-type", "many"],
        &[
            "label",
            "update",
            "Area",
            "--parent",
            "Type",
            "--clear-parent",
        ],
        &[
            "label",
            "update",
            "Area",
            "--group-type",
            "multi",
            "--parent",
            "Type",
        ],
        &["label", "list", "--parent", "Area", "--groups-only"],
    ] {
        cli.run(args).usage_error();
    }
    assert!(api.requests().is_empty());
}

#[test]
fn reject_the_wrong_kind_or_scope_before_writing() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    api.on("GetLabelById", json!({"issueLabel":group(eng())}))
        .on("GetLabelByName", by_name(vec![group(eng())]))
        .on("GetLabelByName", by_name(vec![label("api", "API", eng())]));
    cli.run(&["label", "create", "--name", "API", "--parent", LABEL_UUID])
        .usage_error()
        .stderr_has("--team");
    cli.run(&["label", "update", "Area", "--parent", "Other"])
        .usage_error()
        .stderr_has("group");
    cli.run(&["label", "update", "API", "--group-type", "multi"])
        .usage_error()
        .stderr_has("group");
    hooks::assert_no_writes(&api);
}

#[test]
fn deleting_a_group_requires_it_to_be_empty_even_with_yes() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    for children in [json!([{"id":"child","name":"API"}]), json!([])] {
        api.on("GetLabelById", json!({"issueLabel":group(eng())}))
            .on(
                "GetGroupChildren",
                json!({"issueLabel":{"children":{"nodes":children}}}),
            );
    }
    let args = ["label", "delete", LABEL_UUID, "--yes"];
    cli.run(&args)
        .failure()
        .stderr_has("API")
        .stderr_has("--clear-parent");
    hooks::assert_no_writes(&api);
    api.on("DeleteIssueLabel", deleted());
    cli.run(&args).success().stdout_has("group");
}

#[test]
fn list_parent_distinguishes_empty_unknown_and_ambiguous_groups() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    let mut workspace = group(Value::Null);
    workspace["id"] = json!("other");
    for _ in 0..3 {
        api.on(
            "GetIssueLabels",
            labels(vec![group(eng()), workspace.clone()], Value::Null, false),
        );
    }
    cli.run(&["label", "list", "--parent", "Area"])
        .usage_error()
        .stderr_has("UUID");
    cli.run(&["label", "list", "--parent", "Unknown"])
        .not_found();
    assert!(
        cli.run(&["label", "list", "--parent", LABEL_UUID, "--json"])
            .success()
            .json_nodes()
            .is_empty()
    );
}
