//! Credential resolution and the `auth` command group.
use serde_json::json;

use crate::harness::viewer;
use crate::support::{Cli, MockLinear};

const INLINE: &str = "default = \"beta\"\nacme = \"key-acme\"\nbeta = \"key-beta\"\n";

fn token(cli: &Cli, args: &[&str]) -> String {
    let mut argv = vec!["auth", "token"];
    argv.extend_from_slice(args);
    let run = cli.run(&argv);
    run.success();
    run.stdout.trim_end().to_owned()
}

#[test]
fn env_key_is_used() {
    assert_eq!(
        token(&Cli::new().env("LINEAR_API_KEY", "lin_env"), &[]),
        "lin_env"
    );
}

#[test]
fn missing_key_fails_with_guidance() {
    Cli::new()
        .run(&["auth", "token"])
        .auth_failure()
        .stderr_has("No credentials configured")
        .stderr_has("linear auth login");
}

#[test]
fn inline_credentials_use_default_or_selected_workspace() {
    let cli = Cli::new().credentials(INLINE);
    assert_eq!(token(&cli, &[]), "key-beta");
    assert_eq!(token(&cli, &["--workspace", "acme"]), "key-acme");
    assert_eq!(
        cli.run(&["--workspace", "acme", "auth", "token"])
            .success()
            .stdout
            .trim_end(),
        "key-acme"
    );
}

#[test]
fn unknown_workspace_fails() {
    Cli::new()
        .credentials(INLINE)
        .run(&["auth", "token", "--workspace", "nope"])
        .auth_failure()
        .stderr_has("\"nope\"");
}

#[test]
fn env_key_conflicts_with_workspace_flag() {
    Cli::new()
        .credentials(INLINE)
        .env("LINEAR_API_KEY", "lin_env")
        .run(&["auth", "token", "--workspace", "acme"])
        .usage_error()
        .stderr_has("--workspace");
}

#[test]
fn credentials_fall_back_to_home_config_without_xdg() {
    let cli = Cli::new().env_remove("XDG_CONFIG_HOME").credentials(INLINE);
    assert_eq!(token(&cli, &[]), "key-beta");
}

#[test]
fn whoami_sends_the_selected_workspace_key() {
    let api = MockLinear::start();
    api.on("AuthStatus", viewer());
    Cli::new()
        .endpoint(&api)
        .credentials(INLINE)
        .run(&["auth", "whoami", "--workspace", "acme"])
        .success()
        .stdout_has("Acme")
        .stdout_has("alice@example.com");
    assert_eq!(
        api.request("AuthStatus").header("authorization"),
        Some("key-acme")
    );
}

#[test]
fn whoami_reports_api_errors() {
    let api = MockLinear::start();
    api.on_error("AuthStatus", "Authentication required");
    Cli::for_api(&api)
        .run(&["auth", "whoami"])
        .failure()
        .stderr_has("Authentication required");
}

pub fn login_viewer() -> serde_json::Value {
    json!({
        "viewer": {
            "name": "Alice Example", "email": "alice@example.com",
            "organization": { "name": "Acme", "urlKey": "acme" }
        }
    })
}

const CREDENTIALS: &str = "home/.config/linear/credentials.toml";

fn credentials_toml(cli: &Cli) -> toml::Table {
    cli.read(CREDENTIALS)
        .parse()
        .expect("credentials file is TOML")
}

/// A sandbox for each place an API key can be configured, with that key.
fn configured_keys() -> [(&'static str, &'static str, Cli); 3] {
    [
        (
            "environment",
            "lin_env",
            Cli::new().env("LINEAR_API_KEY", "lin_env"),
        ),
        (
            ".env",
            "lin_dotenv",
            Cli::new()
                .env_remove("LINEAR_IGNORE_ENV_FILE")
                .file("cwd/.env", "LINEAR_API_KEY=lin_dotenv"),
        ),
        (
            "config file",
            "lin_toml",
            Cli::new().file("cwd/.linear.toml", "api_key = \"lin_toml\"\n"),
        ),
    ]
}

fn gamma_viewer() -> serde_json::Value {
    let mut viewer = login_viewer();
    viewer["viewer"]["organization"]["urlKey"] = json!("gamma");
    viewer
}

