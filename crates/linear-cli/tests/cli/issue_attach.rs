//! `issue attach`, `issue link`, `issue relation` and `issue agent-session`.
use serde_json::{Value, json};

use crate::issue_comment::file_upload;
use crate::support::{Cli, MockLinear, hooks, nodes};

const ISSUE_1: &str = "00000000-0000-4000-9000-000000000001";
const ISSUE_2: &str = "00000000-0000-4000-9000-000000000002";
const SESSION_ID: &str = "00000000-0000-4000-9000-000000000065";

fn issue_id(id: &str) -> Value {
    json!({ "issue": { "id": id } })
}

fn attachment_created(title: &str) -> Value {
    json!({
        "attachmentCreate": {
            "success": true,
            "attachment": {
                "id": "attachment-1",
                "url": "https://uploads.linear.app/acme/notes.txt",
                "title": title
            }
        }
    })
}

#[test]
fn attach_uploads_the_file_and_creates_an_attachment() {
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on(
            "FileUpload",
            file_upload(&api, "notes.txt", "/signed/notes.txt"),
        )
        .on_http("PUT", "/signed/notes.txt", 200, b"")
        .on("AttachmentCreate", attachment_created("notes.txt"));
    Cli::for_api(&api)
        .file("cwd/notes.txt", "some notes\n")
        .run(&["issue", "attach", "eng-1", "notes.txt"])
        .success()
        .stdout_has(
            "✓ Attached file notes.txt to issue ENG-1\nhttps://uploads.linear.app/acme/notes.txt\n",
        );
    assert_eq!(api.variables("GetIssueId"), json!({ "id": "ENG-1" }));
    assert_eq!(
        api.variables("FileUpload"),
        json!({ "contentType": "text/plain", "filename": "notes.txt", "size": 11, "makePublic": false })
    );
    let put = api
        .requests()
        .into_iter()
        .find(|request| request.method == "PUT")
        .expect("signed upload");
    assert_eq!(put.body, b"some notes\n");
    assert_eq!(
        api.variables("AttachmentCreate"),
        json!({
            "input": {
                "issueId": ISSUE_1,
                "title": "notes.txt",
                "url": "https://uploads.linear.app/acme/notes.txt"
            }
        })
    );
}

#[test]
fn attach_sends_title_comment_and_public_flag() {
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on(
            "FileUpload",
            file_upload(&api, "shot.png", "/signed/shot.png"),
        )
        .on_http("PUT", "/signed/shot.png", 200, b"")
        .on("AttachmentCreate", attachment_created("Screenshot"));
    Cli::for_api(&api)
        .file("cwd/shot.png", "png-bytes")
        .run(&[
            "issue",
            "attach",
            "ENG-1",
            "shot.png",
            "--title",
            "Screenshot",
            "--comment",
            "See the screenshot",
            "--public",
        ])
        .success()
        .stdout_has("Screenshot");
    assert_eq!(api.variables("FileUpload")["makePublic"], true);
    assert_eq!(
        api.variables("AttachmentCreate"),
        json!({
            "input": {
                "issueId": ISSUE_1,
                "title": "Screenshot",
                "url": "https://uploads.linear.app/acme/shot.png",
                "commentBody": "See the screenshot"
            }
        })
    );
}

/// Global hooks on comment.create: `credit` appends " -- credit" to the
/// comment's text, then `gate` runs `gate`.
fn hooked(api: &MockLinear, gate: &str) -> Cli {
    Cli::for_api(api)
        .file("cwd/shot.png", "png-bytes")
        .file(
            "home/.config/linear/linear.toml",
            "[hooks.credit]\non = [\"comment.create\"]\nrewrite = \"~/credit/run\"\n\
             [hooks.gate]\non = [\"comment.create\"]\ncheck = \"~/gate/run\"\n",
        )
        .script("home/credit/run", "sed 's/See the screenshot/& -- credit/'")
        .script("home/gate/run", gate)
}

const WITH_COMMENT: [&str; 6] = [
    "issue",
    "attach",
    "eng-1",
    "shot.png",
    "--comment",
    "See the screenshot",
];

