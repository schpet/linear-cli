//! The `release-note` command group.
use serde_json::{Value, json};

use crate::support::{Cli, MockLinear, hooks};
use crate::web::{open_stubs, opened};

const NOTE: &str = "00000000-0000-4000-8000-00000000000a";
const PIPELINE: &str = "00000000-0000-4000-8000-0000000000b1";
const WEBSITE: &str = "00000000-0000-4000-8000-0000000000b2";
const OLD: &str = "00000000-0000-4000-8000-0000000000c1";
const NEW: &str = "00000000-0000-4000-8000-0000000000c2";
const SLUG: &str = "a1b2c3d4e5f6";
const URL: &str = "https://linear.app/acme/release-notes/spring-a1b2c3d4e5f6";

fn pipeline(id: &str, name: &str, slug: &str) -> Value {
    json!({ "id": id, "name": name, "slugId": slug })
}

fn release(id: &str, name: &str, version: Value) -> Value {
    json!({ "id": id, "name": name, "version": version })
}

fn last_page(nodes: Value) -> Value {
    json!({ "nodes": nodes, "pageInfo": { "hasNextPage": false, "endCursor": null } })
}

fn pipelines(nodes: Value) -> Value {
    json!({ "releasePipelines": last_page(nodes) })
}

/// The lookup of a pipeline by name.
fn on_pipelines(api: &MockLinear) {
    api.on(
        "ListReleasePipelines",
        pipelines(json!([
            pipeline(PIPELINE, "Mobile App", "mobile-1"),
            pipeline(WEBSITE, "Website", "web-1"),
        ])),
    );
}

/// A release as a lookup by name or version returns it.
fn found(id: &str, name: &str, version: &str, pipeline: (&str, &str)) -> Value {
    json!({
        "id": id, "name": name, "version": version,
        "pipeline": { "id": pipeline.0, "name": pipeline.1 }
    })
}

/// Answers the lookup of the release `input` with `nodes`, when it asks for
/// that value in that pipeline, or in all of them.
fn on_release(api: &MockLinear, input: &str, pipeline: Option<&str>, nodes: &[Value]) {
    let mut variables = json!({ "input": input, "first": 100, "after": null });
    if let Some(id) = pipeline {
        variables["pipeline"] = json!({ "id": { "eq": id } });
    }
    api.on_variables(
        "ResolveReleases",
        variables,
        json!({ "releases": last_page(json!(nodes)) }),
    );
}

/// Answers the check of the release `id` with the pipeline it belongs to.
fn on_release_id(api: &MockLinear, id: &str, pipeline: (&str, &str)) {
    api.on_variables(
        "GetReleasePipeline",
        json!({ "id": id }),
        json!({ "release": { "pipeline": { "id": pipeline.0, "name": pipeline.1 } } }),
    );
}

const MOBILE_APP: (&str, &str) = (PIPELINE, "Mobile App");

/// The lookups of a pipeline by name and of the releases 1.0 and 1.2 in it.
fn lookups(api: &MockLinear) {
    on_pipelines(api);
    for (id, name, version) in [(OLD, "Winter", "1.0"), (NEW, "Spring", "1.2")] {
        let release = found(id, name, version, MOBILE_APP);
        on_release(api, version, Some(PIPELINE), &[release]);
    }
}

/// How Linear words a missing release note, unlike any other entity.
fn on_missing_note(api: &MockLinear, operation: &str) {
    let body = json!({ "data": null, "errors": [{
        "message": "not found",
        "extensions": {
            "code": "INPUT_ERROR", "userPresentableMessage": "Release note not found."
        }
    }] });
    api.on_raw(operation, 400, &body.to_string());
}

fn listed(title: Value, first: Value, last: Value, count: u32) -> Value {
    json!({
        "id": NOTE, "slugId": SLUG, "title": title, "url": URL, "releaseCount": count,
        "firstRelease": first, "lastRelease": last, "generationStatus": "completed",
        "pipeline": pipeline(PIPELINE, "Mobile App", "mobile-1"),
        "createdAt": "2020-01-02T03:04:05.000Z", "updatedAt": "2020-01-02T03:04:05.000Z"
    })
}

