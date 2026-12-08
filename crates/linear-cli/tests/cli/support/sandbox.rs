use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::mock::MockLinear;

/// The API key `Cli::for_api` configures.
pub const API_KEY: &str = "lin_api_test_key";

const TIMEOUT: Duration = Duration::from_secs(30);

static NEXT_SANDBOX: AtomicU64 = AtomicU64::new(0);

/// A private environment for running the `linear` binary.
///
/// Layout under a fresh temp root (removed on drop):
/// - `home/` is `HOME`; `home/.config/` is `XDG_CONFIG_HOME`
/// - `bin/` is the whole `PATH`, populated by `stub_bin`
/// - `cwd/` is the default working directory (see `cwd`)
pub struct Cli {
    root: PathBuf,
    env: BTreeMap<String, String>,
    stdin: Option<Vec<u8>>,
    /// How long the pipe stays open and empty before `stdin` is written.
    stdin_delay: Duration,
    /// Whether `linear`'s stdout is a pipe nobody reads, closed at once.
    stdout_closed: bool,
    cwd: String,
}

impl Cli {
    pub fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "linear-cli-test-{}-{}",
            std::process::id(),
            NEXT_SANDBOX.fetch_add(1, Ordering::Relaxed)
        ));
        if root.exists() {
            std::fs::remove_dir_all(&root).expect("remove stale sandbox");
        }
        for dir in ["home/.config", "bin", "cwd", "calls"] {
            std::fs::create_dir_all(root.join(dir)).expect("create sandbox dir");
        }
        let root = std::fs::canonicalize(root).expect("canonical sandbox root");
        let path = |rel: &str| root.join(rel).display().to_string();
        let env = BTreeMap::from([
            ("HOME".to_owned(), path("home")),
            ("XDG_CONFIG_HOME".to_owned(), path("home/.config")),
            ("PATH".to_owned(), path("bin")),
            ("NO_COLOR".to_owned(), "1".to_owned()),
            ("LINEAR_IGNORE_ENV_FILE".to_owned(), "1".to_owned()),
            ("TZ".to_owned(), "UTC".to_owned()),
            ("LANG".to_owned(), "C.UTF-8".to_owned()),
        ]);
        Self {
            root,
            env,
            stdin: None,
            stdin_delay: Duration::ZERO,
            stdout_closed: false,
            cwd: "cwd".to_owned(),
        }
    }

    /// A sandbox pointed at `api` and authenticated with `API_KEY` via `LINEAR_API_KEY`.
    pub fn for_api(api: &MockLinear) -> Self {
        Self::new().endpoint(api).env("LINEAR_API_KEY", API_KEY)
    }

    pub fn endpoint(self, api: &MockLinear) -> Self {
        self.env("LINEAR_GRAPHQL_ENDPOINT", &api.url())
    }

    pub fn env(mut self, name: &str, value: &str) -> Self {
        self.env.insert(name.to_owned(), value.to_owned());
        self
    }

    pub fn env_remove(mut self, name: &str) -> Self {
        self.env.remove(name);
        self
    }

    /// Write `contents` to `rel` under the sandbox root, creating parent directories.
    pub fn file(self, rel: &str, contents: &str) -> Self {
        let path = self.path(rel);
        std::fs::create_dir_all(path.parent().expect("file has a parent"))
            .expect("create parent dirs");
        std::fs::write(&path, contents).expect("write sandbox file");
        self
    }

    /// Write the credentials file at its default location.
    pub fn credentials(self, toml: &str) -> Self {
        self.file("home/.config/linear/credentials.toml", toml)
    }

    /// Install an executable `name` on `PATH` that runs the `sh` script body. Every invocation's
    /// argv is recorded for `calls`. The script runs with `PATH=/usr/bin:/bin`.
    pub fn stub_bin(self, name: &str, script: &str) -> Self {
        let log = self.path(&format!("calls/{name}"));
        let wrapper = format!(
            "#!/bin/sh\n\
             {{ for arg in \"$@\"; do printf '%s\\037' \"$arg\"; done; printf '\\036'; }} >> '{}'\n\
             PATH=/usr/bin:/bin\n\
             export PATH\n\
             {script}\n",
            log.display()
        );
        self.executable(&format!("bin/{name}"), &wrapper)
    }

    /// Write an executable `sh` script at `rel` that runs `script` with
    /// `PATH=/usr/bin:/bin`.
    pub fn script(self, rel: &str, script: &str) -> Self {
        let contents = format!("#!/bin/sh\nPATH=/usr/bin:/bin\nexport PATH\n{script}\n");
        self.executable(rel, &contents)
    }

    fn executable(self, rel: &str, contents: &str) -> Self {
        let path = self.path(rel);
        let parent = path.parent().expect("file has a parent");
        std::fs::create_dir_all(parent).expect("create parent dirs");
        let staged = parent.join(".executable.new");
        // A child writer keeps sibling test children from inheriting a script's writable fd.
        let status = Command::new("/bin/sh")
            .args(["-c", "printf '%s' \"$2\" > \"$1\"", "write-stub"])
            .arg(&staged)
            .arg(contents)
            .status()
            .expect("run stub writer");
        assert!(status.success(), "write {}: {status}", staged.display());
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
            .expect("make stub executable");
        std::fs::rename(&staged, &path).expect("publish stub");
        self
    }

    /// Lets this sandbox use the real system keyring, for the ignored tests
    /// that CI runs against an unlocked Secret Service: the real
    /// `secret-tool` is linked into `bin/` (the rest of `PATH` stays
    /// sandboxed), and the session bus address is passed through. Panics
    /// when either is missing.
    #[cfg(target_os = "linux")]
    pub fn system_keyring(self) -> Self {
        let tool = std::env::var_os("PATH")
            .iter()
            .flat_map(std::env::split_paths)
            .map(|dir| dir.join("secret-tool"))
            .find(|path| path.is_file())
            .expect("secret-tool on PATH");
        std::os::unix::fs::symlink(&tool, self.path("bin/secret-tool")).expect("link secret-tool");
        let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("DBUS_SESSION_BUS_ADDRESS");
        self.env("DBUS_SESSION_BUS_ADDRESS", &bus)
    }

    /// Run from `rel` under the sandbox root instead of `cwd/`.
    pub fn cwd(mut self, rel: &str) -> Self {
        std::fs::create_dir_all(self.path(rel)).expect("create working directory");
        self.cwd = rel.to_owned();
        self
    }

    pub fn stdin(mut self, bytes: &[u8]) -> Self {
        self.stdin = Some(bytes.to_vec());
        self
    }

    /// Pipes `bytes` to stdin only after `delay`, keeping the pipe open and
    /// empty until then, as a slow key producer or an idle SSH session does.
    pub fn stdin_after(mut self, delay: Duration, bytes: &[u8]) -> Self {
        self.stdin = Some(bytes.to_vec());
        self.stdin_delay = delay;
        self
    }

    /// Runs `linear` with its stdout a pipe whose reader is already gone,
    /// as under `linear … | true`: every write to it fails. The run's
    /// `stdout` is empty.
    #[cfg(target_os = "linux")]
    pub fn stdout_closed(mut self) -> Self {
        self.stdout_closed = true;
        self
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).expect("read sandbox file")
    }

    /// Argv (without the program name) of every invocation of the stub `name`.
    pub fn calls(&self, name: &str) -> Vec<Vec<String>> {
        let path = self.path(&format!("calls/{name}"));
        let log = match std::fs::read_to_string(&path) {
            Ok(log) => log,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(error) => panic!("read stub log {}: {error}", path.display()),
        };
        log.split_terminator('\u{1e}')
            .map(|call| call.split_terminator('\u{1f}').map(str::to_owned).collect())
            .collect()
    }

    pub fn run(&self, args: &[&str]) -> Run {
        self.run_with(args, |_| {})
    }

    /// Like `run`, with `during` running on its own thread while `linear`
    /// does, for tests that act on what it prints: `during` reads its stderr
    /// so far through the `Output` it is given.
    pub fn run_with(&self, args: &[&str], during: impl FnOnce(&Output) + Send) -> Run {
        let mut child = Command::new(env!("CARGO_BIN_EXE_linear"))
            .args(args)
            .env_clear()
            .envs(&self.env)
            .current_dir(self.path(&self.cwd))
            .stdin(if self.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn linear");
        let delay = self.stdin_delay;
        let stdin = self.stdin.clone().map(|bytes| {
            let mut pipe = child.stdin.take().expect("stdin pipe");
            // The CLI may exit without reading all of stdin.
            thread::spawn(move || {
                thread::sleep(delay);
                let _ = pipe.write_all(&bytes);
            })
        });
        let drain = |mut pipe: Box<dyn Read + Send>, sink: Arc<Mutex<Vec<u8>>>| {
            thread::spawn(move || {
                let mut buffer = [0; 4096];
                loop {
                    match pipe.read(&mut buffer).expect("read child output") {
                        0 => break,
                        read => sink
                            .lock()
                            .expect("output lock")
                            .extend_from_slice(&buffer[..read]),
                    }
                }
            })
        };
        let output = Output {
            stderr: Arc::default(),
            exited: Arc::default(),
        };
        let stdout_bytes = Arc::new(Mutex::new(Vec::new()));
        let stdout_pipe = child.stdout.take().expect("stdout pipe");
        let stdout = if self.stdout_closed {
            drop(stdout_pipe);
            None
        } else {
            Some(drain(Box::new(stdout_pipe), Arc::clone(&stdout_bytes)))
        };
        let stderr = drain(
            Box::new(child.stderr.take().expect("stderr pipe")),
            Arc::clone(&output.stderr),
        );
        let status = thread::scope(|scope| {
            let watcher = scope.spawn(|| during(&output));
            let started = Instant::now();
            let status = loop {
                if let Some(status) = child.try_wait().expect("wait for linear") {
                    break status;
                }
                if started.elapsed() > TIMEOUT {
                    child.kill().expect("kill hung linear");
                    child.wait().expect("reap hung linear");
                    panic!("linear {args:?} did not exit within {TIMEOUT:?}");
                }
                thread::sleep(Duration::from_millis(5));
            };
            output.exited.store(true, Ordering::SeqCst);
            if let Err(panic) = watcher.join() {
                std::panic::resume_unwind(panic);
            }
            status
        });
        if let Some(stdin) = stdin {
            stdin.join().expect("stdin writer");
        }
        if let Some(stdout) = stdout {
            stdout.join().expect("stdout reader");
        }
        stderr.join().expect("stderr reader");
        let text = |bytes: &Mutex<Vec<u8>>| {
            String::from_utf8(bytes.lock().expect("output lock").clone())
                .expect("child output is UTF-8")
        };
        Run {
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            code: status.code().expect("linear exited normally"),
            stdout: text(&stdout_bytes),
            stderr: text(&output.stderr),
            terminal: String::new(),
        }
    }
}