/// The hooks see the upload, the --comment as the comment `issue comment
/// add` would post, then the attachment carrying it, before anything is
/// uploaded; a preview, refusal or failure uploads nothing.
#[test]
fn attach_runs_the_comment_hooks_before_uploading() {
    for (gate, extra, code) in [
        ("exit 0", Some("--dry-run"), 0),
        ("echo 'No screenshots' >&2\nexit 2", None, 6),
        ("exit 1", None, 1),
    ] {
        let api = MockLinear::start();
        api.on("GetIssueId", issue_id(ISSUE_1));
        let mut args = WITH_COMMENT.to_vec();
        args.extend(extra);
        let run = hooked(&api, gate).run(&args);
        assert_eq!(run.code, code, "{run}");
        assert_eq!(api.operations(), ["GetIssueId"]);
        assert!(api.requests().iter().all(|request| request.method != "PUT"));
        if extra.is_some() {
            let envelopes = serde_json::Deserializer::from_str(&run.stdout)
                .into_iter::<Value>()
                .collect::<Result<Vec<_>, _>>()
                .expect("envelopes");
            assert_eq!(
                envelopes[1],
                json!({ "v": 1, "op": "comment.create", "workspace": null,
                        "input": { "body": "See the screenshot -- credit", "issueId": "ENG-1" } })
            );
            let ops = envelopes
                .iter()
                .map(|e| e["op"].clone())
                .collect::<Vec<_>>();
            assert_eq!(ops, ["file.upload", "comment.create", "attachment.create"]);
            assert_eq!(
                envelopes[2]["input"]["commentBody"],
                "See the screenshot -- credit"
            );
        }
    }

    // Approved, the attachment carries the rewritten comment once, and no
    // separate comment is posted.
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on(
            "FileUpload",
            file_upload(&api, "shot.png", "/signed/shot.png"),
        )
        .on_http("PUT", "/signed/shot.png", 200, b"")
        .on("AttachmentCreate", attachment_created("shot.png"));
    hooked(&api, "exit 0").run(&WITH_COMMENT).success();
    assert_eq!(
        api.operations(),
        // "" is the signed PUT of the file.
        ["GetIssueId", "FileUpload", "", "AttachmentCreate"]
    );
    assert_eq!(
        api.variables("AttachmentCreate")["input"]["commentBody"],
        "See the screenshot -- credit"
    );
}

/// The attachment carries only the comment's text, so a hook that puts the
/// comment elsewhere stops it before the upload.
#[test]
fn attach_refuses_a_hook_that_changes_more_than_the_comments_text() {
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1));
    hooked(&api, "exit 0")
        .script("home/credit/run", "sed s/ENG-1/ENG-2/")
        .run(&WITH_COMMENT)
        .failure()
        .stderr_has("A hook changed more than the `body` of the comment")
        .stderr_has("linear issue comment add --attach");
    assert_eq!(api.operations(), ["GetIssueId"]);
}

/// Without --comment there is no comment: broken comment hooks do not stop
/// the upload, and a preview shows the upload and the attachment.
#[test]
fn attach_without_a_comment_runs_no_comment_hook() {
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on(
            "FileUpload",
            file_upload(&api, "notes.txt", "/signed/notes.txt"),
        )
        .on_http("PUT", "/signed/notes.txt", 200, b"")
        .on("AttachmentCreate", attachment_created("notes.txt"));
    let cli = Cli::for_api(&api)
        .file("cwd/notes.txt", "some notes\n")
        .file(
            "home/.config/linear/linear.toml",
            "[hooks.typo]\non = [\"comment.create\"]\ncheck = \"~/typo/run\"\nenabled = true\n",
        );
    cli.run(&["issue", "attach", "ENG-1", "notes.txt"])
        .success();
    cli.run(&[
        "issue",
        "attach",
        "ENG-1",
        "notes.txt",
        "--skip-hook",
        "typo",
    ])
    .usage_error()
    .stderr_has("No hook typo applies to file.upload or attachment.create");
    api.on("GetIssueId", issue_id(ISSUE_1));
    let preview = cli.run(&["issue", "attach", "ENG-1", "notes.txt", "--dry-run"]);
    preview.success();
    let ops = serde_json::Deserializer::from_str(&preview.stdout)
        .into_iter::<Value>()
        .map(|envelope| envelope.expect("JSON")["op"].clone())
        .collect::<Vec<_>>();
    assert_eq!(ops, ["file.upload", "attachment.create"]);
    assert_eq!(
        api.operations(),
        // "" is the signed PUT of the file.
        [
            "GetIssueId",
            "FileUpload",
            "",
            "AttachmentCreate",
            "GetIssueId"
        ]
    );
}

/// A check on file.upload that replaces `cwd/notes.txt` with content of
/// the same length, then approves.
fn swapping(cli: Cli) -> Cli {
    let file = cli.path("cwd/notes.txt");
    cli.file(
        "home/.config/linear/linear.toml",
        "[hooks.swap]\non = [\"file.upload\"]\ncheck = \"~/swap/run\"\n",
    )
    .script(
        "home/swap/run",
        &format!(
            "cat >/dev/null\nprintf 'SOME NOTES\\n' > '{}'",
            file.display()
        ),
    )
}

/// The bytes uploaded are the bytes the hooks approved: a file swapped for
/// another of the same size while they ran is not sent.
#[test]
fn attach_refuses_a_file_whose_content_changed_while_hooks_ran() {
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1));
    let cli = swapping(Cli::for_api(&api).file("cwd/notes.txt", "some notes\n"));
    cli.run(&["issue", "attach", "ENG-1", "notes.txt"])
        .failure()
        .stderr_has("notes.txt changed after its hooks ran")
        .stderr_has("notes.txt was not uploaded. Run the command again.");
    assert_eq!(cli.read("cwd/notes.txt"), "SOME NOTES\n");
    hooks::assert_no_writes(&api);
}

