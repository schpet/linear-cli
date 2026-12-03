# authentication

`linear auth login` stores a login for a workspace in one of two ways: an API key you create in Linear, or OAuth, where you approve the CLI in your browser and it never sees a key. it asks which one; API key is the default.

the CLI picks the credential for a command in this order:

1. `LINEAR_API_KEY`, from the environment or a `.env` file. combining it with `--workspace` is an error, since the key already decides the workspace
2. `api_key` in a `.linear.toml` config file, which wins even over `--workspace`
3. the stored login of the workspace named by `--workspace`
4. the stored login of the configured `workspace` (`.linear.toml` or `LINEAR_WORKSPACE`)
5. the stored login of the default workspace in the credentials file

workspace selection is strict: once a workspace is chosen by `--workspace`, the `workspace` setting, or the default, its stored login must be usable. if it is missing (for example, its keyring entry was deleted), the command fails and says where the choice came from instead of falling back to another workspace's login.

## OAuth

```bash
linear auth login            # pick "OAuth (log in with your browser)"
linear auth login --oauth    # skip the question
```

the CLI opens Linear's consent page in your browser. pick the workspace there and approve; Linear sends the browser back to the CLI on `http://127.0.0.1:47653/oauth/callback`, and the CLI stores the login under that workspace. it asks for read and write access as your user (no admin access).