fn details(title: Value, content: Value, status: Value) -> Value {
    json!({ "releaseNote": {
        "id": NOTE, "slugId": SLUG, "title": title, "url": URL, "generationStatus": status,
        "pipeline": pipeline(PIPELINE, "Mobile App", "mobile-1"),
        "releases": [release(NEW, "Spring", json!("1.2")), release(OLD, "1.0", json!("1.0"))],
        "documentContent": content,
        "createdAt": "2020-01-02T03:04:05.000Z", "updatedAt": "2020-01-02T03:04:05.000Z"
    } })
}

fn named(title: Value, status: Value) -> Value {
    json!({
        "id": NOTE, "slugId": SLUG, "title": title, "url": URL, "generationStatus": status,
        "pipeline": pipeline(PIPELINE, "Mobile App", "mobile-1")
    })
}

fn looked_up() -> Value {
    json!({ "releaseNote": named(json!("Spring release"), Value::Null) })
}

fn created(title: Value, status: Value) -> Value {
    json!({ "releaseNoteCreate": { "success": true, "releaseNote": named(title, status) } })
}

fn updated() -> Value {
    json!({ "releaseNoteUpdate": {
        "success": true, "releaseNote": named(json!("Spring release"), Value::Null)
    } })
}

#[test]
fn list_json_keeps_linears_field_names() {
    let api = MockLinear::start();
    let note = listed(
        json!("Spring release"),
        release(OLD, "Winter", json!("1.0")),
        release(NEW, "Spring", json!("1.2")),
        3,
    );
    api.on(
        "ListReleaseNotes",
        json!({ "releaseNotes": last_page(json!([note.clone()])) }),
    );
    let notes = Cli::for_api(&api)
        .run(&["release-note", "list", "--json"])
        .success()
        .json();
    assert_eq!(notes, json!([note]));
    assert_eq!(
        api.variables("ListReleaseNotes"),
        json!({ "filter": null, "first": 50, "after": null })
    );
}

#[test]
fn list_prints_the_releases_each_note_covers() {
    let api = MockLinear::start();
    let (old, new) = (
        release(OLD, "Winter", json!("1.0")),
        release(NEW, "Spring", Value::Null),
    );
    api.on(
        "ListReleaseNotes",
        json!({ "releaseNotes": last_page(json!([
            listed(json!("Spring release"), old.clone(), new, 3),
            listed(Value::Null, old.clone(), old, 1),
            listed(json!("Nothing"), Value::Null, Value::Null, 0),
        ])) }),
    );
    let run = Cli::for_api(&api).run(&["release-note", "list"]);
    run.success()
        .stdout_has("SLUG")
        .stdout_has("Mobile App")
        .stdout_has("1.0 to Spring (3)")
        .stdout_has("(untitled)");
    let single = run.stdout.lines().nth(2).expect("the second note");
    assert!(
        single.contains("  1.0  ") && !single.contains(" to "),
        "{run}"
    );
}

#[test]
fn list_filters_by_pipeline_and_release() {
    // A UUID needs no lookup.
    for (pipeline_name, looked_up) in [("mobile app", true), ("mobile-1", true), (PIPELINE, false)]
    {
        let api = MockLinear::start();
        if looked_up {
            on_pipelines(&api);
        }
        let release = found(NEW, "Spring", "1.2", MOBILE_APP);
        on_release(&api, "1.2", Some(PIPELINE), &[release]);
        api.on(
            "ListReleaseNotes",
            json!({ "releaseNotes": last_page(json!([])) }),
        );
        Cli::for_api(&api)
            .run(&[
                "release-note",
                "list",
                "--pipeline",
                pipeline_name,
                "--release",
                "1.2",
            ])
            .success()
            .stdout_has("No release notes found.");
        assert_eq!(
            api.variables("ListReleaseNotes")["filter"],
            json!({ "pipeline": { "id": { "eq": PIPELINE } }, "release": { "id": { "eq": NEW } } })
        );
    }
}