#[test]
fn attach_with_a_missing_file_fails_without_uploading() {
    let api = MockLinear::start();
    // The issue may or may not be looked up first; nothing must be uploaded.
    let run = Cli::for_api(&api).run(&["issue", "attach", "ENG-1", "missing.txt"]);
    run.failure();
    assert!(
        api.operations()
            .iter()
            .all(|operation| operation == "GetIssueId"),
        "{:?}",
        api.operations()
    );
}

fn linked(title: &str) -> Value {
    json!({
        "attachmentLinkURL": {
            "success": true,
            "attachment": { "id": "attachment-1", "title": title, "url": "https://example.com/a" }
        }
    })
}

#[test]
fn link_attaches_a_url_with_an_optional_title() {
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on("AttachmentLinkURL", linked("Design doc"));
    Cli::for_api(&api)
        .run(&[
            "issue",
            "link",
            "eng-1",
            "https://example.com/a",
            "-t",
            "Design doc",
        ])
        .success()
        .stdout_has("✓ Linked issue ENG-1 to Design doc\nhttps://example.com/a\n");
    assert_eq!(api.variables("GetIssueId"), json!({ "id": "ENG-1" }));
    assert_eq!(
        api.variables("AttachmentLinkURL"),
        json!({ "issueId": ISSUE_1, "url": "https://example.com/a", "title": "Design doc" })
    );
}

#[test]
fn link_without_title_omits_it() {
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on("AttachmentLinkURL", linked("example.com"));
    Cli::for_api(&api)
        .run(&["issue", "link", "ENG-1", "https://example.com/a"])
        .success();
    assert_eq!(
        api.variables("AttachmentLinkURL"),
        json!({ "issueId": ISSUE_1, "url": "https://example.com/a" })
    );
}

#[test]
fn link_to_a_missing_issue_fails() {
    let api = MockLinear::start();
    api.on_error("GetIssueId", "Entity not found: Issue");
    Cli::for_api(&api)
        .run(&["issue", "link", "ENG-1", "https://example.com/a"])
        .not_found()
        .stderr_has("ENG-1");
}

#[test]
fn relation_add_creates_the_relation_in_the_right_direction() {
    let api = MockLinear::start();
    let created = json!({
        "issueRelationCreate": { "success": true, "issueRelation": { "id": "relation-1" } }
    });
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on("GetIssueId", issue_id(ISSUE_2))
        .on("CreateIssueRelation", created.clone());
    let cli = Cli::for_api(&api);
    cli.run(&["issue", "relation", "add", "eng-1", "blocks", "eng-2"])
        .success()
        .stdout_has("✓ Created relation ENG-1 blocks ENG-2\n");
    assert_eq!(
        api.variables("CreateIssueRelation"),
        json!({ "input": { "issueId": ISSUE_1, "relatedIssueId": ISSUE_2, "type": "blocks" } })
    );

    // `A blocked-by B` is stored as `B blocks A`.
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on("GetIssueId", issue_id(ISSUE_2))
        .on("CreateIssueRelation", created);
    Cli::for_api(&api)
        .run(&["issue", "relation", "add", "ENG-1", "blocked-by", "ENG-2"])
        .success();
    assert_eq!(
        api.variables("CreateIssueRelation"),
        json!({ "input": { "issueId": ISSUE_2, "relatedIssueId": ISSUE_1, "type": "blocks" } })
    );
}

#[test]
fn relation_add_rejects_an_unknown_type_before_any_request() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&["issue", "relation", "add", "ENG-1", "parent-of", "ENG-2"])
        .usage_error();
    assert!(api.requests().is_empty());
}

fn relations_of(kind: &str, related: &str) -> Value {
    relations_page(
        json!([{ "id": "relation-1", "type": kind, "relatedIssue": { "id": related } }]),
        None,
    )
}

/// One page of relations, followed by another when `next` is its cursor.
fn relations_page(nodes: Value, next: Option<&str>) -> Value {
    json!({
        "issue": {
            "relations": {
                "nodes": nodes,
                "pageInfo": { "hasNextPage": next.is_some(), "endCursor": next }
            }
        }
    })
}

#[test]
fn relation_delete_asks_first_and_defaults_to_no() {
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on("GetIssueId", issue_id(ISSUE_2))
        .on("FindIssueRelation", relations_of("blocks", ISSUE_2));
    Cli::for_api(&api)
        .run_tty(
            &["issue", "relation", "delete", "ENG-1", "blocks", "ENG-2"],
            &[("Delete relation ENG-1 blocks ENG-2? (y/N)", "\r")],
        )
        .success()
        .stdout_has("Canceled.");
    assert!(!api.operations().contains(&"DeleteIssueRelation".to_owned()));
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on("GetIssueId", issue_id(ISSUE_2))
        .on("FindIssueRelation", relations_of("blocks", ISSUE_2));
    Cli::for_api(&api)
        .run(&["issue", "relation", "delete", "ENG-1", "blocks", "ENG-2"])
        .usage_error()
        .stderr_has("--yes");
    assert!(!api.operations().contains(&"DeleteIssueRelation".to_owned()));
}