impl Cli {
    /// Runs `linear` on a pseudo-terminal through script(1), for the prompts
    /// and confirmations that only appear on a terminal. Each step waits until
    /// the screen shows `wait_for` (after the previous step's text), then types
    /// `keys`. The run's `stdout` is what the terminal showed, stdout and
    /// stderr together, with escape sequences and carriage returns removed;
    /// its `stderr` is empty.
    pub fn run_tty(&self, args: &[&str], steps: &[(&str, &str)]) -> Run {
        self.run_tty_with_width(args, steps, None)
    }

    /// Runs on a pseudo-terminal with explicit dimensions for layout tests.
    pub fn run_tty_with_width(
        &self,
        args: &[&str],
        steps: &[(&str, &str)],
        columns: Option<u16>,
    ) -> Run {
        let steps = steps
            .iter()
            .map(|(wait_for, keys)| -> Step<'_> { (*wait_for, Box::new(|_| (*keys).to_owned())) })
            .collect();
        self.run_tty_steps(args, steps, columns)
    }

    /// Like `run_tty`, with each step's keys made by a closure from what the
    /// screen showed so far (lines joined, as for matching).
    pub fn run_tty_with(&self, args: &[&str], steps: Vec<Step<'_>>) -> Run {
        self.run_tty_steps(args, steps, None)
    }

    fn run_tty_steps(&self, args: &[&str], steps: Vec<Step<'_>>, columns: Option<u16>) -> Run {
        let binary = env!("CARGO_BIN_EXE_linear");
        let columns = columns.map(|columns| columns.to_string());
        let mut argv = Vec::new();
        if let Some(columns) = &columns {
            argv.extend([
                "/bin/sh",
                "-c",
                r#"/bin/stty rows 24 cols "$1" && shift && exec "$@""#,
                "sh",
                columns.as_str(),
            ]);
        }
        argv.push(binary);
        argv.extend_from_slice(args);
        let mut command = Command::new("/usr/bin/script");
        if cfg!(target_os = "macos") {
            command.args(["-q", "/dev/null"]).args(argv);
        } else {
            let quote = |word: &str| format!("'{}'", word.replace('\'', r"'\''"));
            let line: Vec<String> = argv.into_iter().map(quote).collect();
            command.args(["-q", "-e", "-c", &line.join(" "), "/dev/null"]);
        }
        let mut child = command
            .env_clear()
            .envs(&self.env)
            .env("TERM", "xterm")
            .env("SHELL", "/bin/sh")
            .current_dir(self.path(&self.cwd))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn script");
        let screen = Arc::new(Mutex::new(Vec::new()));
        let reader = {
            let screen = Arc::clone(&screen);
            let mut pipe = child.stdout.take().expect("stdout pipe");
            thread::spawn(move || {
                let mut buffer = [0; 4096];
                loop {
                    match pipe.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => screen
                            .lock()
                            .expect("screen lock")
                            .extend_from_slice(&buffer[..read]),
                    }
                }
            })
        };
        let shown = || plain_text(&screen.lock().expect("screen lock"));
        let mut stdin = child.stdin.take().expect("stdin pipe");
        let started = Instant::now();
        let mut seen = 0;
        for (wait_for, keys) in steps {
            loop {
                // Prompts wrap at the terminal width, so lines are joined for matching.
                let text = shown().replace('\n', "");
                if let Some(at) = text[seen..].find(wait_for) {
                    seen += at + wait_for.len();
                    break;
                }
                if started.elapsed() > TIMEOUT || child.try_wait().expect("poll script").is_some() {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!(
                        "linear {args:?} never showed {wait_for:?}; the terminal showed:\n{text}"
                    );
                }
                thread::sleep(Duration::from_millis(10));
            }
            let keys = keys(&shown().replace('\n', ""));
            stdin.write_all(keys.as_bytes()).expect("type keys");
            stdin.flush().expect("flush keys");
        }
        let status = loop {
            if let Some(status) = child.try_wait().expect("wait for script") {
                break status;
            }
            if started.elapsed() > TIMEOUT {
                child.kill().expect("kill hung script");
                child.wait().expect("reap hung script");
                panic!(
                    "linear {args:?} did not exit within {TIMEOUT:?}:\n{}",
                    shown()
                );
            }
            thread::sleep(Duration::from_millis(5));
        };
        drop(stdin);
        reader.join().expect("screen reader");
        Run {
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            code: status.code().expect("script exited normally"),
            stdout: shown(),
            stderr: String::new(),
            terminal: String::from_utf8_lossy(&screen.lock().expect("screen lock")).into_owned(),
        }
    }
}

