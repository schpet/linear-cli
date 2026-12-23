//! Starting a hook's program on Windows, which does not read `#!` lines. A
//! script's `#!` line is read here instead, as Git for Windows and the
//! Python launcher read it, and the interpreter it names is found on `PATH`
//! as `<name>.exe`. Native programs (`.exe`, `.com`, `.bat`, `.cmd`) start
//! directly.
//!
//! Only lines that mean the same on Linux and macOS are accepted, so a hook
//! that runs here runs for Unix users too: `/usr/bin/env TOOL`,
//! `/usr/bin/env -S TOOL ARG…`, and `TOOL` in `/bin/`, `/usr/bin/` or
//! `/usr/local/bin/` with at most one argument. Unlike Git for Windows, the
//! arguments are passed on.
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

/// The most of a `#!` line Linux reads, `#!` included: its 256-byte buffer
/// keeps the last byte for a NUL, and a longer line loses arguments there.
const LINE_LIMIT: usize = 255;

/// How much of a script is read for its `#!` line: more than the longest
/// line accepted, with its line ending.
const READ_LIMIT: u64 = 512;

/// How to start a hook's program.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Launch {
    /// Start the program itself.
    Direct,
    /// Start the interpreter its `#!` line names, with the program's path
    /// after the line's arguments.
    Interpreter(Interpreter),
}

/// What a `#!` line names.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Interpreter {
    /// As the line spells it, such as `node`.
    pub tool: String,
    pub args: Vec<String>,
}

impl Interpreter {
    /// The file looked up on `PATH`: `node.exe` for `node` or `node.exe`.
    pub fn file_name(&self) -> String {
        if extension_is(&self.tool, "exe") {
            self.tool.clone()
        } else {
            format!("{}.exe", self.tool)
        }
    }
}

/// How to start `program`. A native program starts directly, as does a
/// file without a `#!` line, which Windows then reports it cannot run, and
/// a missing file, which Windows may find with `.exe` appended. The error
/// says what is wrong with the file or its `#!` line.
pub(super) fn classify(program: &Path) -> Result<Launch, String> {
    let native = program
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| {
            ["exe", "com", "bat", "cmd"]
                .iter()
                .any(|native| extension.eq_ignore_ascii_case(native))
        });
    if native {
        return Ok(Launch::Direct);
    }
    let file = match File::open(program) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Launch::Direct),
        Err(error) => return Err(format!("cannot read it: {error}")),
    };
    let mut line = Vec::new();
    BufReader::new(file.take(READ_LIMIT))
        .read_until(b'\n', &mut line)
        .map_err(|error| format!("cannot read it: {error}"))?;
    if !line.starts_with(b"#!") {
        return Ok(Launch::Direct);
    }
    let line = line.strip_suffix(b"\n").unwrap_or(&line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.len() > LINE_LIMIT {
        return Err(format!(
            "its `#!` line is longer than the {LINE_LIMIT} bytes of it that Linux reads"
        ));
    }
    let line = std::str::from_utf8(line).map_err(|_| "its `#!` line is not UTF-8".to_owned())?;
    parse(line).map(Launch::Interpreter)
}

/// The interpreter a `#!` line names, from the portable forms only.
pub(super) fn parse(line: &str) -> Result<Interpreter, String> {
    let unsupported = || format!("`{line}` is not a `#!` line linear can run on Windows");
    let rest = line.strip_prefix("#!").ok_or_else(unsupported)?;
    if rest.chars().any(|c| c.is_control() && c != '\t') {
        return Err("its `#!` line holds a control character".to_owned());
    }
    let mut words = rest.split([' ', '\t']).filter(|word| !word.is_empty());
    let command = words
        .next()
        .ok_or_else(|| "its `#!` line names no interpreter".to_owned())?;
    let (tool, args) = if matches!(command, "/usr/bin/env" | "/bin/env") {
        let first = words.next().ok_or_else(unsupported)?;
        let split = first == "-S";
        let tool = if split {
            words.next().ok_or_else(unsupported)?
        } else {
            first
        };
        let args = words.collect::<Vec<_>>();
        // Without -S, Linux passes `TOOL ARG` to env as one name.
        if !split && !args.is_empty() {
            return Err(unsupported());
        }
        (tool, args)
    } else {
        let tool = ["/usr/local/bin/", "/usr/bin/", "/bin/"]
            .iter()
            .find_map(|dir| command.strip_prefix(dir))
            .ok_or_else(unsupported)?;
        let args = words.collect::<Vec<_>>();
        // Linux passes everything after the interpreter as one argument.
        if args.len() > 1 {
            return Err(unsupported());
        }
        (tool, args)
    };
    if !tool_name(tool) || !args.iter().all(|arg| plain(arg)) {
        return Err(unsupported());
    }
    Ok(Interpreter {
        tool: tool.to_owned(),
        args: args.into_iter().map(str::to_owned).collect(),
    })
}

/// The first of `PATH`'s absolute directories holding `file_name`, or
/// `None`. Relative entries, the current directory among them, are never
/// searched. Fails on a candidate that cannot be checked.
pub(super) fn resolve(file_name: &str, path: Option<&OsStr>) -> Result<Option<PathBuf>, String> {
    for dir in path.into_iter().flat_map(std::env::split_paths) {
        if !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join(file_name);
        // Not followed: an app execution alias is a link to a program.
        match std::fs::symlink_metadata(&candidate) {
            Ok(metadata) if !metadata.is_dir() => return Ok(Some(candidate)),
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(error) => return Err(format!("cannot check {}: {error}", candidate.display())),
        }
    }
    Ok(None)
}

/// A program name: a letter or digit, then letters, digits, `.`, `_`, `+`
/// or `-`, as in `node`, `python3.12` or `g++`.
fn tool_name(word: &str) -> bool {
    let mut chars = word.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// An argument with nothing a shell or `env -S` would treat specially.
fn plain(word: &str) -> bool {
    word.chars()
        .all(|c| c.is_ascii_graphic() && !matches!(c, '\'' | '"' | '\\' | '$' | '`' | '#'))
}

fn extension_is(name: &str, extension: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|actual| actual.eq_ignore_ascii_case(extension))
}

#[cfg(test)]
mod tests;
