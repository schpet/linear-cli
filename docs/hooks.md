# Pre-write hooks

A pre-write hook is a program you write that `linear` runs before it sends a write to Linear: it can refuse the write or, where the write sends Markdown, such as a comment's body or a document's content, rewrite that text.

## Why use them

- Team conventions hold before bad data lands: a missing estimate or a wrong label is caught on the command line, not in triage a week later.
- People, scripts and AI agents follow the same rules, since every command that writes to Linear runs the hooks, however it was called.
- A refusal says how to fix the call. The hook's message is shown with the error, so an agent that has never seen your rules can read it and retry with the right flags.
- You can preview a write: `--dry-run` runs the hooks and prints exactly what would be sent, without sending it.
- Any language works. A hook is a program that reads JSON on stdin and exits 0 or 2, and a JSON Schema describes what it reads.
- Hooks can be shared. Those declared in a repository's `.linear.toml` apply to everyone who works in it, once each person approves them with `linear hook trust`.

Hooks are guardrails on your machine, not enforcement: the web app, other clients, `linear api` and anyone without the hook skip them, and a change made in Linear meanwhile can make a passing check stale. They are unrelated to the `SessionStart` hook that `linear skill setup` installs in an agent.

## What you can do with them

- Require a priority, an estimate and a type label on new issues in one team ([quick start](#quick-start)).
- Credit AI-written comments, issues, documents and status updates with a footer naming the agent and its session ([example](#example-credit-ai-written-text)).
- Mask secrets such as API tokens in a comment before it is posted, or refuse the comment.
- Keep agents out of a team, or stop them deleting anything: refuse those writes when an agent's session variable, such as `CLAUDE_CODE_SESSION_ID`, is set.
- Enforce a title convention, such as an `area: summary` prefix or a length limit.

## Quick start

This check refuses a new issue in one team unless it has a priority, an estimate and one of three type labels. It is a [Deno](https://deno.com) script that validates its input with [zod](https://zod.dev), imported straight from npm, so there is nothing to install besides Deno.

1. Give the hook its own directory, with the protocol's [schema](#schema-and-compatibility) beside it:

   ```sh
   mkdir -p .linear/hooks/eng-intake
   linear hook schema > .linear/hooks/eng-intake/hook.schema.json
   ```

2. Save this as `.linear/hooks/eng-intake/run`, and make it executable with `chmod +x .linear/hooks/eng-intake/run`:

   ```ts
   #!/usr/bin/env -S deno run --quiet
   import { z } from "npm:zod@^4";
   import imported from "./hook.schema.json" with { type: "json" };

   // Your team's ID and labels: `linear team list --json`, `linear label list --team ENG --json`.
   const TEAM = "5d6f3a92-1c4e-4b8a-9f07-2e8d1b6c4a10";
   const TYPES = new Map([
     ["a1f4c2e8-3b6d-4f19-8e2a-7c5d9b0e6f31", "Bug"],
     ["b7e2d915-6a4c-4c83-a1f0-3d8e5b2c9a47", "Feature"],
     ["c3a9e6f0-8d2b-4e57-b6c1-9f4a7d3e2b58", "Chore"],
   ]);

   // The round trip drops the literal types TypeScript infers for a JSON import.
   const Protocol = z.fromJSONSchema(JSON.parse(JSON.stringify(imported))); // experimental in zod
   // The fields this check reads.
   const Envelope = Protocol.pipe(z.object({
     op: z.literal("issue.create"),
     input: z.object({
       teamId: z.string(),
       priority: z.number().nullable().optional(),
       estimate: z.number().nullable().optional(),
       labelIds: z.array(z.string()).optional(),
     }),
   }));

   const { input } = Envelope.parse(JSON.parse(await new Response(Deno.stdin.readable).text()));
   if (input.teamId !== TEAM) Deno.exit(0); // another team: accept

   const problems: string[] = [];
   if (![1, 2, 3, 4].includes(input.priority ?? 0)) {
     problems.push("set a priority with --priority: urgent, high, medium or low");
   }
   if (input.estimate == null) problems.push("set an estimate with --estimate <points>");
   if (!input.labelIds?.some((id) => TYPES.has(id))) {
     problems.push(`add a type label with --label: ${[...TYPES.values()].join(", ")}`);
   }
   if (problems.length > 0) {
     console.error(problems.join("\n"));
     Deno.exit(2); // refuse
   }
   ```

   Replace the IDs with your own team's and labels' `id` values. A zero estimate counts as set. The envelope is checked against the schema first, so an unexpected shape fails the hook instead of letting the write through. The first run downloads zod and caches it.

3. Declare the hook in `.linear.toml`:

   ```toml
   [hooks.eng-intake]
   on = ["issue.create"]
   check = ".linear/hooks/eng-intake/run"
   ```

4. Approve it. Hooks from a project config only run once you trust them:

   ```sh
   linear hook trust eng-intake
   ```

5. Try it without creating anything:

   ```console
   $ linear issue create --team ENG --title "Crash on save" --dry-run
   Creating issue in ENG
   ✗ Failed to create issue: hook eng-intake refused the write
   eng-intake: set a priority with --priority: urgent, high, medium or low
   eng-intake: set an estimate with --estimate <points>
   eng-intake: add a type label with --label: Bug, Feature, Chore
   ```

   The command exits with status 6. Add `--priority high --estimate 2 --label Bug` and the dry run prints the issue it would create instead. Drop `--dry-run` to create it.

The hook sees only the fields the command sets. A template or a default that Linear applies on its side is not in the input, so a team that relies on one should pass these fields as flags, or loosen the check.

## Configuration

Hooks are declared in the global config (`$XDG_CONFIG_HOME/linear/linear.toml`, by default `~/.config/linear/linear.toml`) or the project config (`.linear.toml`):

```toml
# .linear.toml, shared with the team
[hooks.eng-intake]
on = ["issue.create"]
check = ".linear/hooks/eng-intake/run"

# ~/.config/linear/linear.toml, personal
[hooks.credit]
on = ["comment.create", "issue.create"]
rewrite = "~/.config/linear/hooks/credit/run"
```

- The table name is the hook's ID: ASCII letters, digits, `-` and `_`. It appears in messages, trust records and `--skip-hook`. The same ID can't be used in both files.
- `on` lists one or more [operations](#operations), without repeats.
- Exactly one of `check` or `rewrite` names the program. A rewrite can only be on operations that [send Markdown](#operations); every operation can be checked.
- A path starting with `~/` is relative to your home directory; any other relative path is relative to the directory of the config file that declares it. The program must be in a directory of its own, not the config file's directory, because everything in that directory is part of its [trust](#trust) digest.
- The program runs directly, with no shell and no `PATH` lookup, so it needs to be executable and start with a `#!` line.
- `--config-file` and `--config` overlays cannot define hooks.

### Mistakes in the configuration

A broken hook stops only the writes it would have run on:

- An operation in `on` that this version of `linear` doesn't run is ignored, so a config written for a newer version still works. A hook whose operations are all unknown is ignored.
- Any other mistake in a hook, such as an unknown key, both or neither of `check` and `rewrite`, a rewrite on an operation that can only be checked, or a program in the config file's directory, stops the writes of that hook's operations with an error naming the file and the hook. Reads and other commands keep working, and `--skip-hook <ID>` lets a write through while you fix it.
- When `[hooks]` isn't a table, or a hook's `on` is missing, empty or not a list of strings, the affected operations are unknown, so every write stops.
- The same ID in both the global and the project config stops the writes of both hooks' operations, and neither hook runs. Rename one.
- A TOML syntax error is an error for every command, as it is anywhere in a config file.

`linear config check` lists every problem and exits with status 1. `linear hook trust <ID>` fails on a problem with that hook and warns about the others. `linear skill show` marks a broken hook unavailable. All three note operations that are ignored.

## Operations

Every write `linear` sends to your workspace's data is one operation, and runs the hooks on it. Only `linear api` sends its own requests, without hooks. `config`, `skill` and `template` change only local files, and `auth` manages your login, including revoking an OAuth login at Linear on `auth logout`; none of them runs hooks.

An operation is named `<thing>.<change>`, after the command's noun for what changes. A command that sends several writes proposes each one, and a hook only receives those in its `on`. Where a write sends Markdown, a rewrite can replace that one field; every other operation can only be checked.

| operation | commands | a rewrite replaces |
| --- | --- | --- |
| `issue.create` | `issue create`, including `-i` and `--start` | `description` |
| `issue.update` | `issue update`; `issue start`, `issue complete`, `issue cancel`, `issue git start` and `issue jj start` when they change the issue's state; `team delete --move-issues`, once per issue moved | `description` |
| `issue.archive`, `issue.unarchive`, `issue.delete` | `issue archive`, `issue unarchive`, `issue delete`, once per issue | |
| `comment.create` | `issue comment add`, `project comment add`, `initiative comment add` and `document comment add`, including `--reply-to`; `issue attach --comment` | `body` |
| `comment.update` | `issue comment update` | `body` |
| `comment.delete`, `comment.resolve`, `comment.unresolve` | `issue comment delete`, `issue comment resolve`, `issue comment unresolve` | |
| `issue-relation.create`, `issue-relation.delete` | `issue relation add`, `issue relation delete` | |
| `attachment.create` | `issue attach` | |
| `attachment.link` | `issue link` | |
| `file.upload` | every file uploaded: `issue attach`, `issue comment add --attach` | |
| `document.create`, `document.update` | `document create`, `document update` | `content` |
| `document.delete` | `document delete`, once per document | |
| `project.create`, `project.update` | `project create`, `project update` | `content` |
| `project.delete` | `project delete` | |
| `project-update.create`, `project-update.update` | `project-update create`, `project-update update` | `body` |
| `milestone.create`, `milestone.update` | `milestone create`, `milestone update` | `description` |
| `milestone.delete` | `milestone delete` | |
| `initiative.create`, `initiative.update`, `initiative.archive`, `initiative.unarchive`, `initiative.delete` | the `initiative` commands of the same names, once per initiative | |
| `initiative-project.create`, `initiative-project.delete` | `initiative add-project`, `initiative remove-project`; `project create --initiative` and `project update`, once per link added or removed | |
| `initiative-update.create`, `initiative-update.update` | `initiative-update create`, `initiative-update update` | `body` |
| `label.create`, `label.delete` | `label create`, `label delete` | |
| `team.create`, `team.delete` | `team create`, `team delete` | |

- A field a rewrite replaces is the one Linear documents as Markdown. A project's, initiative's, label's or team's `description` is a plain summary, not Markdown, so it can't be rewritten; check it instead.
- A command proposes only the writes it will send. When it leaves something as it is, for example `issue start` on an issue that is already started, `initiative archive` on an archived initiative, or `project update` with the initiatives a project already has, there is no write, so no hook runs and none needs to be trusted; with `--dry-run` the command prints nothing on stdout and says so on stderr when it proposes nothing.
- `issue git start` and `issue jj start` run the hooks before they create or check out the branch or change, so a refusal leaves your repository as it was.
- `issue attach --comment` adds the comment with the attachment, in one write to Linear, so it is proposed twice: as the `comment.create` every comment is, which a comment rewrite can change, then as the `attachment.create` that carries it, as `commentBody`. The comment is sent once.

## Protocol

The program gets one JSON object on stdin, the write the command proposes:

```json
{
  "v": 1,
  "op": "issue.update",
  "workspace": "acme",
  "id": "ENG-123",
  "input": { "estimate": 3, "addedLabelIds": ["a1f4c2e8-3b6d-4f19-8e2a-7c5d9b0e6f31"] }
}
```

| field | meaning |
| --- | --- |
| `v` | The protocol version, `1`. |
| `op` | One of the [operations](#operations). A hook only receives the operations in its `on`. |
| `workspace` | The workspace the command logs in with, or `null` when it uses an API key directly (`LINEAR_API_KEY` or `api_key`). Pass it on as `--workspace` when the program calls `linear` itself. |
| `id` | The thing the write changes, when it already exists: present on every `.update`, `.delete`, `.archive`, `.unarchive`, `.resolve` and `.unresolve`, absent on a `.create`, `attachment.link` and `file.upload`. |
| `input` | The fields of the write, with the names of Linear's input for it, such as `IssueUpdateInput` or `DocumentCreateInput`. `{}` when the write sends nothing but `id`. |

IDs come in two forms:

- **Issue identifiers** such as `ENG-123`: the `id` of an `issue.*` operation, and a comment's `input.issueId`. They are normalized, so `eng-123` and an issue URL both arrive as `ENG-123`.
- **UUIDs**, for everything else, even when you named it by key, slug or name on the command line: the `id` of every other operation, and references in `input` such as `teamId`, `assigneeId`, `stateId`, `projectId`, `initiativeId`, `labelIds` or `leadId`. On a comment, `projectId`, `initiativeId` and `documentContentId` (the document's content, not the document) are UUIDs, `parentId` is the top-level comment a reply is on, and `id` is the new comment's own ID when `--id` sets it. `comment.resolve` and `comment.unresolve` have the thread's top-level comment as `id`.

Omitted and `null` mean different things:

- In an update, an omitted field is left as it is, and `null` clears it (`--clear-estimate`, `--unassign`). `labelIds` replaces the issue's labels; `addedLabelIds` and `removedLabelIds` change them.
- In a create, an omitted field is one the command doesn't set, which Linear may fill from a template or a default. An issue's `labelIds` is always present, `[]` when there are none.
- A comment has exactly one target: `issueId`, `projectId`, `initiativeId` or `documentContentId`. A reply also has `parentId`.

`input` is what the command proposes before Linear applies templates or defaults, and before any file is uploaded. A `file.upload` has the file's `filename`, `contentType`, `size` in bytes and `makePublic`, never its contents. An `attachment.create` for an uploaded file can't know the file's URL yet: in place of `url` it has `urlFromUpload`, the same fields as the `file.upload` whose URL it will get.

`linear hook schema` describes every operation's `input`.

### Results

The program's exit status decides the outcome:

| exit status | outcome |
| --- | --- |
| `0` | accept. A check must print nothing. A rewrite prints nothing to leave the write as it is, or the text it replaces. Stderr is discarded. |
| `2` | refuse. Stderr is shown, and the command exits with status 6. |
| anything else, a signal, or a timeout | failure. The command exits with status 1. |

A hook may write at most 1 MiB to stdout and 1 MiB to stderr. Past either limit it fails, and the command exits with status 1, whatever the hook's exit status.

0 and 2 are the only outcomes, and that won't change: every other exit status is a failure, now and in later versions. New kinds of results, if any, will come as JSON on stdout.

A rewrite that changes the write prints one JSON object naming only the text it replaces, under its name in `input`, the field the [operations table](#operations) gives:

```json
{"body": "Fixed in #42.\n\n---\n_Written with Claude Opus 5.5._"}
```

- The text must be a non-blank string. Any other key, a repeated key, `null`, more than one value, or output that is only whitespace is a failure. A trailing newline is fine.
- A rewrite can't change anything else: not what a comment is on, nor an issue's title, team, labels or template.
- A rewrite replaces only text the write sends. An update that leaves the text as it is, such as `issue update --priority 1` or a status update edit that changes only its health, doesn't send it, and a new issue without a description gets one from the team's template once Linear receives it. A rewrite that prints text when its field is absent from `input` fails, so print nothing then.
- The new text is normalized the way `--body-file` and `--description-file` input is: every leading byte order mark is removed, and trailing whitespace is trimmed.

The program runs in the current directory with your environment as `linear` received it. Values from a `.env` file and stored credentials are not passed on. It has 30 seconds to finish before it is killed, and a background process still holding its stdout open is a failure. Use `$(dirname "$0")` to find files next to it.

### Schema and compatibility

`linear hook schema` prints a JSON Schema (draft 2020-12) for the protocol. It needs no login, config or network. Its root describes what a hook reads on stdin, one branch per operation, and each branch's description names the definition of what a rewrite of it prints, `#/$defs/<Thing><Change>Rewrite` such as `#/$defs/DocumentUpdateRewrite`, or says it can only be checked. A rewrite of `comment.create` prints `#/$defs/CommentRewrite`. Save it beside the hook:

```sh
linear hook schema > hook.schema.json
```

Releases starting with the first one that has the command also publish it at `https://raw.githubusercontent.com/schpet/linear-cli/v<version>/docs/hook.schema.json`.

- The stdin schema is open: no object in it forbids extra keys, so a hook that validates its input keeps working when `linear` adds one. What a rewrite prints is closed: each definition has its one key, such as `body` for `CommentRewrite`.
- Within `v: 1`, changes are only additive: new keys, new operations and new optional fields. A field keeps its meaning, and a flag keeps filling the same field.
- A change that could break a hook would be a version 2, and a hook only gets it by asking for it in its config. A hook that doesn't ask keeps getting version 1.
- The schema describes each field's shape, not which combinations a command sends: the schema lets `labelIds` be absent from an `issue.create`, though `issue create` always sends it.
- Kept in the hook's directory, the schema file is part of the trust digest.

The examples here validate stdin with zod's `z.fromJSONSchema`, which zod marks experimental. If it gives you trouble, ajv's draft 2020-12 build (`import { Ajv2020 } from "npm:ajv@8/dist/2020.js"`) reads the same file: after `const ajv = new Ajv2020().addSchema(schema, "hook")`, `ajv.getSchema("hook")` validates stdin and `ajv.getSchema("hook#/$defs/CommentRewrite")` a rewrite.

## Order

A command first checks `--skip-hook`, and that every hook on the writes it is sure to send is configured correctly and trusted, before it looks anything up, opens the editor or the `-i` wizard, or asks for confirmation, so an untrusted hook fails before you type anything. A write the command may find it doesn't need, such as the state change of `issue start`, has its hooks checked once it is proposed. Files to upload are checked before any hook runs, too: a file that is missing, over 100 MiB, or not an image with `--public` fails a dry run as it would the real one. Then:

1. Skipped hooks are noted on stderr.
2. The command proposes every write it will send, in the order it will send them: files before the comment or attachment that links them, an issue's moves before its team's deletion, a project before its initiative links, and several issues, documents or initiatives in the order given. For each write in turn:
   1. Rewrites run in ID order. Each gets the input as the previous one left it. A refusal stops here.
   2. Checks run in ID order against the final input, which is exactly what will be sent. All of them run, even after one fails, and their refusals are reported together. If any check failed, the command exits with status 1, and the error lists the refusals after the failures; otherwise refusals exit with status 6.
3. With `--dry-run`, the final envelopes are printed and the command stops.
4. Files are uploaded, `issue git start` and `issue jj start` prepare the branch or change, and the writes are sent.

Nothing is uploaded, sent or changed in your repository after a refusal or a failure, even when it is the last of several writes: deleting ten issues sends nothing when a hook refuses the tenth. Once the writes are sent, a network error partway through is reported as each command reports it otherwise, naming what was sent. A refusal names the hooks and prefixes each line of their stderr with the ID (control characters are removed):

```text
✗ Failed to create issue: hook eng-intake refused the write
eng-intake: set an estimate with --estimate <points>
```

### Getting your text back

When you typed a comment, a comment edit, a status update or a document's text in the editor (`document create`, `document update --edit`), or a description in the `issue create -i` wizard, and a hook refuses or fails, nothing you typed is lost, even on a dry run. The text, as you wrote it before any rewrite, is saved to a private file in your temporary directory, and the error says how to try again without retyping it: pass `--body-file <path>` for a comment or a status update, `--content-file <path>` for a document, or run `linear issue create` without `-i`, passing `--title`, `--team` and the other fields as flags with `--description-file <path>`. On Windows the file gets the temporary directory's permissions rather than being private to you.

## Trust

Hooks in the global config are trusted: you wrote that file. Hooks in a project config run only after you approve them:

```sh
linear hook trust eng-intake
```

It shows where the hook is defined, its operations, its program, the files it covers and their digest, then asks Approve or Decline. Esc cancels and records nothing. It needs a terminal and has no `--yes`: an agent should ask you to run it.

- The digest covers the hook's definition and every file in the program's directory and below it: each file's relative path, whether it is executable, and its contents. Changing any of them means approving again. That's why each hook needs its own directory, and a program in the config file's directory is rejected. Symlinks and special files are errors, as are more than 1,000 files or 8 MiB.
- Decisions are kept in `hook-trust/` in your linear config directory, never in the checkout, per checkout, config file, ID and digest. Another clone of the same repository asks again.
- A new or changed hook stops every command it applies to, with exit status 1 and a hint to ask you to run `linear hook trust <ID>`.
- A declined hook is skipped, with a note on stderr each time.
- `linear skill show` lists the configured hooks with their operations and trust state.

The files are hashed just before the program runs. A file changed between the hash and the run, for example by a branch switch in the middle of a command, is not detected. Anything the program uses from outside its directory (tools on `PATH`, `node_modules` elsewhere, the network) is not covered.

## Skipping and previewing

Every command that writes to Linear takes two flags:

- `--skip-hook <ID>` skips one hook for this command, with a note on stderr. Repeat it to skip several. It also skips a hook whose definition is broken, while you fix it. An ID that is not configured or does not apply to any write the command can send is a usage error (exit status 2), even when no hooks are configured. A skipped project hook does not need to be trusted.
- `--dry-run` runs the hooks and prints each write as it would be sent, an envelope in JSON on stdout, then stops. A command that sends one write prints one object; one that sends several prints one object per write, in the order it would send them, which `jq` reads as a stream (`jq -c 'select(.op == "issue.delete") | .id'`). Nothing is uploaded, sent to Linear or changed in your repository, and nothing asks for confirmation (prompts for missing input still do), though the hooks themselves do run. A command with nothing to send prints nothing on stdout and says why on stderr. When some items of a bulk command can't be found or looked up, the dry run prints the envelopes of the others, then fails with the exit status the real run would. It works with no hooks configured, to show what a command would send, but it still needs a login, since the envelope names the workspace.

## Attachments

A file is uploaded in two steps, and only after every hook on the command passed: `linear` asks Linear where to put it, which is the `file.upload` write the hooks see, then sends the file there. Hooks see the file's name, type, size and whether it is public, not its contents. Before the hooks run, `linear` reads the file and keeps a SHA-256 digest of its contents (not part of the envelope); the bytes it uploads must have that digest. A file that changes after its hooks ran, even to contents of the same size, is not uploaded and the command fails, naming any files it already uploaded before it, which nothing links to.

`issue comment add --attach` proposes a `file.upload` for each file, then the comment, as its text alone; once all pass, it uploads the files and adds a Markdown link for each to the approved text: after a blank line, one per line. A file name is escaped and its URL encoded, so each file adds exactly one link. A comment with only attachments reaches the hooks with an empty body. `--dry-run` prints the text without the links.

## Passing data from the caller

A hook sees only the write and its environment, which is the one `linear` was run with. That already says a lot: coding agents export their session IDs, which the [credit example](#example-credit-ai-written-text) uses to name the agent. When a hook needs something else, have the caller set a variable on the command, and refuse with a message that names it when it's missing; an agent reads the message and retries with the variable set. A variable set only in a `.env` file does not reach the program.

## Example: credit AI-written text

This global rewrite adds a footer naming the agent that wrote a comment, an issue, a document or a status update, and its session, such as ``_Written with Claude Code, session `3f2a9c1e-…`._``, so a reader can find the transcript later. Coding agents export their session ID to every command they run, and a hook gets `linear`'s environment, so the hook needs nothing from the caller: Claude Code sets `CLAUDE_CODE_SESSION_ID`, Codex `CODEX_THREAD_ID`, and pi `PI_SESSION_ID` and `PI_MODEL`. An agent started by another inherits the outer one's variables, so the hook checks Codex and pi, which are usually the inner ones, before Claude Code. With none of them set, a person wrote it, and the hook prints nothing. It never refuses.

```toml
# ~/.config/linear/linear.toml
[hooks.credit]
on = ["comment.create", "issue.create", "document.create", "project-update.create", "initiative-update.create"]
rewrite = "~/.config/linear/hooks/credit/run"
```

Because it runs on every command that writes one of them, it works the same for every agent. It reads `op` to find the field to credit, checks its input against the schema, and checks its output against that operation's definition. A new issue without a description keeps the team's template, uncredited. It credits new text only: an edit keeps the footer the text already has.

```ts
#!/usr/bin/env -S deno run --quiet --allow-env=CODEX_THREAD_ID,PI_SESSION_ID,PI_MODEL,CLAUDE_CODE_SESSION_ID
// ~/.config/linear/hooks/credit/run, with hook.schema.json beside it
import { z } from "npm:zod@^4";
import imported from "./hook.schema.json" with { type: "json" };

// The round trip drops the literal types TypeScript infers for a JSON import.
const schema = JSON.parse(JSON.stringify(imported));
const Protocol = z.fromJSONSchema(schema); // experimental in zod
const output = (name: string) => z.fromJSONSchema({ $defs: schema.$defs, $ref: `#/$defs/${name}` });
// Each operation in `on`: the field it sends its Markdown in, and what a rewrite prints.
const FIELDS: Record<string, [string, string]> = {
  "comment.create": ["body", "CommentRewrite"],
  "issue.create": ["description", "IssueCreateRewrite"],
  "document.create": ["content", "DocumentCreateRewrite"],
  "project-update.create": ["body", "ProjectUpdateCreateRewrite"],
  "initiative-update.create": ["body", "InitiativeUpdateCreateRewrite"],
};
const envelope = Protocol.pipe(z.object({ op: z.string(), input: z.record(z.string(), z.unknown()) }))
  .parse(JSON.parse(await new Response(Deno.stdin.readable).text()));
const [field, rewrite] = FIELDS[envelope.op] ?? [];
if (!field) throw new Error(`credit: not configured for ${envelope.op}`);
const text = z.string().optional().parse(envelope.input[field]);
if (text === undefined) Deno.exit(0); // no text sent, such as a new issue that uses the template

// An agent started by another inherits the outer one's variables, so check the
// ones usually started from inside another agent first.
const env = (name: string) => Deno.env.get(name);
const pi = env("PI_MODEL") ? `pi (${env("PI_MODEL")})` : "pi";
const [agent, session] = env("CODEX_THREAD_ID") ? ["Codex", env("CODEX_THREAD_ID")]
  : env("PI_SESSION_ID") ? [pi, env("PI_SESSION_ID")]
  : env("CLAUDE_CODE_SESSION_ID") ? ["Claude Code", env("CLAUDE_CODE_SESSION_ID")]
  : [];
if (!agent) Deno.exit(0); // a person wrote it: send as written

const footer = `---\n_Written with ${agent}, session \`${session}\`._`;
const credit = (text: string) => {
  text = text.trimEnd();
  if (text.endsWith(footer)) Deno.exit(0); // already credited
  return text === "" ? footer : `${text}\n\n${footer}`;
};

console.log(JSON.stringify(output(rewrite).parse({ [field]: credit(text) })));
```

To have a person approve the final text before it is sent, preview it, show it to them, then send the approved file. Show it only when the preview succeeded: a failed preview still leaves an empty `approved.md`, and an empty file sends no text at all.

```sh
set -o pipefail
linear issue comment add ENG-123 --body-file draft.md --dry-run \
  | jq -j 'select(.op == "comment.create") | .input.body' > approved.md || exit
# show approved.md; once it is approved:
linear issue comment add ENG-123 --body-file approved.md

# an issue: -e also fails when the create sends no description
linear issue create -t "Crash on save" --description-file draft.md --dry-run \
  | jq -ej '.input.description | strings' > approved.md || exit
# show approved.md; once it is approved:
linear issue create -t "Crash on save" --description-file approved.md
```

Run both from the same session, so the footer comes out the same: the second time the hook finds it and leaves the text alone, so what is sent is what was approved, and checks still run on it. With `--attach`, pass the same files both times: the preview also prints their `file.upload` writes, which the `select` leaves out, and their links are added after the approved text. A rewrite that would change the text again on the second run needs `--skip-hook <ID>` there, with the person's agreement.