#[test]
fn an_unknown_or_ambiguous_pipeline_is_explained() {
    let api = MockLinear::start();
    api.on(
        "ListReleasePipelines",
        pipelines(json!([pipeline(PIPELINE, "Mobile App", "mobile-1")])),
    )
    .on("ListReleasePipelines", pipelines(json!([])))
    .on(
        "ListReleasePipelines",
        pipelines(json!([
            pipeline(PIPELINE, "Mobile", "mobile-1"),
            pipeline(NOTE, "mobile", "mobile-2"),
        ])),
    );
    let cli = Cli::for_api(&api);
    let list = |name: &str| cli.run(&["release-note", "list", "--pipeline", name]);
    list("Desktop")
        .not_found()
        .stderr_has("Release pipeline not found: Desktop")
        .stderr_has("Pass one of: Mobile App.");
    list("Desktop")
        .not_found()
        .stderr_has("This workspace has no release pipelines.");
    list("Mobile")
        .failure()
        .stderr_has("Release pipeline \"Mobile\" is ambiguous")
        .stderr_has(&format!("mobile (mobile-2): {NOTE}"))
        .stderr_has("Pass the pipeline UUID instead.");
}

#[test]
fn view_shows_the_note_its_releases_and_its_text() {
    let api = MockLinear::start();
    let content = json!({ "content": "## New\n\n- Dark mode" });
    let note = details(json!("Spring release"), content.clone(), Value::Null);
    api.on("GetReleaseNote", note.clone())
        .on("GetReleaseNote", note.clone())
        .on("GetReleaseNote", note.clone());
    let cli = Cli::for_api(&api);
    cli.run(&["release-note", "view", SLUG])
        .success()
        .stdout_has("# Spring release\n\n**Slug:** a1b2c3d4e5f6\n")
        .stdout_has("**Pipeline:** Mobile App\n**Releases:** Spring (1.2), 1.0\n")
        .stdout_has("\n\n## New\n\n- Dark mode\n");
    assert_eq!(api.variables("GetReleaseNote"), json!({ "id": SLUG }));
    let raw = cli.run(&["release-note", "view", SLUG, "--raw"]);
    raw.success();
    assert_eq!(raw.stdout, "## New\n\n- Dark mode\n");
    let json = cli.run(&["release-note", "view", SLUG, "--json"]);
    assert_eq!(json.success().json(), note["releaseNote"]);
}

#[test]
fn view_ends_with_a_link_on_a_terminal() {
    let api = MockLinear::start();
    api.on(
        "GetReleaseNote",
        details(json!("Spring release"), Value::Null, Value::Null),
    );
    Cli::for_api(&api)
        .run_tty(&["release-note", "view", SLUG, "--no-pager"], &[])
        .success()
        .ends_with_footer(&format!("View this release note on Linear: {URL}"));
}

#[test]
fn view_of_an_untitled_note_without_text_says_so() {
    for (status, text) in [
        (
            json!("pending"),
            "Linear is still writing this release note",
        ),
        (Value::Null, "This release note has no text yet"),
    ] {
        let api = MockLinear::start();
        api.on("GetReleaseNote", details(Value::Null, Value::Null, status));
        Cli::for_api(&api)
            .run(&["release-note", "view", SLUG])
            .success()
            .stdout_has("# a1b2c3d4e5f6 (untitled)\n")
            .stdout_has(text);
    }
}

#[test]
fn view_opens_the_note_in_the_browser() {
    let api = MockLinear::start();
    api.on("GetReleaseNoteTitle", looked_up());
    let cli = open_stubs(Cli::for_api(&api));
    cli.run(&["release-note", "view", SLUG, "--web"]).success();
    assert_eq!(opened(&cli), [URL]);
}

