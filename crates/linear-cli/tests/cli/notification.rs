//! The `notification` command group.
use serde_json::{Value, json};

use crate::support::{Cli, MockLinear, hooks};

const FIRST: &str = "00000000-0000-4000-8000-00000000000a";
const SECOND: &str = "00000000-0000-4000-8000-00000000000b";

/// An unread notification; `changes` replaces fields.
fn notification(id: &str, title: &str, changes: Value) -> Value {
    let mut notification = json!({
        "id": id, "type": "issueNewComment", "title": title, "subtitle": "ada commented",
        "url": "https://linear.app/acme/issue/ENG-1", "inboxUrl": "https://linear.app/acme/inbox",
        "actor": { "id": "user-1", "name": "Ada Lovelace", "displayName": "ada" },
        "readAt": null, "snoozedUntilAt": null, "archivedAt": null,
        "createdAt": "2020-01-02T03:04:05.000Z", "updatedAt": "2020-01-02T03:04:05.000Z"
    });
    for (key, value) in changes.as_object().expect("an object") {
        notification[key] = value.clone();
    }
    notification
}

fn page(nodes: Vec<Value>, end_cursor: Value, has_next: bool) -> Value {
    json!({ "notifications": {
        "nodes": nodes, "pageInfo": { "hasNextPage": has_next, "endCursor": end_cursor }
    } })
}

