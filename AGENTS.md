## basics

- this is a rust cli. the toolchain is pinned in `rust-toolchain.toml`. `mise.toml` pins the `dist` release tool; run `mise trust` once in a fresh checkout (until then mise refuses to load this directory, including its cargo shims)
- `crates/linear-cli` is the cli (the `linear` binary plus a library the tests and examples use); `crates/linear-schema` holds the cynic types generated from `graphql/schema.graphql`, linear's graphql schema
- `xtask/` holds repository maintenance commands, run with `cargo xtask <task>` (an alias in `.cargo/config.toml`). it is not part of the release
- format with `cargo fmt --all`, then before finishing a change run `just check`, which runs:
  - `cargo fmt --all --check`
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`
  - `cargo test --locked --workspace`
- run the cli from source with `just dev <args>` (`cargo run -- <args>`)
- `just sync-schema` refreshes `graphql/schema.graphql` from linear's api
- `docs/hook.schema.json` is `linear hook schema`, derived from the types in `src/hook/protocol.rs` and the mutation inputs they hold. after changing one, run `just hook-schema`; a test fails while the file is stale
- `crates/linear-cli/src/templates/defaults.toml` owns the agent guide prose and recipes. its command list, exit statuses and markdown rules come from the cli, and a test parses every example in the rendered builtin guide. after changing commands or flags, fix any recipe or note in it that is now wrong, and keep `--help` text complete: the guide sends agents to help for everything else. preview without local preferences with `just dev skill show --builtin`
- `skills/linear-cli/SKILL.md` is the stub that `linear skill setup` installs and skills.sh distributes. it is compiled into the binary and recognized by its exact bytes. if you change it after a release has shipped it, keep the released text in a file beside `src/commands/skill/plan.rs` and add it to `Stubs::SHIPPED.previous` there, or every installed copy turns from an update into a conflict
- `crates/linear-cli/src/commands/skill/hooks.rs` identifies installed startup hooks by their exact command and definition. keep shipped command forms working; if a released definition changes, recognize and migrate its previous form instead of treating it as a user edit or adding a second hook
- release builds generate `THIRD_PARTY_LICENSES.md` (gitignored) with `cargo xtask licenses` and ship it in every archive. it reproduces the license files of every crate in `Cargo.lock`; a crate whose package ships no license file needs its upstream text added to `licenses/supplemental/` and recorded in `sources.json` there, or the command (and CI, which runs it) fails
- `.github/workflows/actions.lock` pins every action the workflows use to a commit, and a workflow that disagrees with it does not start. after changing a `uses:` line, run `just actions-lock` (needs `gh extension install github/gh-actions-lock`) and commit the result with the workflow. never edit it by hand
- add an entry under `## [Unreleased]` in `CHANGELOG.md` for user-facing changes
- ask before adding a new dependency
- release stable and alpha builds with the process in CONTRIBUTING.md: add matching dated changelog notes, use `just prepare-release <version>` to verify svbump and cargo-dist, then `just tag <version>` to check and publish only that tag

## layout of `crates/linear-cli/src`

- `src/cli/`: clap definitions of every command, flag and help text
- `src/commands/`: one module per command group, doing the work for a parsed command
- `src/graphql/operations/`: cynic queries and mutations, one module per entity. the field order of a selection is the order of its `--json` output
- `src/refs/`: resolving user input (issue ids, team keys, names, urls) to linear ids
- `src/config/` and `src/auth/`: `.linear.toml`, `.env`, `LINEAR_*` env vars, credentials and keyring storage
- `src/platform/`: terminal, pager, editor, prompts, browser and other process integrations

## coding

- strict inputs: parse flags into types with clap (`ValueEnum`, typed value parsers) and reject invalid values before any request is sent
- exhaustive matching; no `as` casts, `unwrap`, `panic!` or slice indexing in production code (enforced by clippy in `lib.rs`). `expect("why")` is fine for real invariants
- for `--json` output, keep linear's graphql field names. lists are a json array of entities, views are a single object, and nested connections are plain arrays

## error handling

- never fail silently. if something goes wrong or a lookup fails, return an `Error` (`src/error.rs`) with a helpful message
- when user-provided input (flags, args) doesn't match expected values, error immediately with guidance on how to fix it, using `with_hint` for the suggestion
- avoid falling back to defaults when explicit user input is invalid; explicit input should either work or error
- add context with `.context("Failed to <action>")`. errors print to stderr with a ✗ prefix; causes are only shown with `LINEAR_DEBUG=1`
- stdout carries only a command's result (data, or the `✓` line and URL). prompts, the spinner, warnings and progress lines ("Creating issue in ENG", "Opening … in web browser") go to stderr with `ctx.eprint`

## cli flags

- never use the same short flag (e.g. `-w`) on both a global option and a command-level option
- before adding a short flag, grep `src/cli/` for that letter to ensure it's not already in use at a conflicting scope

## tests

- `crates/linear-cli/tests/cli/` (unix only; windows CI runs the unit tests) runs the built `linear` binary against a mock linear api (`support::MockLinear`) with a cleared environment, `NO_COLOR=1` and a sandboxed home directory (`support::Cli`). prefer these tests for command behavior; there is one module per command group
- unit tests live next to the code in `tests.rs` submodules
- new features should get tests