#[test]
fn an_unknown_note_is_not_found() {
    let api = MockLinear::start();
    for operation in [
        "GetReleaseNote",
        "GetReleaseNoteTitle",
        "GetReleaseNoteTitle",
        "UpdateReleaseNote",
    ] {
        on_missing_note(&api, operation);
    }
    api.on_error("UpdateReleaseNote", "Entity not found: ReleaseNote");
    let cli = Cli::for_api(&api);
    for args in [
        &["view", "nope"][..],
        &["delete", "nope", "--yes"],
        &["update", "nope", "--title", "x"],
    ] {
        cli.run(&[&["release-note"][..], args].concat())
            .not_found()
            .stderr_has("Release note not found: nope");
    }
    for _ in 0..2 {
        cli.run(&["release-note", "update", NOTE, "--title", "x"])
            .not_found()
            .stderr_has(&format!("Release note not found: {NOTE}"));
    }
}

/// The note is there, so it must not be called missing.
#[test]
fn update_with_an_unknown_release_does_not_blame_the_note() {
    let api = MockLinear::start();
    api.on_error("UpdateReleaseNote", "Entity not found: Release");
    let run = Cli::for_api(&api).run(&["release-note", "update", NOTE, "--release", NEW]);
    run.not_found().stderr_has("Entity not found: Release");
    assert!(!run.stderr.contains("Release note not found"), "{run}");
}

const CREATE: [&str; 4] = ["release-note", "create", "--pipeline", "Mobile App"];

/// A release of another pipeline is as good as missing, however it is named.
#[test]
fn a_release_outside_the_pipeline_is_not_found() {
    let not_in =
        |release: &str| format!("Release not found: {release} in the pipeline \"Mobile App\"\n");
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    for args in [
        &[&CREATE[..], &["--release", "2.0"]].concat()[..],
        &[
            "release-note",
            "list",
            "--pipeline",
            "Mobile App",
            "--release",
            "2.0",
        ],
        &["release-note", "update", NOTE, "--release", "2.0"],
    ] {
        if args.contains(&"update") {
            api.on("GetReleaseNoteTitle", looked_up());
        } else {
            on_pipelines(&api);
        }
        on_release(&api, "2.0", Some(PIPELINE), &[]);
        cli.run(args)
            .not_found()
            .stderr_has(&not_in("2.0"))
            .stderr_has("Pass a release UUID, exact release name, or exact version.");
    }
    for args in [
        &[&CREATE[..], &["--release", NEW]].concat()[..],
        &[
            "release-note",
            "list",
            "--pipeline",
            "Mobile App",
            "--release",
            NEW,
        ],
        &["release-note", "update", SLUG, "--release", NEW],
    ] {
        if args.contains(&"update") {
            api.on("GetReleaseNoteTitle", looked_up());
        } else {
            on_pipelines(&api);
        }
        on_release_id(&api, NEW, (WEBSITE, "Website"));
        cli.run(args)
            .not_found()
            .stderr_has(&not_in(NEW))
            .stderr_has("That release belongs to the pipeline \"Website\".");
    }
    on_pipelines(&api);
    api.on_error("GetReleasePipeline", "Entity not found: Release");
    cli.run(&[&CREATE[..], &["--release", NEW]].concat())
        .not_found()
        .stderr_has(&format!("Release not found: {NEW}"));
    hooks::assert_no_writes(&api);
}

#[test]
fn an_ambiguous_release_names_the_pipeline_of_each_match() {
    let api = MockLinear::start();
    on_release(
        &api,
        "1.2",
        None,
        &[
            found(OLD, "Spring", "1.2", MOBILE_APP),
            found(NEW, "Relaunch", "1.2", (WEBSITE, "Website")),
        ],
    );
    Cli::for_api(&api)
        .run(&["release-note", "list", "--release", "1.2"])
        .failure()
        .stderr_has(&format!(
            "Release \"1.2\" is ambiguous; it matches:\n  Spring (1.2) in Mobile App: {OLD}\n  Relaunch (1.2) in Website: {NEW}\n"
        ))
        .stderr_has("Pass the release UUID instead.");
}

