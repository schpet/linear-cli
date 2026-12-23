//! The `attachment` command group.
use serde_json::{Value, json};

use crate::support::{Cli, MockLinear, hooks};

const SPEC: &str = "00000000-0000-4000-8000-00000000000a";
const SHOT: &str = "00000000-0000-4000-8000-00000000000b";

fn attachment(id: &str, title: &str) -> Value {
    json!({
        "id": id, "title": title, "subtitle": null, "url": format!("https://example.com/{title}"),
        "sourceType": "url", "metadata": { "size": 12 },
        "creator": { "id": "user-1", "name": "Ada Lovelace", "displayName": "ada" },
        "createdAt": "2020-01-02T03:04:05.000Z", "updatedAt": "2020-01-02T03:04:05.000Z"
    })
}

fn page(nodes: Vec<Value>, end_cursor: Value, has_next: bool) -> Value {
    json!({ "issue": { "attachments": {
        "nodes": nodes, "pageInfo": { "hasNextPage": has_next, "endCursor": end_cursor }
    } } })
}

fn details(title: &str) -> Value {
    json!({ "attachment": { "title": title, "issue": { "identifier": "ENG-1" } } })
}

fn deleted() -> Value {
    json!({ "attachmentDelete": { "success": true } })
}

/// The variables of every `operation` request, in a fixed order.
fn sent(api: &MockLinear, operation: &str) -> Vec<Value> {
    let mut variables: Vec<Value> = api
        .requests()
        .into_iter()
        .filter(|request| request.operation.as_deref() == Some(operation))
        .map(|request| request.variables)
        .collect();
    variables.sort_by_key(Value::to_string);
    variables
}

#[test]
fn list_json_follows_pages_and_keeps_linears_field_names() {
    let api = MockLinear::start();
    api.on(
        "ListIssueAttachments",
        page(vec![attachment(SPEC, "spec")], json!("cursor-1"), true),
    )
    .on(
        "ListIssueAttachments",
        page(vec![attachment(SHOT, "shot")], Value::Null, false),
    );
    let listed = Cli::for_api(&api)
        .run(&["attachment", "list", "eng-1", "--json"])
        .success()
        .json();
    assert_eq!(
        listed,
        json!([attachment(SPEC, "spec"), attachment(SHOT, "shot")])
    );
    assert_eq!(
        sent(&api, "ListIssueAttachments"),
        [
            json!({ "id": "ENG-1", "first": 100, "after": "cursor-1" }),
            json!({ "id": "ENG-1", "first": 100, "after": null }),
        ]
    );
}

#[test]
fn list_prints_a_table_with_the_ids_the_other_commands_take() {
    let api = MockLinear::start();
    api.on(
        "ListIssueAttachments",
        page(vec![attachment(SPEC, "spec")], Value::Null, false),
    );
    let run = Cli::for_api(&api).run(&["attachment", "list", "ENG-1", "--limit", "1"]);
    run.success()
        .stdout_has("ID ")
        .stdout_has(SPEC)
        .stdout_has("https://example.com/spec");
    assert_eq!(api.variables("ListIssueAttachments")["first"], 1);
}

#[test]
fn list_says_when_an_issue_has_none_or_does_not_exist() {
    let api = MockLinear::start();
    api.on("ListIssueAttachments", page(vec![], Value::Null, false));
    Cli::for_api(&api)
        .run(&["attachment", "list", "ENG-1"])
        .success()
        .stdout_has("No attachments found on ENG-1.");

    let api = MockLinear::start();
    api.on_error("ListIssueAttachments", "Entity not found: Issue");
    Cli::for_api(&api)
        .run(&["attachment", "list", "ENG-404"])
        .not_found()
        .stderr_has("Issue not found: ENG-404");
}

fn updated(title: &str) -> Value {
    json!({ "attachmentUpdate": {
        "success": true, "attachment": { "title": title, "url": "https://example.com/spec" }
    } })
}

#[test]
fn update_with_a_title_needs_no_lookup() {
    let api = MockLinear::start();
    api.on("UpdateAttachment", updated("Final spec"));
    Cli::for_api(&api)
        .run(&[
            "attachment",
            "update",
            SPEC,
            "--title",
            "Final spec",
            "--subtitle",
            "v2",
        ])
        .success()
        .stdout_has("✓ Updated attachment Final spec\nhttps://example.com/spec");
    assert_eq!(api.operations(), ["UpdateAttachment"]);
    assert_eq!(
        api.variables("UpdateAttachment"),
        json!({ "id": SPEC, "input": { "title": "Final spec", "subtitle": "v2" } })
    );
}