/// A `run_tty_with` step: the text to wait for, and the keys to type then,
/// made from the screen so far.
pub type Step<'a> = (&'a str, Box<dyn FnOnce(&str) -> String + 'a>);

/// What a `run_with` callback sees of the running command.
pub struct Output {
    stderr: Arc<Mutex<Vec<u8>>>,
    exited: Arc<AtomicBool>,
}

impl Output {
    /// Waits until stderr holds `needle`, and returns stderr so far. Panics
    /// if the command exits first, or after the run timeout.
    pub fn wait_for_stderr(&self, needle: &str) -> String {
        let started = Instant::now();
        loop {
            let exited = self.exited.load(Ordering::SeqCst);
            let text =
                String::from_utf8_lossy(&self.stderr.lock().expect("output lock")).into_owned();
            if text.contains(needle) {
                return text;
            }
            assert!(
                !exited && started.elapsed() < TIMEOUT,
                "stderr never showed {needle:?}:\n{text}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Visible terminal text, omitting styles, link targets, and erased progress lines.
pub fn plain_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut plain = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // CSI: parameters, then a final byte in @..~.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC: up to BEL or ST.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => {
                // The spinner returns to column zero and erases the current line.
                if chars.clone().take(4).eq("\x1b[2K".chars()) {
                    let line_start = plain.rfind('\n').map_or(0, |newline| newline + 1);
                    plain.truncate(line_start);
                }
            }
            c => plain.push(c),
        }
    }
    plain
}