#[test]
fn a_release_uuid_in_two_spellings_is_sent_once() {
    let api = MockLinear::start();
    on_release_id(&api, NEW, MOBILE_APP);
    on_release_id(&api, NEW, MOBILE_APP);
    api.on(
        "CreateReleaseNote",
        created(json!("Spring release"), Value::Null),
    );
    Cli::for_api(&api)
        .run(&[
            "release-note",
            "create",
            "--pipeline",
            &PIPELINE.to_uppercase(),
            "--release",
            &NEW.to_uppercase(),
            "--release",
            NEW,
        ])
        .success();
    assert_eq!(
        api.variables("CreateReleaseNote"),
        json!({ "input": { "pipelineId": PIPELINE, "releaseIds": [NEW] } })
    );
}

/// A status this version does not know must not make a finished create fail.
#[test]
fn an_unknown_generation_status_is_taken_as_it_is() {
    let api = MockLinear::start();
    let note = details(json!("Spring release"), Value::Null, json!("reviewing"));
    on_release_id(&api, NEW, MOBILE_APP);
    api.on(
        "CreateReleaseNote",
        created(json!("Spring release"), json!("reviewing")),
    )
    .on("GetReleaseNote", note.clone());
    let cli = Cli::for_api(&api);
    let run = cli.run(&[
        "release-note",
        "create",
        "--pipeline",
        PIPELINE,
        "--release",
        NEW,
    ]);
    run.success()
        .stdout_has("✓ Created release note Spring release\n");
    assert!(!run.stderr.contains("still writing"), "{run}");
    let json = cli.run(&["release-note", "view", SLUG, "--json"]);
    assert_eq!(json.success().json(), note["releaseNote"]);
}

#[test]
fn create_for_listed_releases_sends_their_ids_once() {
    let api = MockLinear::start();
    lookups(&api);
    let winter = found(OLD, "Winter", "1.0", MOBILE_APP);
    on_release(&api, "Winter", Some(PIPELINE), &[winter]);
    api.on(
        "CreateReleaseNote",
        created(json!("Spring release"), Value::Null),
    );
    Cli::for_api(&api)
        .file("cwd/notes.md", "## New\n\n- Dark mode\n")
        .run(&[
            "release-note",
            "create",
            "--pipeline",
            "Mobile App",
            "--release",
            "1.0",
            "--release",
            "1.2",
            "--release",
            "Winter",
            "--title",
            "Spring release",
            "--content-file",
            "notes.md",
        ])
        .success()
        .stdout_has(&format!("✓ Created release note Spring release\n{URL}\n"));
    assert_eq!(
        api.variables("CreateReleaseNote"),
        json!({ "input": {
            "pipelineId": PIPELINE, "title": "Spring release",
            "content": "## New\n\n- Dark mode", "releaseIds": [OLD, NEW]
        } })
    );
}

#[test]
fn create_for_a_range_says_when_linear_writes_the_text() {
    let api = MockLinear::start();
    lookups(&api);
    api.on("CreateReleaseNote", created(Value::Null, json!("pending")));
    Cli::for_api(&api)
        .run(&[
            "release-note",
            "create",
            "--pipeline",
            "mobile-1",
            "--from-release",
            "1.0",
            "--to-release",
            "1.2",
        ])
        .success()
        .stdout_has("✓ Created release note a1b2c3d4e5f6 (untitled)\n")
        .stderr_has("Linear is still writing the text of this release note.");
    assert_eq!(
        api.variables("CreateReleaseNote"),
        json!({ "input": {
            "pipelineId": PIPELINE, "rangeFromReleaseId": OLD, "rangeToReleaseId": NEW
        } })
    );
}

#[test]
fn update_by_slug_names_the_note_by_uuid() {
    let api = MockLinear::start();
    api.on("GetReleaseNoteTitle", looked_up())
        .on("UpdateReleaseNote", updated());
    Cli::for_api(&api)
        .stdin(b"New text\n")
        .run(&["release-note", "update", SLUG, "--content-file", "-"])
        .success()
        .stdout_has(&format!("✓ Updated release note Spring release\n{URL}\n"));
    assert_eq!(
        api.variables("UpdateReleaseNote"),
        json!({ "id": NOTE, "input": { "content": "New text" } })
    );
}