/// Linear requires the title on every update, so the current one is sent.
#[test]
fn update_of_the_subtitle_alone_keeps_the_title() {
    for (flags, subtitle) in [
        (&["--subtitle", "v2"][..], json!("v2")),
        (&["--clear-subtitle"][..], Value::Null),
    ] {
        let api = MockLinear::start();
        api.on("GetAttachment", details("spec"))
            .on("UpdateAttachment", updated("spec"));
        Cli::for_api(&api)
            .run(&[&["attachment", "update", SPEC][..], flags].concat())
            .success();
        assert_eq!(
            api.variables("UpdateAttachment"),
            json!({ "id": SPEC, "input": { "title": "spec", "subtitle": subtitle } })
        );
    }
}

#[test]
fn update_reports_an_unknown_attachment() {
    let api = MockLinear::start();
    api.on_error("UpdateAttachment", "Entity not found: Attachment");
    Cli::for_api(&api)
        .run(&["attachment", "update", SPEC, "--title", "x"])
        .not_found()
        .stderr_has(&format!("Attachment not found: {SPEC}"));
}

#[test]
fn bad_input_is_a_usage_error_before_any_request() {
    let api = MockLinear::start();
    for args in [
        &["update", SPEC][..],
        &["update", "spec", "--title", "x"],
        &["update", SPEC, "--title", " "],
        &["update", SPEC, "--subtitle", "a", "--clear-subtitle"],
        &["delete", "spec", "--yes"],
        &["delete", "--yes"],
        &["delete", SPEC, "--bulk", SHOT, "--yes"],
        &["delete", "https://linear.app/acme/issue/ENG-1", "--yes"],
    ] {
        Cli::for_api(&api)
            .run(&[&["attachment"][..], args].concat())
            .usage_error();
    }
    assert!(api.requests().is_empty());
}

#[test]
fn delete_with_yes_names_the_attachment_and_its_issue() {
    let api = MockLinear::start();
    api.on("GetAttachment", details("spec"))
        .on("DeleteAttachment", deleted());
    Cli::for_api(&api)
        .run(&["attachment", "delete", &SPEC.to_uppercase(), "--yes"])
        .success()
        .stdout_has("✓ Deleted attachment spec from ENG-1");
    assert_eq!(api.variables("DeleteAttachment"), json!({ "id": SPEC }));
}

#[test]
fn delete_asks_first() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&["attachment", "delete", SPEC])
        .usage_error()
        .stderr_has("--yes");
    assert!(api.requests().is_empty());

    api.on("GetAttachment", details("spec"));
    Cli::for_api(&api)
        .run_tty(
            &["attachment", "delete", SPEC],
            &[("Delete attachment \"spec\" from ENG-1? (y/N)", "\r")],
        )
        .success()
        .stdout_has("Canceled.");
    assert_eq!(api.operations(), ["GetAttachment"]);
}

#[test]
fn delete_reports_an_unknown_attachment_without_asking() {
    let api = MockLinear::start();
    api.on_error("GetAttachment", "Entity not found: Attachment");
    // A terminal shows both streams as one.
    let run = Cli::for_api(&api).run_tty(&["attachment", "delete", SPEC], &[]);
    run.not_found()
        .stdout_has(&format!("Attachment not found: {SPEC}"));
    assert!(!run.stdout.contains("(y/N)"), "{run}");
}

#[test]
fn delete_reports_when_linear_did_not_do_it() {
    let api = MockLinear::start();
    api.on("GetAttachment", details("spec")).on(
        "DeleteAttachment",
        json!({ "attachmentDelete": { "success": false } }),
    );
    let run = Cli::for_api(&api).run(&["attachment", "delete", SPEC, "--yes"]);
    run.failure()
        .stderr_has("Linear did not delete the attachment");
    assert!(run.stdout.is_empty(), "{run}");
}

#[test]
fn delete_bulk_reads_stdin_and_reports_each_failure() {
    let api = MockLinear::start();
    api.on_variables("GetAttachment", json!({ "id": SPEC }), details("spec"))
        .on_variables_error(
            "GetAttachment",
            json!({ "id": SHOT }),
            "Entity not found: Attachment",
        )
        .on("DeleteAttachment", deleted());
    let run = Cli::for_api(&api)
        .stdin(format!("{SPEC}\n{SHOT}\n").as_bytes())
        .run(&["attachment", "delete", "--bulk-stdin", "--yes"]);
    run.not_found()
        .stderr_has("1 attachment to delete:\n  ENG-1: spec\n")
        .stderr_has("Skipping 1 attachment that could not be found:")
        .stdout_has("Completed: 1/2 attachments deleted");
    assert_eq!(sent(&api, "DeleteAttachment"), [json!({ "id": SPEC })]);
}