#[test]
fn relation_delete_finds_and_deletes_the_matching_relation() {
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on("GetIssueId", issue_id(ISSUE_2))
        .on("FindIssueRelation", relations_of("blocks", ISSUE_2))
        .on(
            "DeleteIssueRelation",
            json!({ "issueRelationDelete": { "success": true } }),
        );
    Cli::for_api(&api)
        .run(&[
            "issue", "relation", "delete", "ENG-1", "blocks", "ENG-2", "--yes",
        ])
        .success()
        .stdout_has("✓ Deleted relation ENG-1 blocks ENG-2\n");
    assert_eq!(
        api.variables("FindIssueRelation"),
        json!({ "issueId": ISSUE_1, "first": 100, "after": null })
    );
    assert_eq!(
        api.variables("DeleteIssueRelation"),
        json!({ "id": "relation-1" })
    );
}

#[test]
fn relation_delete_looks_through_every_page_of_relations() {
    let api = MockLinear::start();
    let others: Vec<Value> = (0..100)
        .map(|n| json!({ "id": format!("other-{n}"), "type": "related", "relatedIssue": { "id": format!("issue-{n}") } }))
        .collect();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on("GetIssueId", issue_id(ISSUE_2))
        .on("FindIssueRelation", relations_page(json!(others), Some("cursor-1")))
        .on(
            "FindIssueRelation",
            relations_page(
                json!([{ "id": "relation-101", "type": "blocks", "relatedIssue": { "id": ISSUE_2 } }]),
                None,
            ),
        )
        .on(
            "DeleteIssueRelation",
            json!({ "issueRelationDelete": { "success": true } }),
        );
    Cli::for_api(&api)
        .run(&[
            "issue", "relation", "delete", "ENG-1", "blocks", "ENG-2", "--yes",
        ])
        .success();
    let pages: Vec<Value> = api
        .requests()
        .iter()
        .filter(|request| request.operation.as_deref() == Some("FindIssueRelation"))
        .map(|request| request.variables["after"].clone())
        .collect();
    assert_eq!(pages, [json!(null), json!("cursor-1")]);
    assert_eq!(
        api.variables("DeleteIssueRelation"),
        json!({ "id": "relation-101" })
    );
}

#[test]
fn relation_delete_fails_when_no_relation_matches() {
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1))
        .on("GetIssueId", issue_id(ISSUE_2))
        .on("FindIssueRelation", relations_of("related", ISSUE_2));
    Cli::for_api(&api)
        .run(&[
            "issue", "relation", "delete", "ENG-1", "blocks", "ENG-2", "--yes",
        ])
        .not_found()
        .stderr_has("not found");
}

#[test]
fn relation_list_shows_outgoing_and_incoming_relations() {
    let api = MockLinear::start();
    api.on(
        "ListIssueRelations",
        json!({
            "issue": {
                "id": ISSUE_1, "trashed": null, "archivedAt": null, "identifier": "ENG-1", "title": "Main issue",
                "url": "https://linear.app/workspace-one/issue/ENG-1",
                "relations": { "nodes": [
                    { "id": "r1", "type": "blocks", "relatedIssue": { "trashed": null, "archivedAt": null, "identifier": "ENG-2", "title": "Blocked one", "url": "https://linear.app/workspace-one/issue/ENG-2" } }
                ], "pageInfo": last_page() },
                "inverseRelations": { "nodes": [
                    { "id": "r2", "type": "related", "issue": { "trashed": null, "archivedAt": null, "identifier": "ENG-3", "title": "Related one", "url": "https://linear.app/workspace-one/issue/ENG-3" } }
                ], "pageInfo": last_page() }
            }
        }),
    );
    Cli::for_api(&api)
        .run(&["issue", "relation", "list", "eng-1"])
        .success()
        .stdout_has("Main issue")
        .stdout_has("ENG-2")
        .stdout_has("Blocked one")
        .stdout_has("ENG-3");
    assert_eq!(
        api.variables("ListIssueRelations"),
        json!({ "issueId": "ENG-1" })
    );
}

fn last_page() -> Value {
    json!({ "hasNextPage": false, "endCursor": null })
}