#[test]
fn update_by_uuid_replaces_the_title_and_releases_without_a_lookup() {
    let api = MockLinear::start();
    api.on("UpdateReleaseNote", updated());
    Cli::for_api(&api)
        .run(&[
            "release-note",
            "update",
            &NOTE.to_uppercase(),
            "--title",
            "Spring release",
            "--release",
            NEW,
        ])
        .success();
    assert_eq!(api.operations(), ["UpdateReleaseNote"]);
    assert_eq!(
        api.variables("UpdateReleaseNote"),
        json!({ "id": NOTE, "input": { "title": "Spring release", "releaseIds": [NEW] } })
    );
}

/// A name means a release of the note's own pipeline, so the note is looked
/// up even though its UUID is known.
#[test]
fn update_by_uuid_looks_release_names_up_in_the_notes_pipeline() {
    let api = MockLinear::start();
    api.on("GetReleaseNoteTitle", looked_up())
        .on("UpdateReleaseNote", updated());
    let winter = found(OLD, "Winter", "1.0", MOBILE_APP);
    on_release(&api, "1.0", Some(PIPELINE), &[winter]);
    on_release_id(&api, NEW, MOBILE_APP);
    Cli::for_api(&api)
        .run(&[
            "release-note",
            "update",
            NOTE,
            "--from-release",
            "1.0",
            "--to-release",
            NEW,
        ])
        .success();
    assert_eq!(api.variables("GetReleaseNoteTitle"), json!({ "id": NOTE }));
    assert_eq!(
        api.variables("UpdateReleaseNote"),
        json!({ "id": NOTE, "input": { "rangeFromReleaseId": OLD, "rangeToReleaseId": NEW } })
    );
}

#[test]
fn bad_input_is_a_usage_error_before_any_request() {
    let api = MockLinear::start();
    let create = ["create", "--pipeline", "Mobile App"];
    for args in [
        &create[..],
        &["create", "--release", "1.0"],
        &[&create[..], &["--from-release", "1.0"]].concat(),
        &[&create[..], &["--to-release", "1.0"]].concat(),
        &[
            &create[..],
            &[
                "--release",
                "1.0",
                "--from-release",
                "1.0",
                "--to-release",
                "1.2",
            ],
        ]
        .concat(),
        &[
            &create[..],
            &["--release", "1.0", "--content", "a", "--content-file", "b"],
        ]
        .concat(),
        // An empty file is no text: neither left out nor sent as empty.
        &[
            &create[..],
            &["--release", "1.0", "--content-file", "empty.md"],
        ]
        .concat(),
        &["update", SLUG],
        &["update", SLUG, "--content-file", "empty.md"],
        &["update", SLUG, "--title", "x", "--content-file", "empty.md"],
        &["update", SLUG, "--from-release", "1.0"],
        &["view", SLUG, "--raw", "--json"],
        &["delete", SLUG],
    ] {
        Cli::for_api(&api)
            .file("cwd/empty.md", "\n")
            .run(&[&["release-note"][..], args].concat())
            .usage_error();
    }
    assert!(api.requests().is_empty(), "{:?}", api.operations());
}

#[test]
fn a_url_or_a_missing_file_is_refused_before_any_request() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    cli.run(&["release-note", "view", URL])
        .failure()
        .stderr_has("Pass a release note ID or slug.");
    cli.run(&["release-note", "update", SLUG, "--content-file", "nope.md"])
        .failure()
        .stderr_has("File not found: nope.md");
    assert!(api.requests().is_empty());
}