#[test]
fn delete_bulk_deletes_each_attachment() {
    let api = MockLinear::start();
    for (id, title) in [(SPEC, "spec"), (SHOT, "shot")] {
        api.on_variables("GetAttachment", json!({ "id": id }), details(title))
            .on("DeleteAttachment", deleted());
    }
    Cli::for_api(&api)
        .run(&["attachment", "delete", "--bulk", SPEC, SHOT, "-y"])
        .success()
        .stdout_has("✓ Successfully deleted 2 attachments");
    assert_eq!(
        sent(&api, "DeleteAttachment"),
        [json!({ "id": SPEC }), json!({ "id": SHOT })]
    );
}

/// The same UUID in upper and lower case is one attachment.
#[test]
fn delete_bulk_deletes_an_attachment_listed_in_two_spellings_once() {
    let api = MockLinear::start();
    api.on_variables("GetAttachment", json!({ "id": SPEC }), details("spec"))
        .on("DeleteAttachment", deleted());
    Cli::for_api(&api)
        .run(&[
            "attachment",
            "delete",
            "--bulk",
            SPEC,
            &SPEC.to_uppercase(),
            "-y",
        ])
        .success()
        .stderr_has("1 attachment to delete:\n  ENG-1: spec\n")
        .stdout_has("✓ Successfully deleted 1 attachment\n");
    assert_eq!(sent(&api, "DeleteAttachment"), [json!({ "id": SPEC })]);
}

#[test]
fn delete_bulk_reports_an_attachment_that_fails_after_its_lookup() {
    let api = MockLinear::start();
    for (id, title) in [(SPEC, "spec"), (SHOT, "shot")] {
        api.on_variables("GetAttachment", json!({ "id": id }), details(title));
    }
    api.on_variables("DeleteAttachment", json!({ "id": SPEC }), deleted())
        .on_variables(
            "DeleteAttachment",
            json!({ "id": SHOT }),
            json!({ "attachmentDelete": { "success": false } }),
        );
    Cli::for_api(&api)
        .run(&["attachment", "delete", "--bulk", SPEC, SHOT, "-y"])
        .failure()
        .stderr_has("2 attachments to delete:")
        .stdout_has("Completed: 1/2 attachments deleted")
        .stdout_has(&format!("  - {SHOT}"))
        .stdout_has("Linear did not delete the attachment");
}

#[test]
fn delete_bulk_does_nothing_when_declined() {
    let api = MockLinear::start();
    for (id, title) in [(SPEC, "spec"), (SHOT, "shot")] {
        api.on_variables("GetAttachment", json!({ "id": id }), details(title));
    }
    Cli::for_api(&api)
        .run_tty(
            &["attachment", "delete", "--bulk", SPEC, SHOT],
            &[("Delete 2 attachments? (y/N)", "\r")],
        )
        .success()
        .stdout_has("Canceled.");
    hooks::assert_no_writes(&api);
}

#[test]
fn delete_bulk_of_nothing_usable_fails() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&["attachment", "delete", "--bulk", "spec", "-y"])
        .failure()
        .stderr_has("not an attachment UUID");
    assert!(api.requests().is_empty());
}

#[test]
fn a_dry_run_prints_the_writes_and_sends_none() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    api.on("GetAttachment", details("spec"));
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &["attachment", "update", SPEC, "--clear-subtitle"]
        ),
        [json!({
            "v": 1, "op": "attachment.update", "workspace": null, "id": SPEC,
            "input": { "title": "spec", "subtitle": null }
        })]
    );
    for (id, title) in [(SPEC, "spec"), (SHOT, "shot")] {
        api.on_variables("GetAttachment", json!({ "id": id }), details(title));
    }
    let delete = |id: &str| json!({ "v": 1, "op": "attachment.delete", "workspace": null, "id": id, "input": {} });
    assert_eq!(
        hooks::dry_run(&api, &cli, &["attachment", "delete", "--bulk", SPEC, SHOT]),
        [delete(SPEC), delete(SHOT)]
    );
}

#[test]
fn a_hook_can_refuse_each_write() {
    let api = MockLinear::start();
    let cli = hooks::refusing(
        Cli::for_api(&api),
        &["attachment.update", "attachment.delete"],
    );
    cli.run(&["attachment", "update", SPEC, "--title", "x"])
        .refused()
        .stderr_has("Not today");
    api.on("GetAttachment", details("spec"));
    cli.run(&["attachment", "delete", SPEC, "--yes"])
        .refused()
        .stderr_has("Not today");
    hooks::assert_no_writes(&api);
}

/// One refusal stops the whole bulk delete.
#[test]
fn a_refusal_of_the_last_bulk_delete_sends_none() {
    let api = MockLinear::start();
    for (id, title) in [(SPEC, "spec"), (SHOT, "shot")] {
        api.on_variables("GetAttachment", json!({ "id": id }), details(title));
    }
    hooks::refusing_when(Cli::for_api(&api), &["attachment.delete"], SHOT)
        .run(&["attachment", "delete", "--bulk", SPEC, SHOT, "--yes"])
        .refused();
    hooks::assert_no_writes(&api);
}
