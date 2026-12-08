use serde_json::{Value, json};

use super::*;

/// A history record with every selected field null except `fields`.
fn record(fields: Value) -> HistoryRecord {
    const NULLABLE: &[&str] = &[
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
    ];
    let mut value = json!({
        "id": "record-1",
        "createdAt": "2026-05-01T10:00:00.000Z",
        "updatedAt": "2026-05-01T10:00:00.000Z",
    });
    let object = value.as_object_mut().expect("object");
    for key in NULLABLE {
        object.insert((*key).to_owned(), Value::Null);
    }
    for (key, field) in fields.as_object().expect("fields are an object") {
        assert!(object.contains_key(key), "unknown history field {key}");
        object.insert(key.clone(), field.clone());
    }
    serde_json::from_value(value).expect("history record")
}

fn user(id: &str, display_name: &str) -> Value {
    json!({
        "id": id,
        "name": format!("{display_name} Full"),
        "displayName": display_name,
        "url": format!("https://linear.app/acme/profiles/{display_name}"),
    })
}

fn issue() -> IssueReference<'static> {
    IssueReference::new("ENG-1", Some("https://linear.app/acme/issue/ENG-1/widget"))
}

fn changes_of(fields: Value) -> Value {
    let record = record(fields);
    serde_json::to_value(changes(&record, &issue())).expect("changes serialize")
}

#[test]
fn relation_codes_read_from_this_issue_side() {
    for (code, action, relation) in [
        ("ab", "added", "blocked_by"),
        ("rb", "removed", "blocked_by"),
        ("br", "resolved", "blocked_by"),
        ("ax", "added", "blocks"),
        ("rx", "removed", "blocks"),
        ("xr", "resolved", "blocks"),
        ("xo", "reopened", "blocks"),
        ("bo", "reopened", "blocked_by"),
        ("ar", "added", "related"),
        ("rr", "removed", "related"),
        ("ad", "added", "duplicate_of"),
        ("rd", "removed", "duplicate_of"),
        ("am", "added", "duplicated_by"),
        ("rm", "removed", "duplicated_by"),
        ("zz", "changed", "unknown"),
    ] {
        let changes = changes_of(json!({
            "relationChanges": [{ "identifier": "ENG-9", "type": code }],
        }));
        assert_eq!(
            changes,
            json!([{
                "type": "relation",
                "action": action,
                "relation": relation,
                "code": code,
                "issue": {
                    "id": null,
                    "identifier": "ENG-9",
                    "title": null,
                    "url": "https://linear.app/acme/issue/ENG-9",
                    "workspace_url_key": "acme",
                },
            }]),
            "{code}"
        );
    }
}

#[test]
fn a_record_keeps_every_fact_it_carries() {
    // Linear's auto-close: the status, the blocks it resolved and an
    // unavailable label, in one record.
    let changes = changes_of(json!({
        "fromStateId": "s1",
        "toStateId": "s2",
        "fromState": { "id": "s1", "name": "Backlog", "type": "backlog" },
        "toState": { "id": "s2", "name": "Canceled", "type": "canceled" },
        "autoClosed": true,
        "relationChanges": [
            { "identifier": "ENG-2", "type": "xr" },
            { "identifier": "ENG-3", "type": "xr" },
        ],
        "addedLabelIds": ["l1", "l2"],
        "addedLabels": [{ "id": "l1", "name": "bug", "color": "#f00" }],
        // Bookkeeping Linear sends beside the fields it explains.
        "changes": { "changedAt": { "x": "2026" }, "labelChangeTimes": {} },
    }));
    let types: Vec<_> = changes
        .as_array()
        .expect("list")
        .iter()
        .map(|change| change["type"].as_str().expect("type"))
        .collect();
    assert_eq!(types, ["transition", "labels", "relation", "relation"]);
    assert_eq!(changes[0]["automatic"], json!(true));
    assert_eq!(changes[0]["to"]["name"], json!("Canceled"));
    assert_eq!(
        changes[1]["added"],
        json!([
            { "id": "l1", "name": "bug", "color": "#f00", "url": null },
            { "id": "l2", "name": null, "color": null, "url": null },
        ])
    );
}