const MIGRATION_NOTICE: &str = "\nYour credentials are stored as plaintext in the credentials file.\n\
     Run `linear auth migrate` to move them to the system keyring.\n";
const PRECEDENCE_WARNING: &str = "Warning: LINEAR_API_KEY is set and takes precedence over stored credentials.\n\
     Remove it from your shell config to use multi-workspace auth.\n";

/// A configured key is no reason to skip a login: the key given to it is
/// still checked and stored. The plaintext file keeps macOS off the keychain.
#[test]
fn login_stores_a_piped_key_while_an_api_key_is_configured() {
    for (name, _, cli) in configured_keys() {
        let api = MockLinear::start();
        api.on("GetViewerAccount", gamma_viewer());
        // Linux checks for secret-tool before suggesting the keyring.
        let cli = cli
            .endpoint(&api)
            .credentials(INLINE)
            .stub_bin("secret-tool", "exit 0")
            .stdin(b"key-gamma\n");
        let run = cli.run(&["auth", "login"]);
        run.success();
        assert_eq!(
            run.stdout,
            "Logged in to workspace: Acme (gamma)\n  \
             User: Alice Example <alice@example.com>\n\
             Note: Credential stored as plaintext to match existing format.\n",
            "{name}"
        );
        let warning = if name == "config file" {
            ""
        } else {
            PRECEDENCE_WARNING
        };
        assert_eq!(run.stderr, format!("{MIGRATION_NOTICE}{warning}"), "{name}");
        assert_eq!(
            api.request("GetViewerAccount").header("authorization"),
            Some("key-gamma"),
            "{name}"
        );
        assert_eq!(
            credentials_toml(&cli).get("gamma").and_then(|v| v.as_str()),
            Some("key-gamma"),
            "{name}"
        );
    }
}

#[test]
fn login_asks_for_a_key_while_an_api_key_is_configured() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", gamma_viewer());
    let cli = Cli::new()
        .endpoint(&api)
        .credentials(INLINE)
        .stub_bin("secret-tool", "exit 0")
        .env("LINEAR_API_KEY", "lin_env");
    cli.run_tty(
        &["auth", "login"],
        &[
            // API key is the first choice and the default.
            ("How do you want to log in?", "\r"),
            ("API key:", "key-gamma\r"),
            ("Migrate all credentials to the system keyring", "n\r"),
        ],
    )
    .success()
    .stdout_has("Logged in to workspace: Acme (gamma)")
    .stdout_has("LINEAR_API_KEY is set and takes precedence over stored credentials.");
    assert_eq!(
        api.request("GetViewerAccount").header("authorization"),
        Some("key-gamma")
    );
    assert_eq!(
        credentials_toml(&cli).get("gamma").and_then(|v| v.as_str()),
        Some("key-gamma")
    );
}

#[test]
fn login_with_an_explicit_key_ignores_the_configured_key() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    let cli = Cli::new().endpoint(&api).env("LINEAR_API_KEY", "lin_env");
    cli.run(&["auth", "login", "--key", "lin_new", "--plaintext"])
        .success();
    assert_eq!(
        api.request("GetViewerAccount").header("authorization"),
        Some("lin_new")
    );
}

#[test]
fn login_help_says_what_plaintext_does_to_a_keyring_store() {
    let run = Cli::new().run(&["auth", "login", "--help"]);
    run.success()
        .stdout_has("this moves the whole credentials file to plaintext")
        .stdout_has("the other workspaces' API keys are copied out of the keyring into the file")
        .stdout_has("refused")
        .stdout_has("while another workspace's OAuth login is in the keyring");
}

