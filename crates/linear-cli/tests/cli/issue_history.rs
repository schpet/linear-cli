//! `issue history`: the timeline of an issue's records and comments.
use serde_json::{Value, json};

use crate::support::{Cli, MockLinear};

const ISSUE_URL: &str = "https://linear.app/acme/issue/ENG-1/fix-the-widget";

fn user(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "name": format!("{name} Person"),
        "displayName": name,
        "url": format!("https://linear.app/acme/profiles/{name}"),
    })
}

fn bot(name: &str, kind: &str, on_behalf_of: Option<&str>) -> Value {
    json!({ "id": null, "name": name, "type": kind, "subType": null, "userDisplayName": on_behalf_of })
}

fn state(id: &str, name: &str, kind: &str) -> Value {
    json!({ "id": id, "name": name, "type": kind })
}

/// A history record with every selected field null except `fields`.
fn record(id: &str, created_at: &str, fields: Value) -> Value {
    let mut record = json!({ "id": id, "createdAt": created_at, "updatedAt": created_at });
    for key in [
        "actorId",
        "actor",
        "botActor",
        "fromStateId",
        "toStateId",
        "fromState",
        "toState",
        "autoClosed",
        "fromAssigneeId",
        "toAssigneeId",
        "fromAssignee",
        "toAssignee",
        "fromDelegate",
        "toDelegate",
        "fromPriority",
        "toPriority",
        "fromEstimate",
        "toEstimate",
        "fromDueDate",
        "toDueDate",
        "fromTitle",
        "toTitle",
        "addedLabelIds",
        "removedLabelIds",
        "addedLabels",
        "removedLabels",
        "fromProjectId",
        "toProjectId",
        "fromProject",
        "toProject",
        "fromProjectMilestone",
        "toProjectMilestone",
        "fromCycleId",
        "toCycleId",
        "fromCycle",
        "toCycle",
        "fromParentId",
        "toParentId",
        "fromParent",
        "toParent",
        "fromTeamId",
        "toTeamId",
        "fromTeam",
        "toTeam",
        "relationChanges",
        "attachmentId",
        "attachment",
        "updatedDescription",
        "descriptionUpdatedBy",
        "addedToReleaseIds",
        "removedFromReleaseIds",
        "addedToReleases",
        "removedFromReleases",
        "fromSlaType",
        "toSlaType",
        "fromSlaStartedAt",
        "toSlaStartedAt",
        "fromSlaBreachesAt",
        "toSlaBreachesAt",
        "fromSlaBreached",
        "toSlaBreached",
        "archived",
        "autoArchived",
        "trashed",
        "toConvertedProjectId",
        "toConvertedProject",
        "changes",
    ] {
        record[key] = Value::Null;
    }
    for (key, value) in fields.as_object().expect("fields") {
        record[key] = value.clone();
    }
    record
}

fn comment(id: &str, created_at: &str, author: Value, body: &str, parent: Option<&str>) -> Value {
    json!({
        "id": id,
        "body": body,
        "quotedText": null,
        "createdAt": created_at,
        "editedAt": null,
        "url": format!("{ISSUE_URL}#comment-{id}"),
        "user": author,
        "externalUser": null,
        "botActor": null,
        "parent": parent.map(|id| json!({ "id": id })),
        "resolvedAt": null,
        "resolvingCommentId": null,
        "resolvingUser": null,
    })
}

fn page(nodes: Vec<Value>, cursor: Option<&str>) -> Value {
    json!({ "nodes": nodes, "pageInfo": { "hasNextPage": cursor.is_some(), "endCursor": cursor } })
}

#[derive(Clone, Copy, PartialEq)]
enum Comments {
    /// Asked for, over two pages.
    Listed,
    /// Asked for, but their second page fails.
    PageFails,
    /// Not asked for (`--no-comments`).
    Omitted,
    /// Not asked for, but sent anyway.
    Unwanted,
}