#[test]
fn unset_values_and_vanished_objects_stay_distinct() {
    let changes = changes_of(json!({
        "fromAssigneeId": "u1",
        "fromAssignee": user("u1", "sam"),
        "toAssigneeId": null,
        "fromProjectId": "p-gone",
        "toPriority": 0,
        "fromPriority": 2,
    }));
    assert_eq!(changes[0]["field"], json!("assignee"));
    assert_eq!(changes[0]["from"]["name"], json!("sam"));
    assert_eq!(changes[0]["to"], Value::Null);
    assert_eq!(changes[0]["to_id"], Value::Null);
    // Priority 0 ("No priority") is a value, not an absence.
    assert_eq!(changes[1]["field"], json!("priority"));
    assert_eq!(
        (changes[1]["from"].clone(), changes[1]["to"].clone()),
        (json!(2), json!(0))
    );
    assert_eq!(changes[2]["field"], json!("project"));
    assert_eq!(changes[2]["from"], Value::Null);
    assert_eq!(changes[2]["from_id"], json!("p-gone"));
}

#[test]
fn automatic_markers_without_their_field_still_show() {
    assert_eq!(
        changes_of(json!({ "autoClosed": true })),
        json!([{ "type": "auto_closed" }])
    );
    assert_eq!(
        changes_of(json!({ "autoArchived": true })),
        json!([{ "type": "archived", "archived": true, "automatic": true }])
    );
    assert_eq!(
        changes_of(json!({ "archived": false, "trashed": false })),
        json!([
            { "type": "archived", "archived": false, "automatic": false },
            { "type": "trashed", "trashed": false },
        ])
    );
}

#[test]
fn records_with_nothing_selected_name_what_linear_says_changed() {
    assert_eq!(
        changes_of(json!({})),
        json!([{ "type": "other", "keys": [] }])
    );
    assert_eq!(
        changes_of(json!({
            "changes": { "changedAt": { "x": "2026" }, "triageRule": 1, "customField": 2 },
        })),
        json!([{ "type": "other", "keys": ["customField", "triageRule"] }])
    );
}

#[test]
fn unusable_urls_lose_their_links() {
    let changes = changes_of(json!({
        "attachmentId": "a1",
        "attachment": { "id": "a1", "title": "Spec", "url": "javascript:alert(1)", "sourceType": null },
        "toProjectId": "p1",
        "toProject": { "id": "p1", "name": "Launch", "url": "https://linear.app/acme/project/launch" },
    }));
    assert_eq!(
        changes[0]["to"]["url"],
        json!("https://linear.app/acme/project/launch")
    );
    assert_eq!(changes[1]["attachment"]["url"], Value::Null);
    assert_eq!(changes[1]["attachment"]["title"], json!("Spec"));
}

#[test]
fn people_are_named_by_the_first_source_with_a_name() {
    let blank = json!({ "id": "u1", "name": " ", "displayName": "", "url": "https://linear.app/acme/profiles/x" });
    let bot = json!({ "id": null, "name": null, "type": "github", "subType": null, "userDisplayName": "sam" });
    let attributed = record(json!({ "actorId": "u1", "actor": blank, "botActor": bot }));
    let actor = Actor::first(
        attributed.actor.as_ref(),
        attributed.bot_actor.as_ref(),
        attributed.actor_id.as_deref(),
    );
    assert_eq!(
        serde_json::to_value(&actor).expect("actor"),
        json!({
            "kind": "bot",
            "id": null,
            "name": "github",
            "url": null,
            "bot_type": "github",
            "on_behalf_of": "sam",
        })
    );
    let nobody = record(json!({ "actorId": "u9" }));
    let actor = Actor::first(
        nobody.actor.as_ref(),
        nobody.bot_actor.as_ref(),
        nobody.actor_id.as_deref(),
    );
    assert_eq!(actor.kind, ActorKind::Unknown);
    assert_eq!(actor.id, Some("u9"));
}