/// With --workspace the plaintext conversion is known to be impossible
/// before the key is read: no prompt, no request.
/// A workspace named like a key of the plaintext layout cannot be stored
/// in it: refused before the key is checked with Linear.
#[test]
fn a_plaintext_key_login_to_a_reserved_workspace_name_fails_first() {
    let keyring = "default = \"beta\"\nworkspaces = [\"beta\"]\n";
    let plaintext = "beta = \"lin_beta\"\n";
    for (file, flags, hint) in [
        (keyring, &["--plaintext"][..], "Log in without --plaintext"),
        (plaintext, &[][..], "linear auth migrate"),
    ] {
        let api = MockLinear::start();
        let cli = Cli::new().endpoint(&api).credentials(file);
        let mut args = vec![
            "--workspace",
            "workspaces",
            "auth",
            "login",
            "--key",
            "lin_new",
        ];
        args.extend_from_slice(flags);
        cli.run(&args)
            .usage_error()
            .stderr_has(
                "A workspace named \"workspaces\" cannot be stored in a plaintext credentials file",
            )
            .stderr_has(hint);
        assert!(api.requests().is_empty());
        assert_eq!(cli.read(CREDENTIALS), file);
    }
}

#[test]
fn a_plaintext_key_login_that_would_expose_another_oauth_login_fails_first() {
    let api = MockLinear::start();
    let keyring = "default = \"beta\"\nworkspaces = [\"beta\"]\noauth = [\"beta\"]\n";
    let cli = Cli::new().endpoint(&api).credentials(keyring);
    cli.run(&[
        "--workspace",
        "alpha",
        "auth",
        "login",
        "--key",
        "lin_new",
        "--plaintext",
    ])
    .usage_error()
    .stderr_has("Would write the OAuth login for \"beta\" to a plaintext file");
    assert!(api.requests().is_empty());
    assert_eq!(cli.read(CREDENTIALS), keyring);
}

/// With two OAuth logins in the keyring, a plaintext login copies one out
/// whichever workspace the key belongs to: refused before the key is sent
/// anywhere (nothing listens at this endpoint).
#[test]
fn a_plaintext_key_login_that_must_expose_an_oauth_login_fails_without_a_request() {
    let keyring =
        "default = \"alpha\"\nworkspaces = [\"alpha\", \"beta\"]\noauth = [\"alpha\", \"beta\"]\n";
    let cli = Cli::new()
        .env("LINEAR_GRAPHQL_ENDPOINT", "http://127.0.0.1:1/graphql")
        .credentials(keyring);
    cli.run(&["auth", "login", "--key", "lin_new", "--plaintext"])
        .usage_error()
        .stderr_has("Would write another workspace's OAuth login to a plaintext file")
        .stderr_has(
            "Log out of all but one of \"alpha\", \"beta\" first, or log in without --plaintext.",
        );
    assert_eq!(cli.read(CREDENTIALS), keyring);
}

#[test]
fn login_refuses_a_key_for_another_workspace_than_the_flag_names() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    let cli = Cli::new().endpoint(&api).credentials(INLINE);
    cli.run(&["--workspace", "beta", "auth", "login", "--key", "lin_new"])
        .auth_failure()
        .stderr_has("This API key belongs to acme, not beta")
        .stderr_has("Create a key in beta, or drop --workspace");
    assert_eq!(cli.read(CREDENTIALS), INLINE);
    assert!(
        api.requests()
            .iter()
            .all(|request| request.path != "/oauth/revoke")
    );
}

/// A workspace from project config or the environment picks the login other
/// commands use; it does not restrict which workspace a login stores.
#[test]
fn login_stores_a_key_for_another_workspace_than_the_configured_one() {
    for cli in [
        Cli::new().file("cwd/.linear.toml", "workspace = \"beta\"\n"),
        Cli::new().env("LINEAR_WORKSPACE", "beta"),
    ] {
        let api = MockLinear::start();
        api.on("GetViewerAccount", login_viewer());
        let cli = cli.endpoint(&api).credentials(INLINE);
        cli.run(&["auth", "login", "--key", "lin_new"])
            .success()
            .stdout_has("Updated credentials for workspace: Acme (acme)");
        assert_eq!(
            cli.read(CREDENTIALS),
            "default = \"beta\"\nacme = \"lin_new\"\nbeta = \"key-beta\"\n"
        );
    }
}