/// Records split over two pages, and comments as `comments` says, newest
/// first as Linear sends them.
fn api(comments: Comments) -> MockLinear {
    let opened = record(
        "r2",
        "2026-05-01T10:00:00.000Z",
        json!({
            "actorId": "u-sam",
            "actor": user("u-sam", "sam"),
            "addedLabelIds": ["l-bug"],
            "addedLabels": [{ "id": "l-bug", "name": "bug", "color": "#f00" }],
            "relationChanges": [{ "identifier": "ENG-2", "type": "ab" }],
            "toParentId": "i-5",
            "toParent": { "id": "i-5", "identifier": "ENG-5", "title": "Widget epic", "url": "https://linear.app/acme/issue/ENG-5/widget-epic" },
        }),
    );
    let started = record(
        "r3",
        "2026-05-02T14:30:00.000Z",
        json!({
            "actorId": "u-kim",
            "actor": user("u-kim", "kim"),
            "fromStateId": "s-todo",
            "toStateId": "s-doing",
            "fromState": state("s-todo", "Todo", "unstarted"),
            "toState": state("s-doing", "In Progress", "started"),
        }),
    );
    let assigned = record(
        "r4",
        "2026-05-02T14:31:00.000Z",
        json!({
            "actor": user("u-kim", "kim"),
            "toAssigneeId": "u-kim",
            "toAssignee": user("u-kim", "kim"),
            "fromPriority": 0,
            "toPriority": 2,
        }),
    );
    let linked = record(
        "r5",
        "2026-05-03T08:00:00.000Z",
        json!({
            "botActor": bot("GitHub", "github", Some("kim")),
            "attachmentId": "a-1",
            "attachment": { "id": "a-1", "title": "Fix the widget #12", "url": "https://github.com/acme/app/pull/12", "sourceType": "github" },
        }),
    );
    let closed = record(
        "r6",
        "2026-05-03T09:00:00.000Z",
        json!({
            "botActor": bot("Linear", "workflow", None),
            "fromStateId": "s-doing",
            "toStateId": "s-done",
            "fromState": state("s-doing", "In Progress", "started"),
            "toState": state("s-done", "Done", "completed"),
            "toProjectId": "p-1",
            "toProject": { "id": "p-1", "name": "Launch", "url": "https://linear.app/acme/project/launch-bea01" },
            "relationChanges": [{ "identifier": "ENG-3", "type": "xr" }],
        }),
    );
    let edited = record(
        "r7",
        "2026-05-03T09:30:00.000Z",
        json!({
            "updatedDescription": true,
            "descriptionUpdatedBy": [user("u-kim", "kim"), user("u-sam", "sam")],
        }),
    );
    let mut root = comment(
        "c-root",
        "2026-05-01T12:00:00.000Z",
        user("u-sam", "sam"),
        "Looks **broken** on Safari.\n\nSteps follow.",
        None,
    );
    root["resolvedAt"] = json!("2026-05-03T10:00:00.000Z");
    root["resolvingCommentId"] = json!("c-reply");
    root["resolvingUser"] = user("u-kim", "kim");
    let reply = comment(
        "c-reply",
        "2026-05-02T15:00:00.000Z",
        user("u-kim", "kim"),
        "Fixed in [#12](https://github.com/acme/app/pull/12)",
        Some("c-root"),
    );
    let mut issue = json!({
        "id": "issue-1",
        "identifier": "ENG-1",
        "title": "Fix the widget",
        "url": ISSUE_URL,
        "createdAt": "2026-05-01T09:00:00.000Z",
        "creator": user("u-sam", "sam"),
        "externalUserCreator": null,
        "botActor": null,
        "history": page(vec![assigned, started, opened], Some("history-cursor")),
    });
    if comments != Comments::Omitted {
        issue["comments"] = page(vec![root], Some("comment-cursor"));
    }
    let api = MockLinear::start();
    api.on("GetIssueHistory", json!({ "issue": issue }));
    if comments == Comments::Unwanted {
        return api;
    }
    api.on(
        "GetIssueHistoryPage",
        json!({ "issue": { "history": page(vec![edited, closed, linked], None) } }),
    );
    match comments {
        Comments::Listed => {
            api.on(
                "GetIssueHistoryCommentsPage",
                json!({ "issue": { "comments": page(vec![reply], None) } }),
            );
        }
        Comments::PageFails => {
            api.on_error("GetIssueHistoryCommentsPage", "Rate limit exceeded");
        }
        Comments::Omitted | Comments::Unwanted => {}
    }
    api
}

const TIMELINE: &str = "\
# [ENG-1](<https://linear.app/acme/issue/ENG-1/fix-the-widget>): Fix the widget

## 2026-05-01