fn updated(title: &str) -> Value {
    json!({ "notificationUpdate": { "success": true, "notification": { "title": title } } })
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
fn list_json_keeps_linears_field_names() {
    let api = MockLinear::start();
    let nodes = vec![
        notification(FIRST, "ENG-1 Crash", json!({})),
        notification(SECOND, "ENG-2 Slow", json!({ "actor": null })),
    ];
    api.on("ListNotifications", page(nodes.clone(), Value::Null, false));
    let listed = Cli::for_api(&api)
        .run(&["notification", "list", "--json"])
        .success()
        .json();
    assert_eq!(listed, json!(nodes));
    assert_eq!(
        api.variables("ListNotifications"),
        json!({ "first": 50, "after": null, "includeArchived": false })
    );
}

#[test]
fn list_shows_the_state_of_each_notification() {
    let api = MockLinear::start();
    let read = "2020-01-03T00:00:00.000Z";
    let rows = [
        ("new", json!({})),
        ("seen", json!({ "readAt": read })),
        (
            "later",
            json!({ "snoozedUntilAt": "2999-01-01T00:00:00.000Z" }),
        ),
        (
            "back",
            json!({ "snoozedUntilAt": "2020-01-01T00:00:00.000Z" }),
        ),
        ("gone", json!({ "readAt": read, "archivedAt": read })),
    ];
    let nodes = rows
        .into_iter()
        .map(|(title, changes)| notification(FIRST, title, changes))
        .collect();
    api.on("ListNotifications", page(nodes, Value::Null, false));
    let run = Cli::for_api(&api).run(&["notification", "list", "--include-archived"]);
    run.success();
    let states: Vec<_> = run
        .stdout
        .lines()
        .skip(1)
        .map(|line| {
            let mut columns = line.split_whitespace().skip(1);
            (
                columns.next().expect("a status").to_owned(),
                columns.next().expect("a title").to_owned(),
            )
        })
        .collect();
    let expected = [
        ("unread", "new"),
        ("read", "seen"),
        ("snoozed", "later"),
        ("unread", "back"),
        ("archived", "gone"),
    ]
    .map(|(status, title)| (status.to_owned(), title.to_owned()));
    assert_eq!(states, expected, "{run}");
    assert_eq!(api.variables("ListNotifications")["includeArchived"], true);
}

/// Linear cannot filter by read state, so full pages are read until enough
/// unread notifications are found, and none after that.
#[test]
fn list_unread_picks_from_full_pages() {
    let api = MockLinear::start();
    let read = json!({ "readAt": "2020-01-03T00:00:00.000Z" });
    api.on(
        "ListNotifications",
        page(
            vec![
                notification(FIRST, "seen", read.clone()),
                notification(FIRST, "new", json!({})),
            ],
            json!("cursor-1"),
            true,
        ),
    )
    .on(
        "ListNotifications",
        page(
            vec![
                notification(SECOND, "newer", json!({})),
                notification(SECOND, "extra", json!({})),
            ],
            json!("cursor-2"),
            true,
        ),
    );
    let titles: Vec<_> = Cli::for_api(&api)
        .run(&["notification", "list", "--unread", "--limit", "2", "--json"])
        .success()
        .json_nodes()
        .into_iter()
        .map(|node| node["title"].clone())
        .collect();
    assert_eq!(titles, ["new", "newer"]);
    let pages: Vec<_> = api
        .requests()
        .into_iter()
        .map(|request| request.variables)
        .collect();
    assert_eq!(
        pages,
        [
            json!({ "first": 100, "after": null, "includeArchived": false }),
            json!({ "first": 100, "after": "cursor-1", "includeArchived": false }),
        ]
    );
}

#[test]
fn list_says_when_there_are_none() {
    let read = json!({ "readAt": "2020-01-03T00:00:00.000Z" });
    let api = MockLinear::start();
    api.on("ListNotifications", page(vec![], Value::Null, false))
        .on(
            "ListNotifications",
            page(vec![notification(FIRST, "seen", read)], Value::Null, false),
        );
    let cli = Cli::for_api(&api);
    cli.run(&["notification", "list"])
        .success()
        .stdout_has("No notifications found.");
    cli.run(&["notification", "list", "--unread"])
        .success()
        .stdout_has("No unread notifications.");
}

#[test]
fn read_sends_the_time_it_was_read() {
    let api = MockLinear::start();
    api.on("UpdateNotification", updated("ENG-1 Crash"));
    Cli::for_api(&api)
        .run(&["notification", "read", &FIRST.to_uppercase()])
        .success()
        .stdout_has("✓ Marked notification ENG-1 Crash as read\n");
    let variables = api.variables("UpdateNotification");
    assert_eq!(variables["id"], FIRST);
    let input = variables["input"].as_object().expect("an input");
    assert_eq!(input.keys().collect::<Vec<_>>(), ["readAt"]);
    let read_at = input["readAt"].as_str().expect("a time");
    let read_at = chrono::DateTime::parse_from_rfc3339(read_at).expect("RFC 3339");
    let age = chrono::Utc::now().signed_duration_since(read_at);
    assert!(
        (0..=120).contains(&age.num_seconds()),
        "read {age} before now"
    );
}

#[test]
fn unread_snooze_and_unsnooze_send_only_their_field() {
    for (args, input, line) in [
        (
            &["unread", FIRST][..],
            json!({ "readAt": null }),
            "✓ Marked notification ENG-1 Crash as unread\n",
        ),
        (
            &["snooze", FIRST, "--until", "2999-01-31T09:30:00+01:00"],
            json!({ "snoozedUntilAt": "2999-01-31T08:30:00.000Z" }),
            "✓ Snoozed notification ENG-1 Crash until 2999-01-31 08:30 UTC\n",
        ),
        (
            &["snooze", FIRST, "--until", "2999-01-31"],
            json!({ "snoozedUntilAt": "2999-01-31T00:00:00.000Z" }),
            "✓ Snoozed notification ENG-1 Crash until 2999-01-31 00:00 UTC\n",
        ),
        (
            &["unsnooze", FIRST],
            json!({ "snoozedUntilAt": null }),
            "✓ Unsnoozed notification ENG-1 Crash\n",
        ),
    ] {
        let api = MockLinear::start();
        api.on("UpdateNotification", updated("ENG-1 Crash"));
        Cli::for_api(&api)
            .run(&[&["notification"][..], args].concat())
            .success()
            .stdout_has(line);
        assert_eq!(
            api.variables("UpdateNotification"),
            json!({ "id": FIRST, "input": input })
        );
    }
}

/// Linear may leave the notification out of its reply; it is then named by
/// its ID.
#[test]
fn archive_and_unarchive_take_a_reply_with_or_without_the_notification() {
    for (command, operation, field, entity, line) in [
        (
            "archive",
            "ArchiveNotification",
            "notificationArchive",
            json!({ "title": "ENG-1 Crash" }),
            "✓ Archived notification ENG-1 Crash\n".to_owned(),
        ),
        (
            "unarchive",
            "UnarchiveNotification",
            "notificationUnarchive",
            Value::Null,
            format!("✓ Unarchived notification {FIRST}\n"),
        ),
    ] {
        let api = MockLinear::start();
        api.on(
            operation,
            json!({ field: { "success": true, "entity": entity } }),
        );
        Cli::for_api(&api)
            .run(&["notification", command, FIRST])
            .success()
            .stdout_has(&line);
        assert_eq!(api.variables(operation), json!({ "id": FIRST }));
    }
}

#[test]
fn failures_are_reported() {
    let api = MockLinear::start();
    api.on_error("UpdateNotification", "Entity not found: Notification")
        .on(
            "ArchiveNotification",
            json!({ "notificationArchive": { "success": false, "entity": null } }),
        );
    let cli = Cli::for_api(&api);
    cli.run(&["notification", "read", FIRST])
        .not_found()
        .stderr_has(&format!("Notification not found: {FIRST}"));
    cli.run(&["notification", "archive", FIRST])
        .failure()
        .stderr_has("Failed to archive notification")
        .stderr_has("Linear did not change the notification");
}

#[test]
fn bad_input_is_a_usage_error_before_any_request() {
    let api = MockLinear::start();
    for args in [
        &["read"][..],
        &["read", "ENG-1"],
        &["read", FIRST, "--bulk", SECOND],
        &["snooze", FIRST],
        &["snooze", FIRST, "--until", "tomorrow"],
        &["snooze", FIRST, "--until", "2020-01-01"],
        &["list", "--limit", "0"],
    ] {
        Cli::for_api(&api)
            .run(&[&["notification"][..], args].concat())
            .usage_error();
    }
    let run = Cli::for_api(&api).run(&["notification", "snooze", FIRST, "--until", "2020-01-01"]);
    run.usage_error()
        .stderr_has("The snooze time is in the past");
    // The time it suggests is one it would take.
    let (_, hint) = run.stderr.split_once("such as ").expect("a suggestion");
    let suggested = hint.split(". ").next().expect("a time").trim();
    let suggested = suggested.trim_end_matches('.');
    let suggested = chrono::DateTime::parse_from_rfc3339(suggested).expect("RFC 3339");
    assert!(suggested > chrono::Utc::now(), "{run}");
    assert!(api.requests().is_empty());
}

/// The same UUID in upper and lower case is one notification.
#[test]
fn bulk_changes_a_notification_listed_in_two_spellings_once() {
    let api = MockLinear::start();
    api.on("UpdateNotification", updated("ENG-1 Crash"));
    Cli::for_api(&api)
        .run(&[
            "notification",
            "unread",
            "--bulk",
            &FIRST.to_uppercase(),
            FIRST,
        ])
        .success()
        .stdout_has("✓ Successfully marked as unread 1 notification\n");
    assert_eq!(api.variables("UpdateNotification")["id"], FIRST);
}

#[test]
fn bulk_changes_each_and_reports_the_failures() {
    let api = MockLinear::start();
    let unread = |id: &str| json!({ "id": id, "input": { "readAt": null } });
    api.on_variables("UpdateNotification", unread(FIRST), updated("ENG-1 Crash"))
        .on_variables_error(
            "UpdateNotification",
            unread(SECOND),
            "Entity not found: Notification",
        );
    let run = Cli::for_api(&api).run(&[
        "notification",
        "unread",
        "--bulk",
        FIRST,
        SECOND,
        "not-an-id",
    ]);
    run.failure()
        .stderr_has("Skipping 1 notification that could not be looked up:\n  not-an-id: ")
        .stdout_has("Completed: 1/3 notifications marked as unread")
        .stdout_has(&format!("  - {SECOND}: Notification not found: {SECOND}"));
    assert_eq!(
        sent(&api, "UpdateNotification"),
        [unread(FIRST), unread(SECOND)]
    );
}

#[test]
fn bulk_reads_the_ids_from_stdin() {
    let api = MockLinear::start();
    for _ in 0..2 {
        api.on(
            "ArchiveNotification",
            json!({ "notificationArchive": { "success": true, "entity": null } }),
        );
    }
    Cli::for_api(&api)
        .stdin(format!("{FIRST}\n{SECOND}\n").as_bytes())
        .run(&["notification", "archive", "--bulk-stdin"])
        .success()
        .stdout_has("✓ Successfully archived 2 notifications");
    assert_eq!(
        sent(&api, "ArchiveNotification"),
        [json!({ "id": FIRST }), json!({ "id": SECOND })]
    );
}

#[test]
fn a_dry_run_prints_the_writes_and_sends_none() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    let envelope = |op: &str, id: &str, input: Value| json!({ "v": 1, "op": op, "workspace": null, "id": id, "input": input });
    for (command, op, input) in [
        ("unread", "notification.update", json!({ "readAt": null })),
        (
            "unsnooze",
            "notification.update",
            json!({ "snoozedUntilAt": null }),
        ),
        ("archive", "notification.archive", json!({})),
        ("unarchive", "notification.unarchive", json!({})),
    ] {
        assert_eq!(
            hooks::dry_run(
                &api,
                &cli,
                &["notification", command, "--bulk", FIRST, SECOND]
            ),
            [
                envelope(op, FIRST, input.clone()),
                envelope(op, SECOND, input)
            ]
        );
    }
    assert!(api.requests().is_empty());
}