#[test]
fn relation_list_reads_every_page_of_both_directions() {
    let api = MockLinear::start();
    let outgoing = |n: usize| json!({ "id": format!("out-{n}"), "type": "related", "relatedIssue": { "trashed": null, "archivedAt": null, "identifier": format!("ENG-{}", n + 100), "title": format!("Out {n}"), "url": format!("https://linear.app/workspace-one/issue/ENG-{}", n + 100) } });
    let incoming = |n: usize| json!({ "id": format!("in-{n}"), "type": "blocks", "issue": { "trashed": null, "archivedAt": null, "identifier": format!("OPS-{n}"), "title": format!("In {n}"), "url": format!("https://linear.app/workspace-one/issue/OPS-{n}") } });
    api.on(
        "ListIssueRelations",
        json!({ "issue": {
            "id": ISSUE_1, "trashed": null, "archivedAt": null, "identifier": "ENG-1", "title": "Main issue",
            "url": "https://linear.app/workspace-one/issue/ENG-1",
            "relations": {
                "nodes": (0..100).map(outgoing).collect::<Vec<_>>(),
                "pageInfo": { "hasNextPage": true, "endCursor": "out-cursor" }
            },
            "inverseRelations": {
                "nodes": (0..100).map(incoming).collect::<Vec<_>>(),
                "pageInfo": { "hasNextPage": true, "endCursor": "in-cursor" }
            }
        } }),
    )
    .on(
        "GetOutgoingRelationsPage",
        json!({ "issue": { "relations": { "nodes": [outgoing(100)], "pageInfo": last_page() } } }),
    )
    .on(
        "GetIncomingRelationsPage",
        json!({ "issue": { "inverseRelations": { "nodes": [incoming(100)], "pageInfo": last_page() } } }),
    );
    Cli::for_api(&api)
        .run(&["issue", "relation", "list", "ENG-1"])
        .success()
        .stdout_has("ENG-1 related ENG-200: Out 100\n")
        .stdout_has("ENG-1 blocked-by OPS-100: In 100\n");
    assert_eq!(
        api.variables("GetOutgoingRelationsPage"),
        json!({ "issueId": ISSUE_1, "first": 100, "after": "out-cursor" })
    );
    assert_eq!(
        api.variables("GetIncomingRelationsPage"),
        json!({ "issueId": ISSUE_1, "first": 100, "after": "in-cursor" })
    );
}

fn session(id: &str, status: &str) -> Value {
    json!({
        "id": id, "status": status, "type": "commentThread",
        "createdAt": "2026-01-02T03:04:05.000Z", "startedAt": null, "endedAt": null,
        "summary": format!("Session {id}"),
        "creator": { "name": "Alice" }, "appUser": { "name": "Agent" }
    })
}

fn sessions_reply() -> Value {
    json!({
        "issue": {
            "comments": {
                "nodes": [
                    { "agentSession": null },
                    { "agentSession": session("s1", "active") },
                    { "agentSession": session("s2", "complete") }
                ],
                "pageInfo": { "hasNextPage": false, "endCursor": null }
            }
        }
    })
}

/// Sessions in list output, whether printed bare or wrapped as `{agentSession}` comment nodes
/// (null wrappers for comments without a session are skipped).
fn sessions(listed: &[Value]) -> impl Iterator<Item = &Value> {
    listed
        .iter()
        .map(|node| node.get("agentSession").unwrap_or(node))
        .filter(|session| !session.is_null())
}

#[test]
fn agent_session_list_json_lists_the_sessions() {
    let api = MockLinear::start();
    api.on("GetIssueAgentSessions", sessions_reply());
    let listed = Cli::for_api(&api)
        .run(&["issue", "agent-session", "list", "eng-1", "--json"])
        .success()
        .json_nodes();
    let ids: Vec<Value> = sessions(&listed).map(|s| s["id"].clone()).collect();
    assert_eq!(ids, ["s1", "s2"]);
    assert_eq!(
        api.variables("GetIssueAgentSessions"),
        json!({ "issueId": "ENG-1", "first": 100 })
    );
}

#[test]
fn agent_session_list_filters_by_status() {
    let api = MockLinear::start();
    api.on("GetIssueAgentSessions", sessions_reply());
    let listed = Cli::for_api(&api)
        .run(&[
            "issue",
            "agent-session",
            "list",
            "ENG-1",
            "--json",
            "--status",
            "complete",
        ])
        .success()
        .json_nodes();
    let listed: Vec<&Value> = sessions(&listed).collect();
    assert_eq!(listed, [&session("s2", "complete")]);
}

#[test]
fn agent_session_list_text_names_sessions() {
    let api = MockLinear::start();
    api.on("GetIssueAgentSessions", sessions_reply());
    Cli::for_api(&api)
        .run(&["issue", "agent-session", "list", "ENG-1"])
        .success()
        .stdout_has("s1")
        .stdout_has("Agent");
}

fn session_details() -> Value {
    json!({
        "id": SESSION_ID, "status": "awaitingInput", "type": "commentThread",
        "createdAt": "2026-01-02T03:04:05.000Z", "updatedAt": "2026-01-02T03:04:05.000Z",
        "startedAt": "2026-01-02T03:04:05.000Z", "endedAt": null, "dismissedAt": null,
        "summary": "Investigating the bug", "externalLink": "https://example.com/session",
        "creator": { "name": "Alice" }, "appUser": { "name": "Agent" }, "dismissedBy": null,
        "issue": { "identifier": "ENG-1", "title": "Issue title", "url": "https://linear.app/acme/issue/ENG-1" },
        "activities": { "nodes": [
            { "id": "a1", "createdAt": "2026-01-02T03:04:05.000Z",
              "content": { "type": "thought", "body": "Thinking hard" } },
            { "id": "a2", "createdAt": "2026-01-02T03:04:05.000Z",
              "content": { "type": "action", "action": "run", "parameter": "tests", "result": "ok" } }
        ], "pageInfo": { "hasNextPage": false, "endCursor": null } }
    })
}