- 09:00 [@sam](<https://linear.app/acme/profiles/sam>) created the issue
- 10:00 [@sam](<https://linear.app/acme/profiles/sam>):
  - made the issue a sub-issue of [ENG-5](<https://linear.app/acme/issue/ENG-5/widget-epic>)
  - added the label **bug**
  - marked the issue as blocked by [ENG-2](<https://linear.app/acme/issue/ENG-2>)
- 12:00 [@sam](<https://linear.app/acme/profiles/sam>) [commented](<https://linear.app/acme/issue/ENG-1/fix-the-widget#comment-c-root>): “Looks broken on Safari. Steps follow.”

## 2026-05-02

- 14:30 [@kim](<https://linear.app/acme/profiles/kim>) changed the status from **Todo** to **In Progress**
- 14:31 [@kim](<https://linear.app/acme/profiles/kim>):
  - assigned the issue to [@kim](<https://linear.app/acme/profiles/kim>)
  - changed the priority from No priority to High
- 15:00 [@kim](<https://linear.app/acme/profiles/kim>) [replied](<https://linear.app/acme/issue/ENG-1/fix-the-widget#comment-c-reply>): “Fixed in #12”

## 2026-05-03

- 08:00 GitHub (for kim) linked [Fix the widget #12](<https://github.com/acme/app/pull/12>) (github)
- 09:00 Linear:
  - changed the status from **In Progress** to **Done**
  - added the issue to project [Launch](<https://linear.app/acme/project/launch-bea01>)
  - unblocked [ENG-3](<https://linear.app/acme/issue/ENG-3>)
- 09:30 [@kim](<https://linear.app/acme/profiles/kim>) updated the description with [@sam](<https://linear.app/acme/profiles/sam>)
- 10:00 [@kim](<https://linear.app/acme/profiles/kim>) resolved [a thread](<https://linear.app/acme/issue/ENG-1/fix-the-widget#comment-c-root>) (“Looks broken on Safari. Steps follow.”)
";

#[test]
fn piped_history_is_a_linked_markdown_timeline_oldest_first() {
    let api = api(Comments::Listed);
    let run = Cli::for_api(&api).run(&["issue", "history", "ENG-1"]);
    run.success();
    assert_eq!(run.stdout, TIMELINE, "{run}");
    assert_eq!(
        api.variables("GetIssueHistory"),
        json!({ "id": "ENG-1", "includeComments": true })
    );
    assert_eq!(
        api.variables("GetIssueHistoryPage"),
        json!({ "id": "issue-1", "first": 100, "after": "history-cursor" })
    );
    assert_eq!(
        api.variables("GetIssueHistoryCommentsPage"),
        json!({ "id": "issue-1", "first": 100, "after": "comment-cursor" })
    );
    for (operation, selection) in [
        (
            "GetIssueHistory",
            "history(first:100,includeArchived:true,orderBy:createdAt)",
        ),
        (
            "GetIssueHistory",
            "comments(first:100,includeArchived:true,orderBy:createdAt)@include(if:$includeComments)",
        ),
        (
            "GetIssueHistoryCommentsPage",
            "comments(first:$first,after:$after,includeArchived:true,orderBy:createdAt)",
        ),
        (
            "GetIssueHistoryPage",
            "history(first:$first,after:$after,includeArchived:true,orderBy:createdAt)",
        ),
    ] {
        let query = api
            .request(operation)
            .query
            .replace(char::is_whitespace, "");
        assert!(query.contains(selection), "{operation}: {query}");
    }
}

#[test]
fn json_is_the_issue_with_its_records_and_comments_oldest_first() {
    let api = api(Comments::Listed);
    let json = Cli::for_api(&api)
        .run(&["issue", "history", "ENG-1", "--json"])
        .success()
        .json();
    let ids = |key: &str| -> Vec<String> {
        json[key]
            .as_array()
            .expect("array")
            .iter()
            .map(|node| node["id"].as_str().expect("id").to_owned())
            .collect()
    };
    assert_eq!(ids("history"), ["r2", "r3", "r4", "r5", "r6", "r7"]);
    assert_eq!(ids("comments"), ["c-root", "c-reply"]);
    assert_eq!(json["identifier"], json!("ENG-1"));
    assert_eq!(json["creator"]["displayName"], json!("sam"));
    assert_eq!(
        json["history"][4]["relationChanges"],
        json!([{ "identifier": "ENG-3", "type": "xr" }])
    );
    let mut keys: Vec<_> = json.as_object().expect("object").keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "botActor",
            "comments",
            "createdAt",
            "creator",
            "externalUserCreator",
            "history",
            "id",
            "identifier",
            "title",
            "url"
        ]
    );
}

#[test]
fn no_comments_leaves_them_out_without_asking_for_them() {
    let api = api(Comments::Omitted);
    let json = Cli::for_api(&api)
        .run(&["issue", "history", "ENG-1", "--json", "--no-comments"])
        .success()
        .json();
    assert!(json.get("comments").is_none(), "{json}");
    assert_eq!(json["history"].as_array().map(Vec::len), Some(6));
    assert_eq!(
        api.variables("GetIssueHistory"),
        json!({ "id": "ENG-1", "includeComments": false })
    );

    let api = self::api(Comments::Omitted);
    let run = Cli::for_api(&api).run(&["issue", "history", "ENG-1", "--no-comments"]);
    run.success();
    assert!(!run.stdout.contains("commented"), "{run}");
    assert!(!run.stdout.contains("resolved"), "{run}");
    assert!(run.stdout.contains("unblocked [ENG-3]"), "{run}");

    // Comments Linear sends anyway are refused rather than shown or dropped.
    let api = self::api(Comments::Unwanted);
    let run = Cli::for_api(&api).run(&["issue", "history", "ENG-1", "--no-comments"]);
    run.failure().stderr_has("comments that were not asked for");
    assert!(run.stdout.is_empty(), "{run}");
}

#[test]
fn a_terminal_links_people_issues_comments_and_projects() {
    let api = api(Comments::Listed);
    let run = Cli::for_api(&api)
        .env_remove("NO_COLOR")
        .run_tty(&["issue", "history", "ENG-1", "--no-pager"], &[]);
    run.success()
        .stdout_has("Fix the widget")
        .stdout_has("View this issue on Linear:");
    for (url, label) in [
        (
            "https://linear.app/acme/issue/ENG-1/fix-the-widget",
            "ENG-1",
        ),
        ("https://linear.app/acme/profiles/sam", "@sam"),
        ("https://linear.app/acme/issue/ENG-5/widget-epic", "ENG-5"),
        ("https://linear.app/acme/issue/ENG-2", "ENG-2"),
        (
            "https://linear.app/acme/issue/ENG-1/fix-the-widget#comment-c-root",
            "commented",
        ),
        (
            "https://linear.app/acme/issue/ENG-1/fix-the-widget#comment-c-reply",
            "replied",
        ),
        ("https://github.com/acme/app/pull/12", "Fix the widget #12"),
        ("https://linear.app/acme/project/launch-bea01", "Launch"),
    ] {
        run.assert_link_label(url, label);
    }
}

#[test]
fn no_color_terminals_show_labels_without_links() {
    let api = api(Comments::Listed);
    let run = Cli::for_api(&api).run_tty(&["issue", "history", "ENG-1", "--no-pager"], &[]);
    run.success()
        .stdout_has("@sam created the issue")
        .stdout_has("marked the issue as blocked by ENG-2");
    assert!(!run.stdout.contains("\x1b]8;;https"), "{run}");
}

#[test]
fn experimental_templates_can_rewrite_the_timeline() {
    let config = r#"
[experimental]
templates = true

[templates]
issue_history = '''{% for event in events %}{% for change in event.changes if change.type == "transition" and change.field == "state" %}- {{ event.createdAt | datetime("date") }}: {{ change.from.name if change.from != none else "none" }} → {{ change.to.name if change.to != none else "none" }}
{% endfor %}{% endfor %}'''
issue_history_person = '{{ person.name }}'
"#;
    let api = self::api(Comments::Omitted);
    let run = Cli::for_api(&api).file("cwd/.linear.toml", config).run(&[
        "issue",
        "history",
        "ENG-1",
        "--no-comments",
    ]);
    run.success();
    assert_eq!(
        run.stdout,
        "- 2026-05-02: Todo → In Progress\n- 2026-05-03: In Progress → Done\n"
    );

    let wording = r#"
[experimental]
templates = true

[templates]
issue_history_change = '{% if change.type == "relation" %}{{ change.relation }}/{{ change.action }} {{ change.issue.identifier }}{% else %}{{ change.type }}{% endif %}'
issue_history_person = '{{ person.kind }}:{{ person.name }}'
"#;
    let api = self::api(Comments::Omitted);
    let run = Cli::for_api(&api).file("cwd/.linear.toml", wording).run(&[
        "issue",
        "history",
        "ENG-1",
        "--no-comments",
    ]);
    run.success()
        .stdout_has("- 09:00 user:sam created the issue")
        .stdout_has("  - blocked_by/added ENG-2")
        .stdout_has("- 08:00 bot:GitHub attachment")
        .stdout_has("  - blocks/resolved ENG-3");
}

#[test]
fn history_templates_are_checked_against_their_own_fields() {
    // `change` is lexical in `issue_history_change`, not in the entry.
    Cli::new()
        .file(
            "cwd/.linear.toml",
            "[experimental]\ntemplates = true\n[templates]\nissue_history_entry = '{{ change.type }}'\n",
        )
        .run(&["config", "check"])
        .failure()
        .stderr_has("templates.issue_history_entry");
    Cli::new()
        .file(
            "cwd/.linear.toml",
            "[experimental]\ntemplates = true\n[templates]\nissue_history_entry = '{% for change in event.changes %}{{ change.type }}{% endfor %}'\n",
        )
        .run(&["config", "check"])
        .success();
}

#[test]
fn a_missing_issue_or_a_failed_page_prints_nothing() {
    let api = MockLinear::start();
    api.on_raw(
        "GetIssueHistory",
        200,
        r#"{"errors":[{"message":"Entity not found: Issue","extensions":{"userPresentableMessage":"Could not find referenced Issue."}}]}"#,
    );
    let run = Cli::for_api(&api).run(&["issue", "history", "ENG-404"]);
    run.not_found().stderr_has("Issue not found: ENG-404");
    assert!(run.stdout.is_empty(), "{run}");

    let api = self::api(Comments::PageFails);
    let run = Cli::for_api(&api).run(&["issue", "history", "ENG-1"]);
    run.failure().stderr_has("Rate limit exceeded");
    assert!(run.stdout.is_empty(), "{run}");
}

#[test]
fn an_invalid_issue_is_refused_before_any_request() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&["issue", "history", "not an issue"])
        .usage_error()
        .stderr_has("Not an issue ID: not an issue");
    assert!(api.requests().is_empty());
}

#[test]
fn a_long_lived_issue_renders_within_the_template_budget() {
    let records: Vec<Value> = (0..2000)
        .map(|index| {
            let (from, to) = if index % 2 == 0 {
                (
                    state("s-todo", "Todo", "unstarted"),
                    state("s-doing", "In Progress", "started"),
                )
            } else {
                (
                    state("s-doing", "In Progress", "started"),
                    state("s-todo", "Todo", "unstarted"),
                )
            };
            record(
                &format!("r{index}"),
                &format!(
                    "2026-0{}-1{}T1{}:00:00.000Z",
                    1 + index % 9,
                    index % 10,
                    index % 10
                ),
                json!({
                    "actor": user("u-kim", "kim"),
                    "fromStateId": from["id"], "toStateId": to["id"],
                    "fromState": from, "toState": to,
                    "addedLabelIds": ["l-bug"],
                    "addedLabels": [{ "id": "l-bug", "name": "bug", "color": "#f00" }],
                    "relationChanges": [{ "identifier": "ENG-2", "type": "ar" }],
                }),
            )
        })
        .collect();
    let comments: Vec<Value> = (0..500)
        .map(|index| {
            comment(
                &format!("c{index}"),
                "2026-05-01T12:00:00.000Z",
                user("u-sam", "sam"),
                &"A long **comment** body. ".repeat(40),
                None,
            )
        })
        .collect();
    let api = MockLinear::start();
    api.on(
        "GetIssueHistory",
        json!({ "issue": {
            "id": "issue-1",
            "identifier": "ENG-1",
            "title": "Fix the widget",
            "url": ISSUE_URL,
            "createdAt": "2026-01-01T09:00:00.000Z",
            "creator": user("u-sam", "sam"),
            "externalUserCreator": null,
            "botActor": null,
            "history": page(records, None),
            "comments": page(comments, None),
        } }),
    );
    let run = Cli::for_api(&api).run(&["issue", "history", "ENG-1"]);
    run.success();
    assert_eq!(run.stdout.matches("changed the status").count(), 2000);
    assert_eq!(run.stdout.matches("commented").count(), 500);
}
