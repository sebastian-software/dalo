//! Interpreters that run inline code from an argument (`python -c`,
//! `node -e`, `deno eval`, `cmd /c`, ...): like a shell's `-c` script, the
//! code is opaque to the audit.

/// An interpreter whose inline-code options make it opaque.
struct Interpreter {
    /// Short option letters that run the next argument (or the rest of the
    /// cluster) as code.
    script_letters: &'static str,
    /// Short option letters that take a value (the rest of the cluster, or
    /// the next argument when it is last).
    value_letters: &'static str,
    /// Short option letters that end the interpreter's options: the rest
    /// belongs to the program they name (`python -m module ...`).
    stop_letters: &'static str,
    /// Short option letters known to take no value.
    flag_letters: &'static str,
    /// Long options that run code (`--eval`).
    long_script: &'static [&'static str],
    /// Long options that take the next argument (`--require m`).
    long_values: &'static [&'static str],
    /// Long options known to take no value; any other long option might
    /// take the next argument.
    long_flags: &'static [&'static str],
    /// Subcommands (the first operand) that run code (`deno eval`).
    script_subcommands: &'static [&'static str],
}

const fn interpreter_spec() -> Interpreter {
    Interpreter {
        script_letters: "",
        value_letters: "",
        stop_letters: "",
        flag_letters: "",
        long_script: &[],
        long_values: &[],
        long_flags: &[],
        script_subcommands: &[],
    }
}

const PYTHON: Interpreter = Interpreter {
    script_letters: "c",
    value_letters: "WX",
    stop_letters: "m",
    flag_letters: "bBdEhiIOPqRsSuvVx?0123456789.",
    long_values: &["--check-hash-based-pycs"],
    long_flags: &[
        "--help",
        "--help-env",
        "--help-xoptions",
        "--help-all",
        "--version",
    ],
    ..interpreter_spec()
};

const NODE: Interpreter = Interpreter {
    script_letters: "ep",
    value_letters: "rC",
    flag_letters: "chiv",
    long_script: &["--eval", "--print"],
    long_values: &[
        "--require",
        "--import",
        "--loader",
        "--experimental-loader",
        "--conditions",
        "--input-type",
        "--title",
        "--env-file",
    ],
    long_flags: &[
        "--check",
        "--interactive",
        "--version",
        "--help",
        "--enable-source-maps",
        "--no-warnings",
        "--no-deprecation",
        "--trace-warnings",
        "--experimental-vm-modules",
        "--watch",
        "--inspect",
        "--inspect-brk",
        "--expose-gc",
        "--preserve-symlinks",
    ],
    ..interpreter_spec()
};

const BUN: Interpreter = Interpreter {
    script_letters: "ep",
    value_letters: "r",
    long_script: &["--eval", "--print"],
    long_values: &["--preload", "--cwd", "--env-file", "--config"],
    long_flags: &["--bun", "--watch", "--hot", "--silent", "--smol"],
    ..interpreter_spec()
};

const DENO: Interpreter = Interpreter {
    flag_letters: "qA",
    long_flags: &["--quiet", "--unstable"],
    script_subcommands: &["eval"],
    ..interpreter_spec()
};

// A letter missing from both the value and the flag letters is unknown:
// an inline-code option after it is still found (fail closed). Letters
// with an optional attached value (`ruby -x[dir]`, `perl -l[octal]`) are
// left unknown on purpose.

const RUBY: Interpreter = Interpreter {
    script_letters: "e",
    value_letters: "ICEr",
    flag_letters: "acdhlnpsSvwWy",
    long_flags: &[
        "--version",
        "--verbose",
        "--help",
        "--disable-gems",
        "--jit",
    ],
    long_values: &["--encoding"],
    ..interpreter_spec()
};

const PERL: Interpreter = Interpreter {
    script_letters: "eE",
    value_letters: "I",
    flag_letters: "acfhnpsStTuUvwWX",
    ..interpreter_spec()
};