#[test]
fn a_hook_can_refuse_or_rewrite_a_change() {
    let api = MockLinear::start();
    let cli = hooks::refusing(
        Cli::for_api(&api),
        &[
            "notification.update",
            "notification.archive",
            "notification.unarchive",
        ],
    );
    for command in ["read", "unread", "unsnooze", "archive", "unarchive"] {
        cli.run(&["notification", command, FIRST])
            .refused()
            .stderr_has("Not today");
    }
    assert!(api.requests().is_empty());

    // The time a hook prints is sent, and one that is no time is an error.
    let rewriting = |time: &str| {
        Cli::for_api(&api)
            .file(
                "home/.config/linear/linear.toml",
                "[hooks.later]\non = [\"notification.update\"]\nrewrite = \"~/later/run\"\n",
            )
            .script(
                "home/later/run",
                &format!("echo '{{\"input\":{{\"snoozedUntilAt\":\"{time}\"}}}}'"),
            )
    };
    let args = ["notification", "snooze", FIRST, "--until", "2999-01-01"];
    api.on("UpdateNotification", updated("ENG-1 Crash"));
    rewriting("2999-02-01T00:00:00Z").run(&args).success();
    assert_eq!(
        api.variables("UpdateNotification"),
        json!({ "id": FIRST, "input": { "snoozedUntilAt": "2999-02-01T00:00:00.000Z" } })
    );
    rewriting("soon").run(&args).failure();
    assert_eq!(api.operations(), ["UpdateNotification"]);
}