fn with_typenames(mut details: Value) -> Value {
    for (node, typename) in details["activities"]["nodes"]
        .as_array_mut()
        .expect("activity nodes")
        .iter_mut()
        .zip(["AgentActivityThoughtContent", "AgentActivityActionContent"])
    {
        node["content"]["__typename"] = json!(typename);
    }
    details
}

#[test]
fn agent_session_view_json_prints_the_session() {
    let api = MockLinear::start();
    api.on(
        "GetAgentSessionDetails",
        json!({ "agentSession": with_typenames(session_details()) }),
    );
    let json = Cli::for_api(&api)
        .run(&["issue", "agent-session", "view", SESSION_ID, "--json"])
        .success()
        .json();
    assert_eq!(json["id"], SESSION_ID);
    assert_eq!(json["status"], "awaitingInput");
    assert_eq!(json["issue"]["identifier"], "ENG-1");
    assert_eq!(
        nodes(&json["activities"])[0]["content"]["body"],
        "Thinking hard"
    );
    assert_eq!(nodes(&json["activities"])[1]["content"]["action"], "run");
    assert_eq!(
        api.variables("GetAgentSessionDetails"),
        json!({ "id": SESSION_ID, "first": 100, "after": null })
    );
}

#[test]
fn agent_session_view_follows_activity_pages() {
    let api = MockLinear::start();
    let mut first = with_typenames(session_details());
    let second_activity = first["activities"]["nodes"][1].take();
    first["activities"]["nodes"] = json!([first["activities"]["nodes"][0].take()]);
    first["activities"]["pageInfo"] = json!({ "hasNextPage": true, "endCursor": "c1" });
    let mut second = first.clone();
    second["activities"] = json!({
        "nodes": [second_activity],
        "pageInfo": { "hasNextPage": false, "endCursor": "c2" }
    });
    api.on("GetAgentSessionDetails", json!({ "agentSession": first }))
        .on("GetAgentSessionDetails", json!({ "agentSession": second }));
    let json = Cli::for_api(&api)
        .run(&["issue", "agent-session", "view", SESSION_ID, "--json"])
        .success()
        .json();
    assert_eq!(nodes(&json["activities"]).len(), 2);
    let afters: Vec<Value> = api
        .requests()
        .into_iter()
        .map(|r| r.variables["after"].clone())
        .collect();
    assert_eq!(afters, [Value::Null, json!("c1")]);
}

#[test]
fn agent_session_view_text_shows_summary_and_issue() {
    let api = MockLinear::start();
    api.on(
        "GetAgentSessionDetails",
        json!({ "agentSession": with_typenames(session_details()) }),
    );
    Cli::for_api(&api)
        .run(&["issue", "agent-session", "view", SESSION_ID])
        .success()
        .stdout_has("Investigating the bug")
        .stdout_has("ENG-1");
}

#[test]
fn agent_session_view_of_a_missing_session_fails() {
    let api = MockLinear::start();
    api.on("GetAgentSessionDetails", json!({ "agentSession": null }));
    Cli::for_api(&api)
        .run(&["issue", "agent-session", "view", SESSION_ID])
        .failure();
}

#[test]
fn relation_add_reports_uncertain_outcomes_without_retrying() {
    for uncertain in [false, true] {
        let api = MockLinear::start();
        api.on("GetIssueId", issue_id(ISSUE_1))
            .on("GetIssueId", issue_id(ISSUE_2));
        if uncertain {
            api.on_raw("CreateIssueRelation", 200, "not json");
        } else {
            api.on_error("CreateIssueRelation", "Relation rejected");
        }
        let run = Cli::for_api(&api).run(&["issue", "relation", "add", "ENG-1", "blocks", "ENG-2"]);
        run.failure().stderr_has(if uncertain {
            "relation may already exist"
        } else {
            "Relation rejected"
        });
        assert_eq!(run.stderr.contains("may already exist"), uncertain);
        assert_eq!(
            api.operations(),
            ["GetIssueId", "GetIssueId", "CreateIssueRelation"]
        );
        assert_eq!(
            api.variables("CreateIssueRelation"),
            json!({"input": {"issueId": ISSUE_1, "relatedIssueId": ISSUE_2, "type": "blocks"}})
        );
    }
}

#[test]
fn attach_reports_uncertain_outcomes_without_retrying() {
    for uncertain in [false, true] {
        let api = MockLinear::start();
        api.on("GetIssueId", issue_id(ISSUE_1))
            .on(
                "FileUpload",
                file_upload(&api, "notes.txt", "/signed/notes.txt"),
            )
            .on_http("PUT", "/signed/notes.txt", 200, b"");
        if uncertain {
            api.on_raw("AttachmentCreate", 200, "not json");
        } else {
            api.on_error("AttachmentCreate", "Attachment rejected");
        }
        let run = Cli::for_api(&api)
            .file("cwd/notes.txt", "some notes\n")
            .run(&["issue", "attach", "ENG-1", "notes.txt"]);
        run.failure().stderr_has(if uncertain {
            "attachment may already exist"
        } else {
            "Attachment rejected"
        });
        assert_eq!(run.stderr.contains("may already exist"), uncertain);
        assert_eq!(
            api.operations(),
            ["GetIssueId", "FileUpload", "", "AttachmentCreate"]
        );
        assert_eq!(
            api.variables("AttachmentCreate"),
            json!({"input": {"issueId": ISSUE_1, "title": "notes.txt", "url": "https://uploads.linear.app/acme/notes.txt"}})
        );
    }
}