impl Drop for Cli {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.root) {
            eprintln!("failed to remove sandbox {}: {error}", self.root.display());
        }
    }
}

/// The outcome of one `linear` invocation.
#[derive(Debug)]
pub struct Run {
    pub args: Vec<String>,
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    /// What `run_tty` sent to the terminal, escape sequences included.
    pub terminal: String,
}

impl Run {
    #[track_caller]
    pub fn success(&self) -> &Self {
        assert_eq!(self.code, 0, "expected success\n{self}");
        self
    }

    /// An ordinary runtime failure: status 1. Assert forwarded or cancellation
    /// statuses exactly on `code`.
    #[track_caller]
    pub fn failure(&self) -> &Self {
        assert_eq!(self.code, 1, "expected a runtime failure\n{self}");
        self
    }

    /// Something the command looked up in Linear does not exist: status 3.
    #[track_caller]
    pub fn not_found(&self) -> &Self {
        assert_eq!(self.code, 3, "expected a not-found failure\n{self}");
        self
    }

    /// No usable credentials, or Linear rejected them: status 4.
    #[track_caller]
    pub fn auth_failure(&self) -> &Self {
        assert_eq!(self.code, 4, "expected an authentication failure\n{self}");
        self
    }

    /// Linear could not be reached or could not serve the request: status 5.
    #[track_caller]
    pub fn unavailable(&self) -> &Self {
        assert_eq!(self.code, 5, "expected an unavailable failure\n{self}");
        self
    }