/// Without `secret-tool` there is nowhere to store a key, however it is
/// given, so the login fails. The hint says the configured key already works
/// instead of suggesting to set one.
#[cfg(target_os = "linux")]
#[test]
fn login_without_a_keyring_says_a_configured_key_is_already_in_use() {
    let inputs: [(&str, &[&str], &[u8]); 3] = [
        ("no key", &["auth", "login"], b""),
        ("--key", &["auth", "login", "--key", "lin_new"], b""),
        ("piped key", &["auth", "login"], b"lin_new\n"),
    ];
    for (input, args, stdin) in inputs {
        for (name, key, cli) in configured_keys() {
            let api = MockLinear::start();
            let cli = cli.endpoint(&api).stdin(stdin);
            let run = cli.run(args);
            run.failure()
                .stderr_has("No system keyring found")
                .stderr_has(
                    ", so other commands already use it and there is no need to log in.\n  \
                     To store a key anyway, pass --plaintext. Install secret-tool \
                     (e.g. `apt install libsecret-tools` or `pacman -S libsecret`) \
                     to use the system keyring.\n",
                );
            assert!(
                !run.stderr.contains("set LINEAR_API_KEY"),
                "{name}, {input}: told to set a key that is set\n{run}"
            );
            assert_eq!(run.stdout, "", "{name}, {input}");
            assert!(api.requests().is_empty(), "{name}, {input}");
            assert!(!cli.path(CREDENTIALS).exists(), "{name}, {input}");
            assert_eq!(token(&cli, &[]), key, "{name}, {input}");
        }
    }
}