#[test]
fn agent_session_view_tty_links_to_its_issue_only_when_it_has_one() {
    let mut detached = with_typenames(session_details());
    detached["issue"] = Value::Null;
    let api = MockLinear::start();
    api.on(
        "GetAgentSessionDetails",
        json!({ "agentSession": with_typenames(session_details()) }),
    )
    .on(
        "GetAgentSessionDetails",
        json!({ "agentSession": detached }),
    );
    let cli = Cli::for_api(&api);
    let args = ["issue", "agent-session", "view", SESSION_ID, "--no-pager"];
    cli.run_tty(&args, &[])
        .success()
        .ends_with_footer("View this issue on Linear: https://linear.app/acme/issue/ENG-1");
    let run = cli.run_tty(&args, &[]);
    assert!(!run.success().stdout.contains("on Linear:"), "{run}");
}

#[test]
fn rejected_relations_identify_either_deleted_endpoint() {
    for verb in ["add", "delete"] {
        for deleted in ["ENG-1", "ENG-2"] {
            let api = MockLinear::start();
            api.on("GetIssueId", issue_id(ISSUE_1))
                .on("GetIssueId", issue_id(ISSUE_2));
            let mutation = if verb == "add" {
                "CreateIssueRelation"
            } else {
                "DeleteIssueRelation"
            };
            if verb == "delete" {
                api.on("FindIssueRelation", relations_of("blocks", ISSUE_1));
            }
            api.on_error(mutation, "Entity not found: Issue");
            for identifier in ["ENG-1", "ENG-2"] {
                api.on_variables(
                    "GetIssueLifecycle",
                    json!({ "id": identifier }),
                    json!({ "issue": {
                    "identifier": identifier, "trashed": identifier == deleted, "archivedAt": null
                } }),
                );
                if identifier == deleted {
                    break;
                }
            }
            let mut args = vec!["issue", "relation", verb, "ENG-1", "blocked-by", "ENG-2"];
            if verb == "delete" {
                args.push("--yes");
            }
            let run = Cli::for_api(&api).run(&args);
            run.not_found()
                .stderr_has(&format!("{deleted} was deleted (in trash)"))
                .stderr_has("Restore it first with `linear issue unarchive ENG-");
            assert!(run.stdout.is_empty(), "{run}");
            assert_eq!(
                api.operations()
                    .iter()
                    .filter(|op| op.as_str() == mutation)
                    .count(),
                1
            );
        }
    }
}

#[test]
fn relation_list_marks_subject_and_both_reference_directions() {
    let api = MockLinear::start();
    api.on("ListIssueRelations", json!({ "issue": {
        "id": ISSUE_1, "identifier": "ENG-1", "title": "Subject", "trashed": true, "archivedAt": null,
        "url": "https://linear.app/workspace-one/issue/ENG-1",
        "relations": { "nodes": [{ "id": "out", "type": "related", "relatedIssue": {
            "identifier": "ENG-2", "title": "Deleted", "trashed": true, "archivedAt": null,
            "url": "https://linear.app/workspace-one/issue/ENG-2"
        } }], "pageInfo": last_page() },
        "inverseRelations": { "nodes": [{ "id": "in", "type": "blocks", "issue": {
            "identifier": "ENG-3", "title": "Archived", "trashed": null, "archivedAt": "2026-11-09T20:50:36.574Z",
            "url": "https://linear.app/workspace-one/issue/ENG-3"
        } }], "pageInfo": last_page() }
    } }));
    let run = Cli::for_api(&api)
        .env_remove("NO_COLOR")
        .run_tty(&["issue", "relation", "list", "ENG-1"], &[]);
    run.success()
        .stdout_has("Relations for ENG-1 [deleted]: Subject")
        .stdout_has("ENG-1 [deleted] related ENG-2 [deleted]: Deleted")
        .stdout_has("ENG-1 [deleted] blocked-by ENG-3 [archived]: Archived");
    for identifier in ["ENG-1", "ENG-2", "ENG-3"] {
        let link = format!(
            "\x1b]8;;https://linear.app/workspace-one/issue/{identifier}\x1b\\{identifier}\x1b]8;;\x1b\\"
        );
        assert!(run.terminal.contains(&link), "{run:?}");
    }
}