fn comment(id: &str, created_at: &str, parent: Option<&str>, resolved_at: Option<&str>) -> Value {
    json!({
        "id": id,
        "body": format!("{id} body"),
        "quotedText": null,
        "createdAt": created_at,
        "editedAt": null,
        "url": format!("https://linear.app/acme/issue/ENG-1/widget#comment-{id}"),
        "user": user("u1", "sam"),
        "externalUser": null,
        "botActor": null,
        "parent": parent.map(|parent| json!({ "id": parent })),
        "resolvedAt": resolved_at,
        "resolvingCommentId": resolved_at.map(|_| "c2"),
        "resolvingUser": resolved_at.map(|_| user("u2", "kim")),
    })
}

#[test]
fn the_timeline_interleaves_creation_records_and_comments_by_time() {
    let at = |time: &str| format!("2026-05-01T{time}.000Z");
    let mut history =
        serde_json::to_value(record(json!({ "updatedDescription": true }))).expect("record");
    history["createdAt"] = json!(at("10:00:00"));
    let issue: HistoryIssue = serde_json::from_value(json!({
        "id": "issue-1",
        "identifier": "ENG-1",
        "title": "Widget",
        "url": "https://linear.app/acme/issue/ENG-1/widget",
        "createdAt": at("10:00:00"),
        "creator": null,
        "externalUserCreator": { "id": "e1", "name": "Pat Customer", "displayName": "Pat" },
        "botActor": { "id": null, "name": "Zapier", "type": "integration", "subType": null, "userDisplayName": null },
        "history": { "nodes": [history], "pageInfo": { "hasNextPage": false, "endCursor": null } },
        "comments": {
            "nodes": [
                comment("c2", &at("10:05:00"), Some("c1"), None),
                comment("c1", &at("10:00:00"), None, Some(&at("10:06:00"))),
            ],
            "pageInfo": { "hasNextPage": false, "endCursor": null },
        },
    }))
    .expect("issue");
    let timeline = serde_json::to_value(Timeline::new(&issue, false)).expect("timeline");
    let events: Vec<_> = timeline["events"]
        .as_array()
        .expect("events")
        .iter()
        .map(|event| {
            (
                event["kind"].as_str().expect("kind").to_owned(),
                event["actor"]["name"].clone(),
            )
        })
        .collect();
    assert_eq!(
        events,
        [
            ("created".to_owned(), json!("Pat")),
            ("history".to_owned(), Value::Null),
            ("comment".to_owned(), json!("sam")),
            ("comment".to_owned(), json!("sam")),
            ("thread_resolved".to_owned(), json!("kim")),
        ]
    );
    let resolved = &timeline["events"][4];
    assert_eq!(resolved["comment"]["id"], json!("c1"));
    assert_eq!(resolved["resolving_comment"]["id"], json!("c2"));
    assert_eq!(timeline["issue"]["creator"]["kind"], json!("external"));
}

#[test]
fn repeated_nodes_keep_their_first_copy_and_sort_by_time_then_id() {
    let at = |time: &str| {
        DateTime(
            chrono::DateTime::parse_from_rfc3339(time)
                .expect("instant")
                .to_utc(),
        )
    };
    let nodes = vec![
        (at("2026-05-01T10:00:00Z"), "b", 1),
        (at("2026-05-01T09:00:00Z"), "c", 2),
        (at("2026-05-01T10:00:00Z"), "a", 3),
        (at("2026-05-01T11:00:00Z"), "b", 4),
    ];
    let sorted = oldest_first(nodes, |(time, id, _)| (*time, id));
    let order: Vec<_> = sorted.iter().map(|(_, id, copy)| (*id, *copy)).collect();
    assert_eq!(order, [("c", 2), ("a", 3), ("b", 1)]);
}