const PHP: Interpreter = Interpreter {
    script_letters: "rBRE",
    value_letters: "cdzt",
    stop_letters: "f",
    flag_letters: "aChHiqlmnsvwe",
    long_script: &["--process-begin", "--process-code", "--process-end"],
    long_values: &["--php-ini", "--define", "--zend-extension"],
    long_flags: &["--no-php-ini", "--info", "--modules", "--version", "--help"],
    ..interpreter_spec()
};

const LUA: Interpreter = Interpreter {
    script_letters: "e",
    value_letters: "l",
    flag_letters: "iEvW",
    ..interpreter_spec()
};

const RSCRIPT: Interpreter = Interpreter {
    script_letters: "e",
    long_flags: &["--vanilla", "--verbose", "--default-packages", "--version"],
    ..interpreter_spec()
};

const OSASCRIPT: Interpreter = Interpreter {
    script_letters: "e",
    value_letters: "l",
    ..interpreter_spec()
};

/// Whether `program` is a Python launcher: `python`, `python3`,
/// `python3.12`, `pythonw`, `pypy3`, `py`.
fn is_python(program: &str) -> bool {
    if program == "py" {
        return true;
    }
    ["python", "pypy"].iter().any(|prefix| {
        program.strip_prefix(prefix).is_some_and(|version| {
            let version = version.strip_suffix('w').unwrap_or(version);
            version
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.')
        })
    })
}

fn interpreter(program: &str) -> Option<&'static Interpreter> {
    if is_python(program) {
        return Some(&PYTHON);
    }
    Some(match program {
        "node" | "nodejs" => &NODE,
        "bun" => &BUN,
        "deno" => &DENO,
        "ruby" | "jruby" | "truffleruby" => &RUBY,
        "perl" => &PERL,
        "php" => &PHP,
        "lua" | "luajit" => &LUA,
        "rscript" => &RSCRIPT,
        "osascript" => &OSASCRIPT,
        _ => return None,
    })
}

/// The inline code an interpreter runs, as the launcher suffix (`-c`,
/// `--eval`, `eval`) and the matched arguments (the option and its code);
/// `None` when the interpreter runs a file or `program` is no interpreter
/// this table knows. `program` is the normalized basename.
pub(super) fn inline_code(program: &str, args: &[String]) -> Option<(String, Vec<String>)> {
    match program {
        "cmd" => return cmd_command(args),
        "powershell" | "pwsh" => return powershell_command(program, args),
        _ => {}
    }
    scan(interpreter(program)?, args)
}

/// The getopt-style scan of an interpreter's leading options. An unknown
/// option may take the next argument: when an inline-code option follows
/// later, the unknown option is the finding (fail closed).
fn scan(spec: &Interpreter, args: &[String]) -> Option<(String, Vec<String>)> {
    let mut index = 0;
    // The last unknown option that may have taken the next argument.
    let mut unknown: Option<&str> = None;
    let operand = |index: usize, unknown: Option<&str>| {
        let unknown = unknown?;
        args[index..]
            .iter()
            .any(|later| is_script_option(spec, later))
            .then(|| (unknown.to_owned(), vec![unknown.to_owned()]))
    };
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--" || arg == "-" {
            return operand(index, unknown);
        }
        if arg.starts_with("--") {
            let (name, inline) = match arg.split_once('=') {
                Some((name, _)) => (name, true),
                None => (arg, false),
            };
            if spec.long_script.contains(&name) {
                let mut found = vec![arg.to_owned()];
                if !inline {
                    found.extend(args.get(index + 1).cloned());
                }
                return Some((name.to_owned(), found));
            }
            if !inline && spec.long_values.contains(&name) {
                index += 2;
                unknown = None;
            } else {
                index += 1;
                unknown = (!inline && !spec.long_flags.contains(&name)).then_some(arg);
            }
            continue;
        }
        let Some(letters) = arg.strip_prefix('-') else {
            // The first operand: a script file, or a code subcommand.
            if spec.script_subcommands.contains(&arg) {
                let mut found = vec![arg.to_owned()];
                found.extend(args.get(index + 1).cloned());
                return Some((arg.to_owned(), found));
            }
            return operand(index, unknown);
        };
        let mut used = 1;
        let mut cluster_unknown = None;
        for (position, letter) in letters.char_indices() {
            let rest = &letters[position + letter.len_utf8()..];
            if spec.script_letters.contains(letter) {
                let mut found = vec![arg.to_owned()];
                if rest.is_empty() {
                    found.extend(args.get(index + 1).cloned());
                }
                return Some((format!("-{letter}"), found));
            }
            if spec.stop_letters.contains(letter) {
                return operand(index, unknown.or(cluster_unknown));
            }
            if spec.value_letters.contains(letter) {
                if rest.is_empty() {
                    used = 2;
                }
                break;
            }
            if !spec.flag_letters.contains(letter) {
                // Unknown: it might take a value, but a later letter might
                // still run code; keep scanning the cluster.
                cluster_unknown = Some(arg);
            }
        }
        unknown = cluster_unknown;
        index += used;
    }
    None
}