/// An empty `LINEAR_API_KEY` is no key at all, as for every other command.
#[cfg(target_os = "linux")]
#[test]
fn login_without_a_keyring_or_a_configured_key_says_how_to_get_either() {
    for (name, cli) in [
        ("unset", Cli::new()),
        ("empty", Cli::new().env("LINEAR_API_KEY", "")),
    ] {
        let run = cli.run(&["auth", "login", "--key", "lin_new"]);
        run.failure().stderr_has(
            "✗ Failed to login: No system keyring found\n  \
             Install secret-tool (e.g. `apt install libsecret-tools` or `pacman -S libsecret`) \
             to use the system keyring.\n  \
             Or pass --plaintext to store the key in the credentials file, \
             or set LINEAR_API_KEY instead of logging in.\n",
        );
        assert!(
            !run.stderr.contains("no need to log in"),
            "{name}: reported a configured key\n{run}"
        );
        assert!(!cli.path(CREDENTIALS).exists(), "{name}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn login_stores_a_piped_key_in_the_keyring_while_an_api_key_is_configured() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    let cli = secret_tool(Cli::new().endpoint(&api), "exit 0")
        .env("LINEAR_API_KEY", "lin_env")
        .stdin(b"lin_new\n");
    let run = cli.run(&["auth", "login"]);
    run.success()
        .stdout_has("Logged in to workspace: Acme (acme)");
    assert_eq!(run.stderr, PRECEDENCE_WARNING);
    assert_eq!(
        api.request("GetViewerAccount").header("authorization"),
        Some("lin_new")
    );
    assert_eq!(cli.read("bin/secret-tool.stdin"), "lin_new");
}

#[cfg(target_os = "linux")]
#[test]
fn migrate_without_a_keyring_says_how_to_install_one() {
    let cli = Cli::new().credentials(INLINE);
    cli.run(&["auth", "migrate"])
        .failure()
        .stderr_has("No system keyring found")
        .stderr_has("apt install libsecret-tools");
    assert_eq!(cli.read(CREDENTIALS), INLINE);
}

#[test]
fn plaintext_login_writes_inline_credentials() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    let cli = Cli::new().endpoint(&api);
    cli.run(&["auth", "login", "--key", "lin_new", "--plaintext"])
        .success()
        .stdout_has("acme");
    assert_eq!(
        api.request("GetViewerAccount").header("authorization"),
        Some("lin_new")
    );
    let file = credentials_toml(&cli);
    assert_eq!(file.get("acme").and_then(|v| v.as_str()), Some("lin_new"));
    assert_eq!(token(&cli, &[]), "lin_new");
}

#[test]
fn plaintext_login_adds_to_existing_inline_credentials() {
    let api = MockLinear::start();
    let mut viewer = login_viewer();
    viewer["viewer"]["organization"]["urlKey"] = json!("gamma");
    api.on("GetViewerAccount", viewer);
    // Declines the offer to move existing plaintext credentials to the keyring.
    let cli = Cli::new().endpoint(&api).credentials(INLINE).stdin(b"n\n");
    cli.run(&["auth", "login", "--key", "key-gamma", "--plaintext"])
        .success();
    assert_eq!(token(&cli, &["--workspace", "gamma"]), "key-gamma");
    assert_eq!(token(&cli, &["--workspace", "acme"]), "key-acme");
}

#[test]
fn rejected_login_key_is_not_saved() {
    let api = MockLinear::start();
    api.on_raw(
        "GetViewerAccount",
        401,
        r#"{"errors":[{"message":"Authentication required, not authenticated"}]}"#,
    );
    let cli = Cli::new().endpoint(&api);
    cli.run(&["auth", "login", "--key", "lin_bad", "--plaintext"])
        .auth_failure();
    assert!(!cli.path("home/.config/linear/credentials.toml").exists());
}

#[test]
fn default_switches_the_default_workspace() {
    let cli = Cli::new().credentials(INLINE);
    cli.run(&["auth", "default", "acme"])
        .success()
        .stdout_has("acme");
    assert_eq!(token(&cli, &[]), "key-acme");
    cli.run(&["auth", "default", "nope"]).usage_error();
}

#[test]
fn logout_removes_a_workspace() {
    let cli = Cli::new().credentials(INLINE);
    cli.run(&["auth", "logout", "beta", "--yes"])
        .success()
        .stdout_has("beta");
    let file = credentials_toml(&cli);
    assert!(file.get("beta").is_none());
    assert_eq!(token(&cli, &[]), "key-acme");
}

#[test]
fn logout_and_default_take_the_workspace_from_either_spelling() {
    let cli = Cli::new().credentials(INLINE);
    cli.run(&["auth", "default", "--workspace", "beta"])
        .success()
        .stdout_has("beta");
    cli.run(&["auth", "logout", "acme", "--workspace", "beta", "--yes"])
        .failure()
        .stderr_has("Two different workspaces");
    cli.run(&["auth", "logout", "--workspace", "acme", "--yes"])
        .success()
        .stdout_has("acme");
    let file = credentials_toml(&cli);
    assert!(file.get("acme").is_none());
}

#[test]
fn logout_without_yes_needs_a_terminal() {
    let cli = Cli::new().credentials(INLINE).stdin(b"y\n");
    cli.run(&["auth", "logout", "acme"])
        .usage_error()
        .stderr_has("--yes");
    assert_eq!(cli.read(CREDENTIALS), INLINE);
}

#[test]
fn list_shows_each_workspace_with_its_organization() {
    let api = MockLinear::start();
    let mut beta = login_viewer();
    beta["viewer"]["organization"]["name"] = json!("Beta Org");
    api.on("GetViewerAccount", login_viewer())
        .on("GetViewerAccount", beta);
    let run = Cli::new()
        .endpoint(&api)
        .credentials(INLINE)
        .run(&["auth", "list"]);
    run.success().stdout_has("Acme").stdout_has("Beta Org");
    let mut keys: Vec<_> = api
        .requests()
        .iter()
        .map(|request| {
            request
                .header("authorization")
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    keys.sort();
    assert_eq!(keys, ["key-acme", "key-beta"]);
}

#[test]
fn login_reads_a_piped_key() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    let cli = Cli::new().endpoint(&api).stdin(b"  lin_piped\n");
    cli.run(&["auth", "login", "--plaintext"]).success();
    assert_eq!(
        api.request("GetViewerAccount").header("authorization"),
        Some("lin_piped")
    );
    assert_eq!(token(&cli, &[]), "lin_piped");
}

#[test]
fn login_rejects_a_key_that_is_only_punctuation_before_any_request() {
    let api = MockLinear::start();
    let cli = Cli::new().endpoint(&api);
    cli.run(&["auth", "login", "--key", " \"!\" ", "--plaintext"])
        .failure()
        .stderr_has("No API key provided");
    assert!(api.requests().is_empty());
    assert!(!cli.path(CREDENTIALS).exists());
}

#[test]
fn login_reports_an_authentication_error_as_an_invalid_key() {
    let api = MockLinear::start();
    api.on_raw(
        "GetViewerAccount",
        400,
        r#"{"errors":[{"message":"Authentication required","extensions":{"code":"AUTHENTICATION_ERROR"}}]}"#,
    );
    let cli = Cli::new().endpoint(&api);
    cli.run(&["auth", "login", "--key", "lin_bad", "--plaintext"])
        .auth_failure()
        .stderr_has("Invalid API key");
    assert!(!cli.path(CREDENTIALS).exists());
}

#[test]
fn login_does_not_save_an_unexpected_viewer() {
    let api = MockLinear::start();
    let mut viewer = login_viewer();
    viewer["viewer"]["name"] = json!(null);
    api.on("GetViewerAccount", viewer);
    let cli = Cli::new().endpoint(&api);
    cli.run(&["auth", "login", "--key", "lin_new", "--plaintext"])
        .failure();
    assert!(!cli.path(CREDENTIALS).exists());
}

#[test]
fn login_into_plaintext_credentials_suggests_migrating_without_a_terminal() {
    let api = MockLinear::start();
    let mut viewer = login_viewer();
    viewer["viewer"]["organization"]["urlKey"] = json!("gamma");
    api.on("GetViewerAccount", viewer);
    // Linux checks for secret-tool before offering the keyring.
    let cli = Cli::new()
        .endpoint(&api)
        .credentials(INLINE)
        .stub_bin("secret-tool", "exit 0");
    cli.run(&["auth", "login", "--key", "key-gamma"])
        .success()
        .stdout_has("stored as plaintext to match existing format")
        .stderr_has("linear auth migrate");
    assert_eq!(
        credentials_toml(&cli).get("gamma").and_then(|v| v.as_str()),
        Some("key-gamma")
    );
}

#[test]
fn login_warns_on_stderr_when_linear_api_key_is_set() {
    for (name, cli) in [
        ("env", Cli::new().env("LINEAR_API_KEY", "lin_env")),
        (
            "dotenv",
            Cli::new()
                .env_remove("LINEAR_IGNORE_ENV_FILE")
                .file("cwd/.env", "LINEAR_API_KEY=lin_env\n"),
        ),
        (
            "config file",
            Cli::new().file("cwd/.linear.toml", "api_key = \"lin_toml\"\n"),
        ),
    ] {
        let api = MockLinear::start();
        api.on("GetViewerAccount", login_viewer());
        let run = cli
            .endpoint(&api)
            .run(&["auth", "login", "--key", "lin_new", "--plaintext"]);
        run.success();
        assert_eq!(
            run.stderr.contains("LINEAR_API_KEY is set"),
            name != "config file",
            "{name}: {run}"
        );
        assert!(!run.stdout.contains("LINEAR_API_KEY"), "{name}: {run}");
    }
}

#[test]
fn credential_commands_refuse_an_invalid_credentials_file() {
    let cli = Cli::new().credentials("workspaces = 23\n");
    for command in [
        vec!["auth", "login", "--key", "lin_new"],
        vec!["auth", "logout", "acme", "--yes"],
        vec!["auth", "migrate"],
        vec!["auth", "default", "acme"],
    ] {
        cli.run(&command)
            .failure()
            .stderr_has("invalid credentials file");
    }
    assert_eq!(cli.read(CREDENTIALS), "workspaces = 23\n");
}

#[test]
fn migrate_reports_keyring_credentials_as_done() {
    Cli::new()
        .credentials("default = \"acme\"\nworkspaces = [\"acme\"]\n")
        .run(&["auth", "migrate"])
        .success()
        .stdout_has("already using the system keyring");
}

/// A fake `secret-tool` that logs each call's action and stdin under `calls/`.
#[cfg(target_os = "linux")]
fn secret_tool(cli: Cli, on_store_or_clear: &str) -> Cli {
    cli.stub_bin(
        "secret-tool",
        &format!(
            "[ \"$#\" -eq 0 ] && exit 2\n\
             if [ \"$1\" = lookup ]; then printf 'key-%s' \"$5\"; exit 0; fi\n\
             if [ \"$1\" = store ]; then cat > \"$0.stdin\"; fi\n\
             {on_store_or_clear}"
        ),
    )
}

#[cfg(target_os = "linux")]
#[test]
fn login_stores_the_key_with_secret_tool() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    let cli = secret_tool(Cli::new().endpoint(&api), "exit 0");
    cli.run(&["auth", "login", "--key", "lin_new"])
        .success()
        .stdout_has("Logged in to workspace: Acme (acme)");
    assert_eq!(
        cli.read(CREDENTIALS),
        "default = \"acme\"\nworkspaces = [\"acme\"]\n"
    );
    assert_eq!(cli.read("bin/secret-tool.stdin"), "lin_new");
    assert_eq!(cli.calls("secret-tool")[1][0], "store");
}

#[cfg(target_os = "linux")]
#[test]
fn a_keyring_failure_is_not_reported_as_an_invalid_key() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    let cli = secret_tool(
        Cli::new().endpoint(&api),
        "echo 'error 401 from the secret service' >&2; exit 3",
    );
    let run = cli.run(&["auth", "login", "--key", "lin_new"]);
    run.failure()
        .stderr_has("Failed to store API key in system keyring for workspace \"acme\"")
        .stderr_has("secret-tool store failed (exit 3)");
    assert!(!run.stderr.contains("Invalid API key"), "{run}");
    assert!(!cli.path(CREDENTIALS).exists());
}

