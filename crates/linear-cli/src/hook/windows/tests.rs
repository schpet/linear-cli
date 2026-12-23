use std::ffi::OsString;
use std::fs;

use super::*;

fn interpreter(line: &str) -> (String, Vec<String>) {
    let Interpreter { tool, args } = parse(line).unwrap_or_else(|error| panic!("{line}: {error}"));
    (tool, args)
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

#[test]
fn parses_the_portable_forms() {
    for (line, tool, args) in [
        ("#!/usr/bin/env node", "node", words(&[])),
        (
            "#!/usr/bin/env -S deno run --quiet",
            "deno",
            words(&["run", "--quiet"]),
        ),
        (
            "#!/usr/bin/env -S deno run --quiet --allow-env",
            "deno",
            words(&["run", "--quiet", "--allow-env"]),
        ),
        ("#! /usr/bin/env\tpython3.12", "python3.12", words(&[])),
        ("#!/bin/env node.exe", "node.exe", words(&[])),
        ("#!/bin/sh", "sh", words(&[])),
        ("#!/bin/sh -e", "sh", words(&["-e"])),
        ("#!/usr/bin/perl -w", "perl", words(&["-w"])),
        ("#!/usr/local/bin/g++", "g++", words(&[])),
        (
            "#!/usr/bin/env -S node --max-old-space-size=4096",
            "node",
            words(&["--max-old-space-size=4096"]),
        ),
    ] {
        assert_eq!(interpreter(line), (tool.to_owned(), args), "{line}");
    }
}

#[test]
fn refuses_lines_that_differ_on_unix() {
    for line in [
        "#!",
        "#!   ",
        "#!/usr/bin/env",
        "#!/usr/bin/env -S",
        // Linux would look for a program named `node --flag`.
        "#!/usr/bin/env node --flag",
        "#!/usr/bin/env -i node",
        "#!/usr/bin/env FOO=1 node",
        "#!/usr/bin/env ./node",
        "#!/usr/bin/env -S node 'quoted arg'",
        "#!/usr/bin/env -S node $HOME",
        "#!/usr/bin/env -S node --x=\\n",
        "#!/usr/bin/env -S node # comment",
        "#!node",
        "#!/opt/homebrew/bin/node",
        "#!/usr/bin/lib/node",
        "#!C:\\Tools\\node.exe",
        // Linux passes `-e -u` to sh as one argument.
        "#!/bin/sh -e -u",
        "#!/usr/bin/env -S node --flag\u{0}",
        "#!/usr/bin/env -S node caf\u{e9}",
    ] {
        assert!(parse(line).is_err(), "{line:?} parsed");
    }
}

#[test]
fn names_the_problem() {
    assert_eq!(
        parse("#!").expect_err("no interpreter"),
        "its `#!` line names no interpreter"
    );
    assert_eq!(
        parse("#!/usr/bin/env node --flag").expect_err("needs -S"),
        "`#!/usr/bin/env node --flag` is not a `#!` line linear can run on Windows"
    );
}

#[test]
fn looks_up_the_executable_once() {
    let node = Interpreter {
        tool: "node".to_owned(),
        args: Vec::new(),
    };
    assert_eq!(node.file_name(), "node.exe");
    let named = Interpreter {
        tool: "node.EXE".to_owned(),
        args: Vec::new(),
    };
    assert_eq!(named.file_name(), "node.EXE");
    let versioned = Interpreter {
        tool: "python3.12".to_owned(),
        args: Vec::new(),
    };
    assert_eq!(versioned.file_name(), "python3.12.exe");
}

fn classified(contents: &[u8]) -> Result<Launch, String> {
    let dir = tempfile::tempdir().expect("temp dir");
    let program = dir.path().join("run");
    fs::write(&program, contents).expect("write program");
    classify(&program)
}

fn node(args: &[&str]) -> Result<Launch, String> {
    Ok(Launch::Interpreter(Interpreter {
        tool: "node".to_owned(),
        args: words(args),
    }))
}

#[test]
fn reads_the_first_line_of_a_script() {
    assert_eq!(
        classified(b"#!/usr/bin/env node\nconsole.log(1)\n"),
        node(&[])
    );
    assert_eq!(
        classified(b"#!/usr/bin/env -S node --no-warnings\r\nconsole.log(1)\r\n"),
        node(&["--no-warnings"])
    );
    assert_eq!(classified(b"#!/usr/bin/env node"), node(&[]));
    // Only the first line is read: the rest may be anything.
    assert_eq!(classified(b"#!/usr/bin/env node\n\xff\xfe\0"), node(&[]));
}

#[test]
fn starts_a_file_without_a_shebang_directly() {
    assert_eq!(classified(b"console.log(1)\n"), Ok(Launch::Direct));
    assert_eq!(classified(b""), Ok(Launch::Direct));
    assert_eq!(classified(b"#"), Ok(Launch::Direct));
    // A byte-order mark hides the `#!` from Unix too.
    assert_eq!(
        classified(b"\xef\xbb\xbf#!/usr/bin/env node\n"),
        Ok(Launch::Direct)
    );
    assert_eq!(classified(b"MZ\x90\0binary"), Ok(Launch::Direct));
}

#[test]
fn starts_native_programs_directly_without_reading_them() {
    let dir = tempfile::tempdir().expect("temp dir");
    for name in ["run.exe", "RUN.CMD", "run.Bat", "run.com"] {
        let program = dir.path().join(name);
        fs::write(&program, "#!/usr/bin/env node\n").expect("write program");
        assert_eq!(classify(&program), Ok(Launch::Direct), "{name}");
    }
    // Windows may find a missing program with `.exe` appended.
    assert_eq!(classify(&dir.path().join("missing")), Ok(Launch::Direct));
}

#[test]
fn accepts_only_what_linux_reads_of_the_shebang_line() {
    // A `#!` line of `len` bytes, `#!` included, then `ending` and a body.
    let script = |len: usize, ending: &[u8]| {
        let mut bytes = b"#!/usr/bin/env -S node ".to_vec();
        bytes.resize(len, b'a');
        bytes.extend_from_slice(ending);
        bytes.extend_from_slice(b"console.log(1)\n");
        bytes
    };
    let too_long =
        Err("its `#!` line is longer than the 255 bytes of it that Linux reads".to_owned());
    for ending in [&b"\n"[..], b"\r\n"] {
        assert!(
            matches!(classified(&script(255, ending)), Ok(Launch::Interpreter(_))),
            "{ending:?}"
        );
        assert_eq!(classified(&script(256, ending)), too_long, "{ending:?}");
    }
    let mut endless = b"#!/usr/bin/env -S node ".to_vec();
    endless.resize(5000, b'a');
    assert_eq!(classified(&endless), too_long);
}

#[test]
fn refuses_a_shebang_that_is_not_utf8() {
    assert_eq!(
        classified(b"#!/usr/bin/env -S node \xff\n"),
        Err("its `#!` line is not UTF-8".to_owned())
    );
}

fn joined(dirs: &[&Path]) -> OsString {
    std::env::join_paths(dirs).expect("join PATH")
}

#[test]
fn finds_the_interpreter_in_path_order() {
    let first = tempfile::tempdir().expect("temp dir");
    let second = tempfile::tempdir().expect("temp dir");
    fs::write(second.path().join("node.exe"), "").expect("write node");
    let path = joined(&[first.path(), second.path()]);
    assert_eq!(
        resolve("node.exe", Some(&path)),
        Ok(Some(second.path().join("node.exe")))
    );
    fs::write(first.path().join("node.exe"), "").expect("write node");
    assert_eq!(
        resolve("node.exe", Some(&path)),
        Ok(Some(first.path().join("node.exe")))
    );
}

#[test]
fn searches_only_absolute_directories() {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::create_dir(dir.path().join("node.exe")).expect("directory named like the tool");
    let file = dir.path().join("file");
    fs::write(&file, "").expect("write file");
    let path = joined(&[
        Path::new("relative"),
        Path::new("."),
        dir.path(),
        file.as_path(),
    ]);
    assert_eq!(resolve("node.exe", Some(&path)), Ok(None));
    assert_eq!(resolve("node.exe", None), Ok(None));
}