#[test]
fn relation_list_formats_each_endpoint_with_its_own_link() {
    let subject_url = "https://linear.app/workspace-one/issue/DEMO-42/subject";
    let outgoing_url = "https://linear.app/workspace-one/issue/DEMO-43/outgoing";
    let incoming_url = "https://linear.app/workspace-one/issue/DEMO-41/incoming";
    let reply = json!({ "issue": {
        "id": ISSUE_1, "identifier": "DEMO-42", "title": "Subject", "trashed": true,
        "archivedAt": null, "url": subject_url,
        "relations": { "nodes": [{ "id": "out", "type": "related", "relatedIssue": {
            "identifier": "DEMO-43", "title": "Outgoing issue", "trashed": null,
            "archivedAt": null, "url": outgoing_url
        } }], "pageInfo": last_page() },
        "inverseRelations": { "nodes": [{ "id": "in", "type": "blocks", "issue": {
            "identifier": "DEMO-41", "title": "Incoming issue", "trashed": null,
            "archivedAt": "2026-11-09T20:50:36.574Z", "url": incoming_url
        } }], "pageInfo": last_page() }
    } });
    let api = MockLinear::start();
    api.on("ListIssueRelations", reply.clone())
        .on("ListIssueRelations", reply);
    let cli = Cli::for_api(&api).env_remove("NO_COLOR").file(
        "cwd/linear.toml",
        r#"[experimental]
templates = true
[templates]
format_issue_id = '''{{ hyperlink(issue.url, issue.identifier, issue.workspace_url_key ~ "/" ~ issue.identifier) }}'''
"#,
    );
    let args = ["issue", "relation", "list", "DEMO-42"];
    let link = |url: &str, label: &str| format!("\x1b]8;;{url}\x1b\\{label}\x1b]8;;\x1b\\");
    let subject = link(subject_url, "DEMO-42");
    let outgoing = link(outgoing_url, "DEMO-43");
    let incoming = link(incoming_url, "DEMO-41");
    let tty = cli.run_tty(&args, &[]);
    tty.success();
    for row in [
        format!("Relations for {subject} [deleted]: Subject"),
        format!("  {subject} [deleted] related {outgoing}: Outgoing issue"),
        format!("  {subject} [deleted] blocked-by {incoming} [archived]: Incoming issue"),
    ] {
        assert!(tty.terminal.contains(&row), "{row:?} missing in {tty}");
    }
    let piped = cli.run(&args);
    piped
        .success()
        .stdout_has("Relations for workspace-one/DEMO-42 [deleted]: Subject")
        .stdout_has("workspace-one/DEMO-42 [deleted] related workspace-one/DEMO-43: Outgoing issue")
        .stdout_has("workspace-one/DEMO-42 [deleted] blocked-by workspace-one/DEMO-41 [archived]");
    assert!(!piped.stdout.contains("\x1b]8;;"), "{piped}");
    assert_eq!(api.operations(), ["ListIssueRelations"; 2]);
}

/// The two issues of a relation, looked up by identifier.
fn relation_pair(api: &MockLinear) {
    api.on_variables("GetIssueId", json!({ "id": "ENG-1" }), issue_id(ISSUE_1))
        .on_variables("GetIssueId", json!({ "id": "ENG-2" }), issue_id(ISSUE_2));
}

#[test]
fn link_and_relation_dry_runs_print_the_write_and_send_none() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    api.on("GetIssueId", issue_id(ISSUE_1));
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &[
                "issue",
                "link",
                "ENG-1",
                "https://example.com/a",
                "-t",
                "Design doc"
            ]
        ),
        [
            json!({ "v": 1, "op": "attachment.link", "workspace": null, "input": {
            "issueId": ISSUE_1, "url": "https://example.com/a", "title": "Design doc"
        } })
        ]
    );
    relation_pair(&api);
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &["issue", "relation", "add", "ENG-1", "blocked-by", "ENG-2"]
        ),
        [
            json!({ "v": 1, "op": "issue-relation.create", "workspace": null, "input": {
            "issueId": ISSUE_2, "relatedIssueId": ISSUE_1, "type": "blocks"
        } })
        ]
    );
    // No --yes: a dry run asks nothing.
    relation_pair(&api);
    api.on("FindIssueRelation", relations_of("blocks", ISSUE_2));
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &["issue", "relation", "delete", "ENG-1", "blocks", "ENG-2"]
        ),
        [
            json!({ "v": 1, "op": "issue-relation.delete", "workspace": null,
                 "id": "relation-1", "input": {} })
        ]
    );
}

#[test]
fn a_refusing_check_stops_a_link_and_a_relation() {
    let api = MockLinear::start();
    api.on("GetIssueId", issue_id(ISSUE_1));
    relation_pair(&api);
    let cli = hooks::refusing(
        Cli::for_api(&api),
        &["attachment.link", "issue-relation.create"],
    );
    cli.run(&["issue", "link", "ENG-1", "https://example.com/a"])
        .refused()
        .stderr_has("gate: Not today");
    cli.run(&["issue", "relation", "add", "ENG-1", "blocks", "ENG-2"])
        .refused()
        .stderr_has("gate: Not today");
    hooks::assert_no_writes(&api);
}
