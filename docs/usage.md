## linear cli

### usage

linear cli provides commands to manage linear issues, teams, and projects from the command line.

### repo configuration

first, log in with a linear api key (see [authentication](authentication.md)):

```bash
linear auth login
```

then configure the repository:

```bash
linear config
```

this updates the workspace, team and sort settings, preserving other preferences and removing retired 3.x `vcs`/`pr_template` settings. comments may be reformatted. it writes at the repository root: `.config/linear.toml` when a `.config` directory exists there, otherwise `.linear.toml` (outside a repository, `.linear.toml` in the current directory). it asks for the default team and issue sort unless you pass `--team` and `--sort`, and when you have logged in to more than one workspace it also asks which one to use unless you pass `--workspace`.

### template preferences

MiniJinja templates customize agent guidance, commit descriptions and pull requests. `linear config list --show-origin` inspects effective templates and their sources, `linear config get templates.format_issue_id` prints the current ID template, and `linear config list --defaults` shows shipped definitions. Custom [issue views](templating.md#issue-view), [issue history](templating.md#issue-history), issue IDs, [comment links](templating.md#comment-identifiers-and-links), [project names](templating.md#project-names-and-links) and list rows require the [experimental template opt-in](templating.md#experimental-templates). See the [template contexts and field types](templating.md#templates-and-data) and [function and filter signatures](templating.md#functions-and-filters).

Inspection and guide generation work offline without authentication. `linear skill show issue comment add` prints that command's help, recipes and inherited preferences. `linear skill show --builtin` bypasses configuration for recovery.

### issues

#### your issues

list your issues (shows unstarted issues by default):

```bash
linear issue mine
```

Choose table columns with `linear issue mine --columns id,title`. To try a configured row template, run `linear --experimental-templates issue mine --format example/standup`. Both options also work with `issue query`. See the [issue row fields](templating.md#issue-row-fields) and [named row examples](templating.md#named-rows-and-table-columns).

list issues with different states:

```bash
# List started issues
linear issue mine --state started

# List all issues regardless of state  
linear issue mine --all-states

# List multiple states
linear issue mine --state unstarted --state started

# A state name or ID works too, and mixes with types
linear issue mine --state "In Review"
linear issue mine --state started --state "In Review"
```

query issues across assignees (all states by default):

```bash
# List issues assigned to you
linear issue query --assignee @me

# List issues assigned to specific user
linear issue query --assignee username

# List all unassigned issues
linear issue query --unassigned

# List issues for all assignees
linear issue query
```

other options:

```bash
# List issues for specific team (key, name, or ID)
linear issue mine --team TEAM
linear issue mine --team "Team Name"

# Sort by priority instead of manual order
linear issue mine --sort priority

# Open in web browser
linear issue mine --web

# Open in Linear app
linear issue mine --app
```

#### view issue details

view a specific issue:

```bash
linear issue view TEAM-123
```

view options:

```bash
# Open in web browser
linear issue view TEAM-123 --web

# Open in Linear app  
linear issue view TEAM-123 --app

# Exclude comments from output
linear issue view TEAM-123 --no-comments
```

see an issue's timeline: its creation, every change Linear recorded (status, assignee, priority, labels, project, cycle, parent, relations, attachments, description edits) and every comment, oldest first, with who did each:

```bash
linear issue history TEAM-123
linear issue history TEAM-123 --no-comments   # changes only
linear issue history TEAM-123 --json          # the issue with its raw history records and comments
```

piped, the timeline is Markdown with links to comments, related issues, projects and people. the [`issue_history` templates](templating.md#issue-history) decide its wording and layout.

#### issue references

wherever a command takes an issue (including `--parent` of `issue create` and `issue update`, and `--issue` of `document list`, `create` and `update`), `@git` and `@jj` read it from your repository instead:

```bash
linear issue view @git          # the first issue ID in the current git branch's name
linear issue view @jj           # every issue named by Linear-issue trailers of the changes in trunk()..@
linear issue id @jj             # print what a reference names, one ID per line
linear issue update TEAM-123 --parent @git
```

nothing is read from the repository unless you pass one of them. the issues a reference read are named on stderr before anything is sent. `@jj` reads without snapshotting the working copy, and is refused when jj's `trunk()` is the root commit (the repository has no trunk bookmark jj recognises), since `trunk()..@` would then be the whole history. a command that acts on one issue refuses a reference that names several; `issue view` and `issue gh pr` take them all. bulk input (`--bulk`, `--bulk-file`, `--bulk-stdin`) takes issue IDs only. in PowerShell, quote them: `'@git'`.

#### start working on an issue

start a specific issue, or choose one of your unstarted issues:

```bash
linear issue start TEAM-123
linear issue start
```

this moves the issue to its team's first started status (usually "In Progress") and does nothing else. an issue that is already started or closed is left as it is. `linear issue complete TEAM-123` and `linear issue cancel TEAM-123` close an issue the same way; for any other status use `linear issue update TEAM-123 --state <state>`.

to prepare your repository as well:

```bash
linear issue git start TEAM-123   # create or switch to the issue's git branch, then start it
linear issue jj start TEAM-123    # start a new jj change described with the issue title and a `Linear-issue` trailer, then start it
```

both print on stdout one line for each thing they did, as they do it, so a script or agent can see every side effect:

```text
$ linear issue git start TEAM-123
✓ Created and switched to git branch "team-123-fix-login" from "HEAD" (0123456789ab); previous branch: "main"
✓ Moved Linear issue TEAM-123 from "Todo" to "In Progress"

$ linear issue jj start TEAM-123
✓ Created and switched to jj change <NEW-CHANGE-ID> from <PREVIOUS-CHANGE-ID>
✓ Wrote jj change <NEW-CHANGE-ID> description: "TEAM-123 Fix login"
✓ Wrote trailers (keep Linear-issue when rewording to use @jj):
  Linear-issue: Fixes TEAM-123
  Linear-issue-url: https://linear.app/acme/issue/TEAM-123/fix-login
✓ @ is now the described change; run jj new to edit in an empty change on top
✓ Moved Linear issue TEAM-123 from "Todo" to "In Progress"
```

`git start` says which branch it created and from which ref and commit, or which branch it switched to an existing branch from (switching leaves its history alone and ignores `--from-ref`, which it then says). `jj start` reuses the current change instead of making a new one when it is empty and undescribed (`✓ Reused empty, undescribed jj change <ID>`), and names changes by their full change ID, which describing them does not change. keep the `Linear-issue` trailer when you reword the change, or `@jj` will not find the issue. `@` is left on the described change, so run `jj new` before editing to keep your edits out of it. an issue that is already started or closed keeps its status (`✓ Left Linear issue TEAM-123 in "In Review" (already started)`, or `(closed; not reopened)`). if a later step fails, the lines already printed say what was done, and the error says how to finish.

#### create an issue

create an issue interactively; bare `issue create` asks only for the title, and `-i` asks for every field:

```bash
linear issue create
linear issue create -i
```

create with specific options:

```bash
# Create with title and description
linear issue create --title "Fix bug" --description "Description here"

# Create and assign to yourself
linear issue create --assignee @me

# Create with priority (1-4, where 1 is highest)
linear issue create --priority 1

# Create with estimate points
linear issue create --estimate 3

# Create with labels
linear issue create --label bug --label frontend

# Create for specific team (key, name, or ID)
linear issue create --team TEAM

# Create and start working on it
linear issue create --start
```

create from a template (name or ID, applied by Linear server-side):

```bash
# The template supplies the title, body, and fields; --title is optional
linear issue create --team ENG --template "Bug report"

# Flags you pass override the template's values; labels merge with the template's
linear issue create --team ENG --template "Bug report" --title "Login fails" --label security

# --description replaces the template body; leave it out to keep the body
linear issue create --team ENG --template "Bug report" --description "Just this text"
```

`--template` takes the place of the team's default template (`--no-use-default-template` is implied; passing it too is fine). See [templates](#templates) for listing and inspecting them.

#### update an issue

change the fields you pass:

```bash
linear issue update TEAM-123 --state "In Review" --assignee @me
```

change labels:

```bash
# Add a label, keeping existing labels
linear issue update TEAM-123 --add-label bug

# Remove a label from this issue (does not delete it from the team)
linear issue update TEAM-123 --remove-label sprint-42

# Swap labels atomically in one update
linear issue update TEAM-123 --remove-label sprint-42 --add-label sprint-43

# Replace the entire label set
linear issue update TEAM-123 --label bug --label frontend
```

clear optional fields (each `--clear-*` flag conflicts with its set flag):

```bash
# Remove the due date, estimate, parent, project, or milestone
linear issue update TEAM-123 --clear-due-date
linear issue update TEAM-123 --clear-estimate --clear-parent
linear issue update TEAM-123 --clear-project --clear-milestone

# Move to another project and detach the milestone in one update
linear issue update TEAM-123 --project "Mobile App" --clear-milestone

# Assignee and cycle have their own clearing flags
linear issue update TEAM-123 --unassign --clear-cycle
```

#### other issue commands

get issue title:

```bash
linear issue title TEAM-123
```

get issue url:

```bash
linear issue url TEAM-123
```

create a github pull request:

```bash
linear issue gh pull-request TEAM-123
linear issue gh pr TEAM-123  # Short alias
linear issue gh pr @git      # the issue in the current git branch's name
linear issue gh pr TEAM-123 -F body.md                     # your description, then the issue links (- reads stdin)
linear issue gh pr TEAM-123 TEAM-124 --title "Fix login"   # one pull request for several issues
linear issue gh pr TEAM-123 --references                   # "References TEAM-123": link without closing on merge
linear issue gh pr TEAM-123 -- --draft --base main         # everything after -- goes to gh pr create
linear issue gh pr TEAM-123 -- --editor                    # edit the title and body in gh before creating
linear issue gh pr TEAM-123 -- --head team-123-fix-login   # from a branch that is already pushed
```

the issue is always named: `linear issue gh pr` on its own is an error that suggests an ID, `@git` or `@jj`.

before `--` is what linear builds from the issues: the title and the body. everything after `--` is passed to `gh pr create` unchanged, after linear's `--title` and `--body`, so a flag given there wins: a `--title` or `--body` after `--` replaces linear's, issue links included. gh's own `--template` cannot be used, since linear always passes a body. `gh pr create --help` lists the rest (`--draft`, `--base`, `--reviewer`, `--web`, `--editor`, …).

an explicit `--title` is used exactly as given. the shipped title template otherwise uses `TEAM-123 <issue title>` for one issue. a pull request can cover several issues: pass several IDs, or a reference such as `@jj` that names several; repeated issues count once, in the order first named. the shipped title requires `--title` for several issues; a [custom title template](templating.md) can generate one instead. `--body` (`-b`), or the text of `--body-file` (`-F`; `-F -` reads stdin), becomes the body template's `description` data. the shipped body prints it, then a clause Linear reads to close the issues when the pull request merges (`Fixes TEAM-1`, `Fixes TEAM-1 and TEAM-2`, or `Fixes TEAM-1, TEAM-2, and TEAM-3`), then each issue's URL on its own line. `--references` (`-r`, `--ref`) writes `References …` instead, which links the issues without closing them. every issue is fetched before gh runs, so an issue that cannot be fetched opens nothing.

linear itself never creates, moves or pushes a branch or bookmark. without `-- --head`, gh opens the pull request from the current git branch, and in a terminal it may offer to push that branch (or fork the repository) first; when it cannot tell what to open the pull request from, its own error is shown. `-- --head <branch>` names a branch that is already pushed and turns gh's pushing and forking off: a plain name is a branch of the base repository, and `-- --repo upstream/project --head alice:topic` opens one from a fork.

from jj, push a bookmark first, then pass it with `-- --head`. run each step only when the one before it succeeded. `@-` assumes `@` is an empty scratch change on top of the finished one; right after `issue jj start`, `@` is the described change, so run `jj new` first (or push `@`):

```bash
branch=$(linear issue view TEAM-123 --json | jq -r .branchName)
jj git push --named "$branch=@-"                # first push: creates the bookmark
linear issue gh pr TEAM-123 -- --head "$branch"
```

later, `jj git push --bookmark "$branch"` updates the pull request. the bookmark follows a rewritten change on its own; after adding new commits on top, first run `jj bookmark move "$branch" --to @-`.

add `--remote <remote>` to `jj git push` for a remote other than jj's default, and `-- --repo OWNER/REPO` to `issue gh pr` in a non-colocated jj repository, where there is no git checkout. `@jj` always reads `trunk()..@`, whatever `--head` names.

delete an issue:

```bash
linear issue delete TEAM-123
```

archive an issue:

```bash
linear issue archive TEAM-123 --yes
linear issue archive --yes --bulk TEAM-123 TEAM-124   # several at once; --bulk-file and --bulk-stdin also work
```

Archiving is normally something Linear does for you, not something you do by hand. Linear's [delete and archive issues](https://linear.app/docs/delete-archive-issues) docs state that "archiving happens automatically with no option to manually archive items": closed issues are auto-archived after the period set in Team settings, and the manual action Linear offers is delete, which keeps the issue in the trash for 30 days. Linear removed manual archiving from its app in 2021 because "most users used the archive as a trash can", reasoning that "the archive is something that Linear should manage for you while deleting issues is your own choice" ([changelog](https://linear.app/changelog/2021-04-15-auto-archive-cycles-and-projects-and-deleting-issues)). Its official MCP server has no archive tool either.

`issue archive` calls the `issueArchive` mutation directly, so it skips the checks auto-archive applies (open parent, open sub-issues, active cycle or project), and archived issues disappear from `issue mine`, `issue query`, and search unless you pass `--include-archived`. Reach for it only when an issue should leave the active workspace without being canceled or trashed; otherwise close it with `issue update --state` or remove it with `issue delete`. Archived issues can be restored with `issue unarchive` or from the team's archives page in Linear.

unarchive an issue:

```bash
linear issue unarchive TEAM-123 --yes
linear issue unarchive --yes --bulk TEAM-123 TEAM-124   # several at once; --bulk-file and --bulk-stdin also work
```

`issue unarchive` calls the `issueUnarchive` mutation, which also restores a deleted issue that is still in the trash. An issue that is neither archived nor deleted is left as it is.

#### issue comments

```bash
# List comments (threads, newest first); --json prints an array of comments
linear issue comment list TEAM-123
linear issue comment list TEAM-123 --json

# Add a comment; --body-file is preferred for markdown
linear issue comment add TEAM-123 --body "Reproduced on staging"
linear issue comment add TEAM-123 --body-file notes.md

# Reply to a top-level comment (-p / --parent are aliases of --reply-to)
linear issue comment add TEAM-123 --body "Fixed in #42" --reply-to COMMENT-ID
```

### issue labels and groups

A group organizes labels in one team or the workspace. Use a child label on an issue.
A single-select group (the default) allows one child per issue. A multi-select group allows several.

```sh
linear label create --team ENG --name Platform --group --group-type multi
linear label create --team ENG --name Android --parent Platform
linear label list --team ENG --groups-only
linear label list --team ENG --parent Platform --json
linear label update Android --team ENG --clear-parent
linear label update Platform --team ENG --name OS --group-type single
linear label update Android --team ENG --parent OS
```

For workspace labels, omit `--team` when creating both the group and its children.
Use a UUID when names repeat. The GROUP column shows a group's selection mode in brackets
or a child label's parent name. JSON includes `isGroup`, `groupType` and `parent`
with the group's ID, name and selection mode.

Linear deletes child labels when it deletes their group. The CLI refuses to delete a group
until you move or detach every child, even with `--yes`.

### teams

wherever a command takes a team, pass its key, its name, or its UUID. keys are canonical; an unknown team errors and lists the valid keys.

#### list teams

```bash
linear team list
linear team list --json   # machine-readable, e.g. to map a team name to its key
```

#### get team id

print the configured team key (from `team_id` in `.linear.toml` or `LINEAR_TEAM_ID`):

```bash
linear team id
```

#### team members

list members of your default team:

```bash
linear team members
```

list members of a specific team:

```bash
linear team members TEAM
linear team members "Team Name"
```

#### create a team

```bash
linear team create
```

#### configure github autolinks

set up github repository autolinks for linear issues:

```bash
linear team autolinks
```

### projects

#### create a project

```bash
# Create with a short description and long-form overview markdown
linear project create --name "API v2" --team ENG --description "Short summary" --content "## Overview"

# Read the project overview body from a markdown file
linear project create --name "API v2" --team ENG --content-file overview.md

# Create with priority, labels, members, icon, and color
linear project create --name "Mobile launch" --team APP --priority high --label Launch --member jane@example.com --icon rocket --color "#5E6AD2"

# Create from a project template (name or ID); explicit flags override the template's values
linear project create --name "Q3 launch" --team APP --template "Kickoff"
```

#### update a project

```bash
# --description is the short summary; --content is the long-form overview body
linear project update PROJECT-ID --description "Short summary" --content "## Overview"

# Replace the overview body from a markdown file
linear project update PROJECT-ID --content-file overview.md

# Remove the lead, start date, or target date (each conflicts with its set flag)
linear project update PROJECT-ID --clear-lead --clear-start-date --clear-target-date

# Teams, labels, and initiatives are sets. --team, --label, and --initiative
# replace the whole set; --add-*/--remove-* change it incrementally. All are
# repeatable, and a replace flag cannot be combined with its add/remove flags.
linear project update PROJECT-ID --add-team OPS --remove-team APP
linear project update PROJECT-ID --add-label Launch --remove-label Beta
linear project update PROJECT-ID --add-initiative "Q4 Bets"     # ID, slug, or name
linear project update PROJECT-ID --initiative "Q4 Bets" --initiative "Platform"  # exactly these
# Removing a team, label, or initiative the project does not have is an error.
```

#### list projects

```bash
linear project list
```

#### referring to things by URL

Anywhere the CLI takes an issue, project, document, initiative, team, or cycle, you can paste the URL from Linear instead of its ID, slug, or name.

```bash
linear issue view https://linear.app/acme/issue/ENG-123/some-title
linear project view https://linear.app/acme/project/mobile-launch-272f50ef9250
linear issue query --project https://linear.app/acme/project/mobile-launch-272f50ef9250
linear cycle view https://linear.app/acme/team/ENG/cycle/active
```

The scheme is optional, and query strings and title slugs are ignored. A URL for the wrong kind of thing, or from another workspace, is reported as such.

#### view project details

Shows the project's overview body, milestones, resources, documents, attachments, related projects, latest status update, issue counts, and details. A project is a UUID, slug ID, or exact name.

```bash
linear project view PROJECT-ID
linear project view "Mobile launch"
linear project view PROJECT-ID --json
linear project view PROJECT-ID --no-pager

# with no argument, pick from a searchable list (terminal only)
linear project view
```

#### project comments

```bash
# A project is a UUID, slug ID, or exact name
linear project comment list "Mobile launch"
linear project comment list PROJECT-ID --json

linear project comment add PROJECT-ID --body "Kickoff is Monday"
linear project comment add PROJECT-ID --body-file update.md --reply-to COMMENT-ID
```

### documents and initiatives

Documents and initiatives take the same `comment list` and `comment add` subcommands as issues and projects. A document is a UUID or slug; an initiative is a UUID, slug, or name.

```bash
linear document comment list DOC-SLUG          # inline comments show the text they quote
linear document comment list DOC-SLUG --json   # quotedText and parent are in the JSON
linear document comment add DOC-SLUG --body-file review.md
linear document comment add DOC-SLUG --body "Agreed" --reply-to COMMENT-ID

linear initiative comment list "Platform"
linear initiative comment add "Platform" --body "Scope locked for Q3"
```

### attachments, release notes and notifications

An attachment is a link or file in an issue's sidebar. `issue attach` and `issue link` add one; the commands below take the UUID that `attachment list` prints.

```bash
linear attachment list ENG-123
linear attachment update <ID> --title "Final spec"    # or --subtitle, --clear-subtitle
linear attachment delete <ID>                         # asks first; --bulk takes several
```

A release note belongs to a release pipeline. It covers the releases given with `--release`, or every release from `--from-release` to `--to-release`. A range follows creation date, not version order. A pipeline is a UUID, slug, or name; a release is a UUID, name, or version, looked up in the note's pipeline; a release note is a UUID or slug. When `create` gets no text, Linear may write it.

```bash
linear release-note list --pipeline "Mobile App"
linear release-note view <SLUG>                       # or --raw, --web, --json
linear release-note create --pipeline "Mobile App" --release 1.4 --content-file ./notes.md
linear release-note update <SLUG> --title "Spring release"
linear release-note delete <SLUG>                     # asks first
```

`notification` works on your own inbox. `read`, `unread`, `snooze`, `unsnooze`, `archive` and `unarchive` take the UUID that `notification list` prints, or several with `--bulk`, `--bulk-file` or `--bulk-stdin`, and never ask for confirmation.

```bash
linear notification list --unread
linear notification read <ID>
linear notification snooze <ID> --until 2099-01-31T09:00:00Z  # a date alone is midnight UTC
```

### templates

Linear templates pre-fill an issue, project, or document. A template belongs to a team or to the whole workspace; team templates are only available in that team, workspace templates everywhere.

#### list templates

```bash
linear template list                          # every template in the workspace
linear template list --type issue             # issue, project, or document
linear template list --team ENG               # ENG's templates plus workspace-level ones
linear template list --type project --json    # raw template objects, after the same filtering and ordering as the table
```

#### view a template

```bash
linear template view "Bug report"             # by name (exact, case-insensitive)
linear template view <template-id>            # by ID; needed when the same name exists in several teams
linear template view "Bug report" --json      # raw GraphQL object
linear template view "Bug report" --json | jq '.templateData | fromjson'   # decode the pre-filled data
```

The human view prints the template's metadata and then every key of its pre-filled data: title, priority, estimate, labels, state, sub-issues, and the body (Linear stores the body as rich text; it is shown as markdown). References come back as IDs, which `linear team states`, `linear label list`, and `linear user list` can map to names.

#### apply a template

Pass `--template <name|id>` to `issue create` or `project create`. Linear applies the template server-side on create; the CLI only sends the template's ID.

- Anything you pass explicitly (title, priority, state, description, and so on) overrides the template's value.
- `--label` merges with the template's labels rather than replacing them.
- `--description` replaces the template body. Leave it out to keep the body.
- `issue create --template` makes `--title` optional and takes the place of the team's default template (`--no-use-default-template` is implied and may be passed as well).
- Document templates can be listed and viewed, but Linear's API offers no way to apply one when creating a document, so `document create` has no `--template` flag.

### pre-write hooks

[pre-write hooks](hooks.md) are your own programs that check every write before it is sent to Linear, or change what is created or updated, such as adding a label to a new issue or a footer to a comment.

```bash
# Preview what a command would send, after any hooks, without sending it
linear issue create --title "Fix login error" --team ENG --priority high --dry-run

# Approve a hook that the repository's .linear.toml declares
linear hook trust eng-intake

# Skip one hook for one command
linear issue comment add ENG-123 --body "Done." --skip-hook credit

# Save the JSON Schema of the writes a hook reads
linear hook schema > hook.schema.json
```

### shell completions

generate shell completions for better command-line experience:

```bash
# For bash
source <(linear completions bash)

# For zsh
source <(linear completions zsh)

# For fish
linear completions fish | source
```

add the appropriate line to your shell's configuration file (e.g., `~/.bashrc`, `~/.zshrc`, or `~/.config/fish/config.fish`). elvish and powershell are supported too; see `linear completions --help`.

the script asks `linear` for candidates as you type, so completions always match the installed version. load it at shell startup as above rather than saving it to a file.

### global options

every command accepts:

- `--workspace <slug>` - use the stored credentials of another workspace for this command
- `--no-input` - never prompt; fail instead when a required value is missing
- `--config-file <FILE>` - apply a template-only TOML overlay (repeatable)
- `--config <KEY=TOML-VALUE>` - apply a template preference after all overlay files (repeatable)
- `--help` - show help for the command

`issue mine`, `issue query`, `issue view`, and `project view` page long output; pass `--no-pager` to disable it. color is used only on a terminal; set `NO_COLOR=1` to turn it off.

### exit status

| status | meaning |
| ------ | ------- |
| `0`    | success |
| `1`    | any other failure, including GraphQL errors such as an invalid query in `linear api` |
| `2`    | usage error: bad flags or values, rejected before anything is sent to Linear |
| `3`    | not found: an issue, team, project, or other entity the command looked up does not exist |
| `4`    | authentication: no usable login, or Linear rejected it (revoked, mistyped, or lacking access), including an OAuth login that expired or was revoked |
| `5`    | unavailable: Linear could not be reached, timed out, rate limited the request, or failed with a server error, including while renewing an OAuth login. Retrying later may work, but a create or update may still have taken effect |
| `6`    | refused: a [pre-write hook](hooks.md) refused the write, and nothing was sent |
| `130`  | cancelled at a prompt or in the editor |

a bulk command that fails for several reasons exits with the first of `4`, `5`, `1`, `3` among them.

### examples

common workflows:

```bash
# Start working on an issue, on its own git branch
linear issue git start TEAM-123

# View issue details
linear issue view TEAM-123

# Create and start a new bug fix
linear issue create --title "Fix login error" --label bug --start

# List high priority issues
linear issue mine --sort priority

# Create a pull request for an issue
linear issue gh pr TEAM-123
```