#[test]
fn delete_names_the_note_and_asks_first() {
    let api = MockLinear::start();
    api.on("GetReleaseNoteTitle", looked_up());
    let cli = Cli::for_api(&api);
    cli.run_tty(
        &["release-note", "delete", SLUG],
        &[("Delete release note \"Spring release\"? (y/N)", "\r")],
    )
    .success()
    .stdout_has("Canceled.");
    hooks::assert_no_writes(&api);

    api.on("GetReleaseNoteTitle", looked_up()).on(
        "DeleteReleaseNote",
        json!({ "releaseNoteDelete": { "success": true } }),
    );
    cli.run(&["release-note", "delete", SLUG, "--yes"])
        .success()
        .stdout_has("✓ Deleted release note Spring release\n");
    assert_eq!(api.variables("DeleteReleaseNote"), json!({ "id": NOTE }));
}

#[test]
fn unsuccessful_replies_fail() {
    let api = MockLinear::start();
    api.on("GetReleaseNoteTitle", looked_up())
        .on(
            "DeleteReleaseNote",
            json!({ "releaseNoteDelete": { "success": false } }),
        )
        .on(
            "UpdateReleaseNote",
            json!({ "releaseNoteUpdate": {
                "success": false, "releaseNote": named(json!("Spring release"), Value::Null)
            } }),
        )
        .on(
            "CreateReleaseNote",
            json!({ "releaseNoteCreate": {
                "success": false, "releaseNote": named(json!("Spring release"), Value::Null)
            } }),
        );
    on_release_id(&api, NEW, MOBILE_APP);
    let cli = Cli::for_api(&api);
    let create = cli.run(&[
        "release-note",
        "create",
        "--pipeline",
        PIPELINE,
        "--release",
        NEW,
    ]);
    create
        .failure()
        .stderr_has("Linear did not create the release note");
    assert!(create.stdout.is_empty(), "{create}");
    cli.run(&["release-note", "delete", SLUG, "--yes"])
        .failure()
        .stderr_has("Linear did not delete the release note");
    cli.run(&["release-note", "update", NOTE, "--title", "x"])
        .failure()
        .stderr_has("Linear did not update the release note");
}

#[test]
fn a_dry_run_prints_the_writes_and_sends_none() {
    let api = MockLinear::start();
    lookups(&api);
    let cli = Cli::for_api(&api);
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &[
                "release-note",
                "create",
                "--pipeline",
                "Mobile App",
                "--from-release",
                "1.0",
                "--to-release",
                "1.2",
                "--content",
                "Text",
            ]
        ),
        [json!({
            "v": 1, "op": "release-note.create", "workspace": null, "input": {
                "pipelineId": PIPELINE, "content": "Text",
                "rangeFromReleaseId": OLD, "rangeToReleaseId": NEW
            }
        })]
    );
    api.on("GetReleaseNoteTitle", looked_up())
        .on("GetReleaseNoteTitle", looked_up());
    assert_eq!(
        hooks::dry_run(
            &api,
            &cli,
            &["release-note", "update", SLUG, "--title", "x"]
        ),
        [json!({
            "v": 1, "op": "release-note.update", "workspace": null, "id": NOTE,
            "input": { "title": "x" }
        })]
    );
    assert_eq!(
        hooks::dry_run(&api, &cli, &["release-note", "delete", SLUG]),
        [json!({
            "v": 1, "op": "release-note.delete", "workspace": null, "id": NOTE, "input": {}
        })]
    );
}

#[test]
fn a_hook_can_refuse_each_write() {
    let api = MockLinear::start();
    api.on("GetReleaseNoteTitle", looked_up());
    on_release_id(&api, NEW, MOBILE_APP);
    let cli = hooks::refusing(
        Cli::for_api(&api),
        &[
            "release-note.create",
            "release-note.update",
            "release-note.delete",
        ],
    );
    for args in [
        &["create", "--pipeline", PIPELINE, "--release", NEW][..],
        &["update", NOTE, "--title", "x"],
        &["delete", SLUG, "--yes"],
    ] {
        cli.run(&[&["release-note"][..], args].concat())
            .refused()
            .stderr_has("Not today");
    }
    hooks::assert_no_writes(&api);
}