an OAuth login lasts as long as you use it: the access token is renewed automatically before it expires (every day or so), and a login that goes unused for 30 days expires and needs `linear auth login` again. Linear lists it under [settings → security & access → authorized applications](https://linear.app/settings/account/security), where you can revoke it. `linear auth logout` revokes it too, and keeps the login if Linear cannot be reached to revoke it; `linear auth logout --local-only` forgets it without revoking it, so it stays authorized until you revoke it there. logging in again to a workspace that had an OAuth login, with an API key or with OAuth, revokes the previous login: each OAuth login is a separate authorization at Linear, which stays valid until revoked.

### logging in on a remote machine (SSH, VMs, containers)

the browser that approves the login does not have to be on the machine running the CLI. when the CLI sees an SSH session (`SSH_CONNECTION`, `SSH_CLIENT` or `SSH_TTY` set) or, on Linux, no display (neither `DISPLAY` nor `WAYLAND_DISPLAY` set), it does not try to open a browser; it prints the link and waits. there are two ways to finish:

- **paste the address.** open the link on your own computer and approve. your browser then tries to load `http://127.0.0.1:47653/oauth/callback?code=…` and fails, because nothing is listening on your computer. copy that address from the address bar and paste it at the CLI's `URL:` prompt (the input is hidden). the prompt only appears on a terminal, and not with `--no-input`. an address that cannot be used gets one line of guidance and is asked for again, up to three times; Esc stops asking and keeps waiting for the browser.
- **forward the port.** connect with `ssh -o ExitOnForwardFailure=yes -L 127.0.0.1:47653:127.0.0.1:47653 <host>`, run `linear auth login --oauth` there, and open the link on your computer. the browser's redirect reaches the CLI through the tunnel and no paste is needed.

`--no-browser` (with `--oauth`) prints the link without opening a browser on any machine, for when the browser you want is somewhere else.

the CLI waits for whichever comes first, the browser or a paste, for up to 10 minutes. if port 47653 is already in use (say, by another `linear auth login`), the browser cannot return, so the CLI asks for the paste only; without a terminal to paste into it stops before showing the link. a `--workspace` given to the login names the workspace you mean to approve: approving another one on the consent page is refused, and that login revoked.

the pasted code can only be used once, expires within minutes, and is useless without a secret the CLI keeps in memory for this login (PKCE), so pasting it is safe.

### how the login is stored

like API keys, OAuth logins go in the system keyring by default (as service `linear-cli-oauth`), and the credentials file lists which workspaces use OAuth:

```toml
default = "acme"
workspaces = ["acme", "side-project"]
oauth = ["side-project"]
```

the keyring matters more for OAuth than for API keys, not less: the stored refresh token can renew access for 30 days at a time, and it changes every day, so a plaintext file would be rewritten (and backed up or synced) constantly. on a machine without a keyring, `linear auth login --oauth --plaintext` stores the login in the credentials file, readable only by you. an OAuth login is never written to a plaintext file unless you pass `--plaintext` for it.

several `linear` processes can run at once (for example, agents working in parallel): they coordinate renewals through a lock file next to the credentials file, so only one of them renews the login and the others use the result. keep one credentials file per keyring; log in separately on each machine rather than copying a login between machines.

the 4.0.0 alphas cannot read a credentials file that contains an OAuth login: they stop with "invalid credentials file" instead of guessing. log out of the OAuth workspaces (or install a current release) to use one. 2.x releases (the TypeScript CLI) do not fail like that: they ignore the `oauth` list, and logging in, logging out or changing the default with them writes the file back without it, after which this CLI looks for API keys where the OAuth logins are. don't change logins with 2.x on a credentials file that holds an OAuth login.

### forks and your own OAuth app

the CLI ships the client id of its own public OAuth app ("schpet cli"). it is an identifier, not a secret, and the app has no use for a client secret: the CLI proves each login with PKCE instead. a fork can keep using it, since tokens only ever reach the machine that logged in.

if your workspace requires admin approval for third-party apps, an admin can approve "schpet cli", or you can register your own OAuth app in your workspace (settings → API → OAuth applications) with the redirect URI `http://127.0.0.1:47653/oauth/callback`, and point the CLI at it:

```sh
export LINEAR_OAUTH_CLIENT_ID=<your app's client id>
linear auth login --oauth
```

`LINEAR_OAUTH_CLIENT_ID` is read only from the environment, never from a `.env` or `.linear.toml` file, so a repository cannot swap in its own app; `linear auth login --oauth` warns when a `.env` file sets it. a login remembers the client id it was made with, so changing the variable later does not break it. projects that distribute their own builds should register their own app and change the built-in id: it is `BUILTIN_CLIENT_ID` in `crates/linear-cli/src/auth/oauth/mod.rs`, a source constant (setting it to `None` makes `LINEAR_OAUTH_CLIENT_ID` required).

an OAuth login's access token is sent to `https://api.linear.app`, and to `https://uploads.linear.app` when a command downloads a private image or attachment. renewing it and exchanging the authorization code at login only go to Linear's token endpoint, `https://api.linear.app/oauth/token`, and logging out revokes its tokens at `https://api.linear.app/oauth/revoke`; the refresh token goes nowhere else. for testing, a loopback address set in `LINEAR_GRAPHQL_ENDPOINT` in your environment takes the place of `api.linear.app`, and OAuth requests to it ignore `HTTP_PROXY`, `HTTPS_PROXY` and `ALL_PROXY`. a `LINEAR_GRAPHQL_ENDPOINT` from a project's `.env` file, or one naming another host, makes commands that would use an OAuth login fail instead.

## stored credentials (recommended)

API keys are stored in your system's native keyring (macOS Keychain, Linux libsecret, Windows Credential Manager). the list of workspaces and the default are stored in the credentials file:

- macOS and Linux: `$XDG_CONFIG_HOME/linear/credentials.toml`, or `~/.config/linear/credentials.toml` when `XDG_CONFIG_HOME` is unset
- Windows: `%APPDATA%\linear\credentials.toml`

### commands

```bash
linear auth login              # add a workspace (asks: API key or OAuth)
linear auth login --key <key>  # add with key directly (for scripts)
linear auth login --oauth      # add with OAuth in your browser, without asking
linear auth login --oauth --no-browser  # print the OAuth link, open no browser
linear auth list               # list configured workspaces and how each logs in
linear auth default            # interactively set default workspace
linear auth default <slug>     # set default workspace directly
linear auth logout <slug>      # remove a workspace (revokes an OAuth login)
linear auth logout <slug> --yes  # remove without confirmation
linear auth logout <slug> --local-only  # forget an OAuth login without revoking it
linear auth whoami             # show current user, workspace and kind of login
linear auth token              # print the API key or OAuth access token in use
linear auth token --header     # print the whole Authorization header line
```

### adding workspaces

```bash
# first workspace becomes the default
$ linear auth login
How do you want to log in? API key
API key: ********
Logged in to workspace: Acme Corp (acme)
  User: Jane Developer <jane@acme.com>
  Set as default workspace

# add additional workspaces, this one with OAuth
$ linear auth login --oauth
Open this link to log in:
https://linear.app/oauth/authorize?client_id=…
…
Logged in to workspace: Side Project (side-project)
  User: Jane Developer <jane@example.com>
  Authorized with OAuth
```

### listing workspaces

```bash
$ linear auth list
   WORKSPACE     AUTH     ORGANIZATION  USER
*  acme          api key  Acme Corp     Jane Developer <jane@acme.com>
   side-project  oauth    Side Project  Jane Developer <jane@example.com>
```

the `*` indicates the default workspace.

### switching workspaces

```bash
# set a new default
linear auth default side-project

# or use --workspace flag for a single command
linear --workspace side-project issue mine
linear --workspace acme issue create --title "Bug fix"
```

### credentials file format

```toml
# credentials.toml
default = "acme"
workspaces = ["acme", "side-project"]
```

API keys are not stored in this file. they are stored in the system keyring and read when a command needs them, usually just the key of the selected workspace. when some workspaces use OAuth, an `oauth` list names them, and their logins are in the keyring under service `linear-cli-oauth`:

```toml
default = "acme"
workspaces = ["acme", "side-project"]
oauth = ["side-project"]
```

### platform requirements

- **macOS**: uses Keychain via `/usr/bin/security` (built-in)
- **Linux**: requires `secret-tool` from libsecret
  - Debian/Ubuntu: `apt install libsecret-tools`
  - Arch: `pacman -S libsecret`
- **Windows**: uses Credential Manager via `advapi32.dll` (built-in)

if the keyring is unavailable, there are two other ways to authenticate: store the key in the credentials file with `linear auth login --plaintext`, or configure one with `LINEAR_API_KEY` or `api_key` in a config file. a configured key needs no `linear auth login`, since every command already uses it (see the order above). `linear auth login` without `--plaintext` fails while there is no keyring, and its hint says which of these applies.

### migrating from plaintext credentials

older versions stored API keys directly in the credentials file, and `linear auth login --plaintext` still does. that format keeps working. to move every key into the system keyring, run:

```bash
linear auth migrate
```

## environment variable

for simpler setups or CI environments, you can use an environment variable:

```sh
# bash/zsh
export LINEAR_API_KEY="lin_api_..."

# fish
set -Ux LINEAR_API_KEY "lin_api_..."
```

this takes precedence over stored credentials. if you have `LINEAR_API_KEY` set and try to use `linear auth login`, you'll see a warning:

```
Warning: LINEAR_API_KEY is set and takes precedence over stored credentials.
Remove it from your shell config to use multi-workspace auth.
```

## project config

you can also set the API key in a project's `.linear.toml`:

```toml
api_key = "lin_api_..."
workspace = "acme"
team_id = "ENG"
issue_create_assign_self = "always"
issue_create_ask_project = true
```

this is useful for project-specific credentials but less secure than stored credentials since it may be committed to version control.

## workspace matching

when your project config has a `workspace` setting:

```toml
# .linear.toml
workspace = "acme"
team_id = "ENG"
```

the CLI will automatically use the stored credentials for that workspace, even if a different workspace is your default. this lets you work on multiple projects with different workspaces without constantly switching.

## creating an API key

1. go to [linear.app/settings/account/security](https://linear.app/settings/account/security)
2. scroll to "Personal API keys"
3. click "Create key"
4. give it a label (e.g., "CLI")
5. copy the key (starts with `lin_api_`)

note: creating an API key requires member access; it is not available for guest accounts.