/// Whether `arg` runs code: a `-` cluster with a script letter or a long
/// script option.
fn is_script_option(spec: &Interpreter, arg: &str) -> bool {
    if arg.starts_with("--") {
        let name = arg.split_once('=').map_or(arg, |(name, _)| name);
        return spec.long_script.contains(&name);
    }
    arg.strip_prefix('-').is_some_and(|letters| {
        letters
            .chars()
            .any(|letter| spec.script_letters.contains(letter))
    })
}

/// `cmd /c ...`, `/k` or `/r`: the rest of the command line is a command
/// string cmd parses itself (`&`, `|`, `%VAR%`), opaque like `sh -c`.
fn cmd_command(args: &[String]) -> Option<(String, Vec<String>)> {
    for (index, arg) in args.iter().enumerate() {
        let lower = arg.to_ascii_lowercase();
        let Some(switch) = lower.strip_prefix('/') else {
            return None;
        };
        if let Some(letter) = switch
            .chars()
            .next()
            .filter(|letter| "ckr".contains(*letter))
        {
            return Some((format!("/{letter}"), args[index..].to_vec()));
        }
    }
    None
}

/// PowerShell parameters that take a value, as `(name, shortest prefix)`.
const POWERSHELL_VALUES: &[(&str, usize)] = &[
    ("executionpolicy", 2),
    ("ep", 2),
    ("windowstyle", 1),
    ("outputformat", 1),
    ("inputformat", 2),
    ("configurationname", 4),
    ("workingdirectory", 2),
    ("wd", 2),
    ("version", 1),
    ("psconsolefile", 2),
    ("settingsfile", 2),
    ("custompipename", 2),
];

/// PowerShell's `-Command` (`-c`) and `-EncodedCommand` (`-e`, `-ec`), in
/// any case and abbreviation, with `-`, `--` or `/`. Windows PowerShell
/// (`powershell`) also runs a leading operand as a command; `-File` (`-f`)
/// ends the parameters.
fn powershell_command(program: &str, args: &[String]) -> Option<(String, Vec<String>)> {
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let lower = arg.to_ascii_lowercase();
        let name = lower
            .strip_prefix("--")
            .or_else(|| lower.strip_prefix('-'))
            .or_else(|| lower.strip_prefix('/'));
        let Some(name) = name else {
            // An operand: Windows PowerShell runs it as a command, pwsh as
            // a script file.
            return (program == "powershell")
                .then(|| ("-command".to_owned(), args[index..].to_vec()));
        };
        let name = name.split_once(':').map_or(name, |(name, _)| name);
        let is = |full: &str, shortest: usize| name.len() >= shortest && full.starts_with(name);
        if is("command", 1) || is("encodedcommand", 1) || name == "ec" {
            return Some((format!("-{name}"), args[index..].to_vec()));
        }
        if is("file", 1) {
            return None;
        }
        let takes_value = POWERSHELL_VALUES
            .iter()
            .any(|(full, shortest)| is(full, *shortest));
        index += if takes_value && !lower.contains(':') {
            2
        } else {
            1
        };
    }
    None
}