    /// A hook refused the write: status 6.
    #[track_caller]
    pub fn refused(&self) -> &Self {
        assert_eq!(self.code, 6, "expected a hook refusal\n{self}");
        self
    }

    /// A usage error: from clap, or a value the command rejected after
    /// parsing, such as a missing required value: status 2.
    #[track_caller]
    pub fn usage_error(&self) -> &Self {
        assert_eq!(self.code, 2, "expected a usage error\n{self}");
        self
    }

    /// Checks the visible label inside an OSC 8 link, allowing ANSI styling.
    #[track_caller]
    pub fn assert_link_label(&self, url: &str, expected: &str) {
        let (_, link) = self
            .terminal
            .split_once(&format!("\x1b]8;;{url}\x1b\\"))
            .unwrap_or_else(|| panic!("missing link to {url} in {self}"));
        let (label, _) = link.split_once("\x1b]8;;\x1b\\").expect("link closes");
        assert_eq!(plain_text(label.as_bytes()), expected, "{self}");
    }

    #[track_caller]
    pub fn stdout_has(&self, needle: &str) -> &Self {
        assert!(
            self.stdout.contains(needle),
            "stdout lacks {needle:?}\n{self}"
        );
        self
    }

    /// Asserts that stdout ends with `footer` as its last nonempty line,
    /// after a blank line, and holds it only once.
    #[track_caller]
    pub fn ends_with_footer(&self, footer: &str) -> &Self {
        let text = self.stdout.trim_end();
        assert!(
            text.ends_with(&format!("\n\n{footer}")),
            "stdout does not end with {footer:?}\n{self}"
        );
        assert_eq!(
            self.stdout.matches("on Linear:").count(),
            1,
            "more than one footer\n{self}"
        );
        self
    }

    #[track_caller]
    pub fn stderr_has(&self, needle: &str) -> &Self {
        assert!(
            self.stderr.contains(needle),
            "stderr lacks {needle:?}\n{self}"
        );
        self
    }

    #[track_caller]
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|error| panic!("stdout is not JSON: {error}\n{self}"))
    }

    /// The entities of a list command's `--json` output, whatever wrapper surrounds them.
    #[track_caller]
    pub fn json_nodes(&self) -> Vec<Value> {
        super::json::nodes(&self.json())
    }
}

impl std::fmt::Display for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "linear {:?} exited {}\n--- stdout\n{}\n--- stderr\n{}",
            self.args, self.code, self.stdout, self.stderr
        )
    }
}