#[cfg(target_os = "linux")]
#[test]
fn logout_deletes_the_keyring_entry_first() {
    let keyring = "default = \"acme\"\nworkspaces = [\"acme\", \"beta\"]\n";
    let cli = secret_tool(Cli::new().credentials(keyring), "exit 4");
    cli.run(&["auth", "logout", "beta", "--yes"])
        .failure()
        .stderr_has("secret-tool clear failed (exit 4)");
    assert_eq!(cli.read(CREDENTIALS), keyring);
    let cli = secret_tool(Cli::new().credentials(keyring), "exit 0");
    cli.run(&["auth", "logout", "beta", "--yes"]).success();
    assert_eq!(
        cli.read(CREDENTIALS),
        "default = \"acme\"\nworkspaces = [\"acme\"]\n"
    );
    assert_eq!(
        cli.calls("secret-tool"),
        [vec!["clear", "service", "linear-cli", "account", "beta"]]
    );
}

#[test]
fn a_configured_workspace_without_credentials_never_falls_back_to_the_default() {
    let cli = Cli::new()
        .credentials(INLINE)
        .file("cwd/.linear.toml", "workspace = \"ghost\"\n");
    let run = cli.run(&["auth", "token"]);
    run.auth_failure()
        .stderr_has("Workspace \"ghost\" (workspace set in project config")
        .stderr_has("not found in credentials");
    assert!(!run.stdout.contains("key-beta"), "{run}");
    let run = Cli::new()
        .credentials(INLINE)
        .env("LINEAR_WORKSPACE", "ghost")
        .run(&["auth", "token"]);
    run.auth_failure()
        .stderr_has("(workspace set in process environment)");
}

#[test]
fn a_dotenv_api_key_conflict_names_the_file() {
    Cli::new()
        .credentials(INLINE)
        .file("cwd/.env", "LINEAR_API_KEY=lin_env\n")
        .env_remove("LINEAR_IGNORE_ENV_FILE")
        .run(&["auth", "token", "--workspace", "acme"])
        .usage_error()
        .stderr_has("Cannot use --workspace while LINEAR_API_KEY is set in ")
        .stderr_has(".env");
}

#[test]
fn urls_are_checked_against_the_workspace_of_the_credential_in_use() {
    // An API key from the environment belongs to no stored workspace, so the
    // stored default does not decide which URLs are foreign.
    let api = MockLinear::start();
    api.on(
        "ResolveInitiativeBySlug",
        json!({ "initiatives": { "nodes": [] } }),
    );
    let url = "https://linear.app/acme/initiative/roadmap-1a2b3c4d5e6f";
    let run = Cli::for_api(&api)
        .credentials("default = \"other\"\nother = \"key-other\"\n")
        .run(&["initiative", "view", url]);
    assert!(!run.stderr.contains("That URL is for"), "{run}");
    // The default workspace's stored key is in use: its URLs are local.
    Cli::new()
        .credentials("default = \"other\"\nother = \"key-other\"\n")
        .run(&["initiative", "view", url])
        .failure()
        .stderr_has("That URL is for the \"acme\" workspace, but this is the \"other\" workspace.");
}

/// `acme`'s API key, and `beta`'s OAuth login as a plaintext table.
const INLINE_OAUTH: &str = "default = \"beta\"\nacme = \"key-acme\"\n\n[beta]\n\
     client_id = \"client-1\"\nlogin_id = \"0123456789abcdef0123456789abcdef\"\naccess_token = \"lin_oauth_b\"\n\
     refresh_token = \"lin_oauth_b-refresh\"\nexpires_at = \"2030-01-01T00:00:00Z\"\n\
     scope = [\"read\", \"write\"]\n";

#[test]
fn an_api_key_login_replaces_a_plaintext_oauth_login() {
    let api = MockLinear::start();
    let mut beta = login_viewer();
    beta["viewer"]["organization"]["urlKey"] = json!("beta");
    api.on("GetViewerAccount", beta);
    // The replaced login is revoked at Linear: both of its tokens.
    for _ in 0..2 {
        api.on_http("POST", "/oauth/revoke", 200, b"{}");
    }
    let cli = Cli::new().endpoint(&api).credentials(INLINE_OAUTH);
    let run = cli.run(&["auth", "login", "--key", "key-beta"]);
    run.success()
        .stdout_has("Updated credentials for workspace: Acme (beta)");
    assert!(!run.stderr.contains("Warning"), "{run}");
    assert_eq!(cli.read(CREDENTIALS), INLINE);
    let revoked: Vec<Vec<u8>> = api
        .requests()
        .into_iter()
        .filter(|request| request.path == "/oauth/revoke")
        .map(|request| request.body)
        .collect();
    assert_eq!(
        revoked,
        [
            b"token=lin_oauth_b&token_type_hint=access_token".to_vec(),
            b"token=lin_oauth_b-refresh&token_type_hint=refresh_token".to_vec()
        ]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn an_unreadable_oauth_login_is_a_warning_naming_the_workspace() {
    let cli = secret_tool(
        Cli::new().credentials("default = \"acme\"\nworkspaces = [\"acme\"]\noauth = [\"acme\"]\n"),
        "exit 0",
    );
    cli.run(&["auth", "token"])
        .auth_failure()
        .stderr_has(
            "Warning: The stored OAuth login for workspace \"acme\" is unreadable. \
             Run `linear auth login` to log in again.",
        )
        .stderr_has("No usable login for workspace \"acme\"");
    assert_eq!(
        cli.calls("secret-tool"),
        [vec![
            "lookup",
            "service",
            "linear-cli-oauth",
            "account",
            "acme"
        ]]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_plaintext_login_never_copies_an_oauth_login_out_of_the_keyring() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    let keyring = "default = \"acme\"\nworkspaces = [\"acme\", \"beta\"]\noauth = [\"beta\"]\n";
    let cli = secret_tool(Cli::new().endpoint(&api).credentials(keyring), "exit 0");
    cli.run(&["auth", "login", "--key", "lin_new", "--plaintext"])
        .usage_error()
        .stderr_has("Would write the OAuth login for \"beta\" to a plaintext file")
        .stderr_has("Log out of \"beta\" first, or log in without --plaintext.");
    assert_eq!(cli.read(CREDENTIALS), keyring);
    assert!(
        cli.calls("secret-tool")
            .iter()
            .all(|call| call.first().map(String::as_str) != Some("store")),
        "{:?}",
        cli.calls("secret-tool")
    );
}

#[test]
fn credential_changes_leave_a_lock_file_beside_the_credentials() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    let cli = Cli::new().endpoint(&api);
    cli.run(&["auth", "login", "--key", "lin_new", "--plaintext"])
        .success();
    assert_eq!(
        cli.read(CREDENTIALS),
        "default = \"acme\"\nacme = \"lin_new\"\n"
    );
    assert!(cli.path(&format!("{CREDENTIALS}.lock")).is_file());
}
