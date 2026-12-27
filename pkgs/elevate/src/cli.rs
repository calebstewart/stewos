//! The two command lines: OpenDoas's and run0's.
//!
//! Anything this cannot do is refused with a message, never approximated:
//! a shim that quietly ignores a flag is how a script ends up running as the
//! wrong user.

use crate::proto::{Command, Mode, Stdio};

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Run(Invocation),
    /// `doas -L`: forget the session's kept authorisations.
    Revoke,
    Help,
    Version,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Invocation {
    pub command: Command,
    pub user: Option<String>,
    pub group: Option<String>,
    pub chdir: Option<String>,
    /// `--setenv NAME` (value from our environment) or `--setenv NAME=VALUE`.
    pub setenv: Vec<(String, Option<String>)>,
    /// Forced by `--pty` / `--pipe`; otherwise chosen from the fds.
    pub stdio: Option<Stdio>,
    pub interactive: bool,
}

impl Invocation {
    fn new() -> Self {
        Invocation {
            command: Command::Shell,
            user: None,
            group: None,
            chdir: None,
            setenv: Vec::new(),
            stdio: None,
            interactive: true,
        }
    }
}

pub fn usage(mode: Mode) -> &'static str {
    match mode {
        Mode::Doas => "usage: doas [-Lns] [-u user] command [args]",
        Mode::Run0 => concat!(
            "usage: run0 [options] [command [args]]\n",
            "\n",
            "  -u, --user=USER        run as USER (default root)\n",
            "  -g, --group=GROUP      run with GROUP as the primary group\n",
            "  -D, --chdir=DIR        run in DIR (default the current directory)\n",
            "      --setenv=NAME[=V]  pass NAME (from here, or as V); shown in the prompt\n",
            "      --pty | --pipe     force a pty, or hand over stdin/stdout/stderr\n",
            "      --no-ask-password  fail rather than ask for authentication\n",
            "\n",
            "Without a command, runs USER's login shell. This is StewOS's run0: the\n",
            "command is started by stewos-elevated after polkit names it in the\n",
            "prompt. Other systemd run0 options are not supported; systemd-run\n",
            "itself is still there.",
        ),
    }
}

pub fn parse(mode: Mode, args: &[String]) -> Result<Action, String> {
    match mode {
        Mode::Doas => parse_doas(args),
        Mode::Run0 => parse_run0(args),
    }
}

/// OpenDoas: `doas [-Lns] [-a style] [-C config] [-u user] command [args]`,
/// getopt-style (bundled flags, `-uuser` or `-u user`), options end at the
/// first operand.
fn parse_doas(args: &[String]) -> Result<Action, String> {
    let mut inv = Invocation::new();
    let mut shell = false;
    let mut revoke = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            i += 1;
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            break;
        }
        let flags: Vec<char> = arg[1..].chars().collect();
        let mut j = 0;
        while j < flags.len() {
            match flags[j] {
                'n' => inv.interactive = false,
                's' => shell = true,
                'L' => revoke = true,
                'u' => {
                    let rest: String = flags[j + 1..].iter().collect();
                    let user = if !rest.is_empty() {
                        rest
                    } else {
                        i += 1;
                        args.get(i).cloned().ok_or("option requires an argument -- u")?
                    };
                    inv.user = Some(user);
                    j = flags.len();
                    continue;
                }
                'a' => return Err("-a is not supported: polkit decides how to authenticate".into()),
                'C' => return Err("-C is not supported: there is no doas.conf, polkit decides".into()),
                c => return Err(format!("invalid option -- {c}\n{}", usage(Mode::Doas))),
            }
            j += 1;
        }
        i += 1;
    }
    let rest = &args[i..];
    if revoke {
        return Ok(Action::Revoke);
    }
    match (shell, rest.is_empty()) {
        (true, true) => inv.command = Command::Shell,
        (false, false) => inv.command = Command::Argv(rest.to_vec()),
        _ => return Err(usage(Mode::Doas).into()),
    }
    Ok(Action::Run(inv))
}

/// run0's own options, the subset StewOS implements. Options end at the
/// first operand, as run0's do.
fn parse_run0(args: &[String]) -> Result<Action, String> {
    let mut inv = Invocation::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            i += 1;
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            break;
        }

        // The option's name and, if it was given as --name=value or -xvalue,
        // its value.
        let (name, inline) = if let Some(long) = arg.strip_prefix("--") {
            match long.split_once('=') {
                Some((n, v)) => (format!("--{n}"), Some(v.to_string())),
                None => (arg.clone(), None),
            }
        } else if arg.len() > 2 {
            (arg[..2].to_string(), Some(arg[2..].to_string()))
        } else {
            (arg.clone(), None)
        };
        let value = |i: &mut usize| -> Result<String, String> {
            if let Some(v) = inline.clone() {
                return Ok(v);
            }
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or_else(|| format!("option {name} requires an argument"))
        };
        let flag = |inline: &Option<String>| -> Result<(), String> {
            match inline {
                Some(_) => Err(format!("option {name} takes no argument")),
                None => Ok(()),
            }
        };

        match name.as_str() {
            "-u" | "--user" => inv.user = Some(value(&mut i)?),
            "-g" | "--group" => inv.group = Some(value(&mut i)?),
            "-D" | "--chdir" => inv.chdir = Some(value(&mut i)?),
            "--setenv" => {
                let v = value(&mut i)?;
                let (n, val) = match v.split_once('=') {
                    Some((n, val)) => (n.to_string(), Some(val.to_string())),
                    None => (v, None),
                };
                if !valid_env_name(&n) {
                    return Err(format!("invalid environment variable name: {n}"));
                }
                inv.setenv.push((n, val));
            }
            "--pty" => {
                flag(&inline)?;
                inv.stdio = Some(Stdio::Pty)
            }
            "--pipe" => {
                flag(&inline)?;
                inv.stdio = Some(Stdio::Pipe)
            }
            "--no-ask-password" => {
                flag(&inline)?;
                inv.interactive = false
            }
            "-h" | "--help" => return Ok(Action::Help),
            "--version" => return Ok(Action::Version),
            _ => {
                return Err(format!(
                    "{name} is not supported by StewOS's run0; systemd-run is still available"
                ))
            }
        }
        i += 1;
    }
    let rest = &args[i..];
    if !rest.is_empty() {
        inv.command = Command::Argv(rest.to_vec());
    }
    Ok(Action::Run(inv))
}

pub fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    fn run(mode: Mode, s: &[&str]) -> Invocation {
        match parse(mode, &args(s)).unwrap() {
            Action::Run(inv) => inv,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn doas_command() {
        let inv = run(Mode::Doas, &["nixos-rebuild", "switch", "-u", "x"]);
        assert_eq!(inv.command, Command::Argv(args(&["nixos-rebuild", "switch", "-u", "x"])));
        assert_eq!(inv.user, None);
        assert!(inv.interactive);
    }

    #[test]
    fn doas_options() {
        let inv = run(Mode::Doas, &["-nu", "postgres", "psql"]);
        assert_eq!(inv.user.as_deref(), Some("postgres"));
        assert!(!inv.interactive);
        let inv = run(Mode::Doas, &["-upostgres", "--", "-weird"]);
        assert_eq!(inv.user.as_deref(), Some("postgres"));
        assert_eq!(inv.command, Command::Argv(args(&["-weird"])));
        assert_eq!(run(Mode::Doas, &["-s"]).command, Command::Shell);
        assert_eq!(parse(Mode::Doas, &args(&["-L"])).unwrap(), Action::Revoke);
    }

    #[test]
    fn doas_refuses() {
        assert!(parse(Mode::Doas, &args(&[])).is_err());
        assert!(parse(Mode::Doas, &args(&["-s", "ls"])).is_err());
        assert!(parse(Mode::Doas, &args(&["-u"])).is_err());
        assert!(parse(Mode::Doas, &args(&["-C", "/etc/doas.conf"])).is_err());
        assert!(parse(Mode::Doas, &args(&["-x", "ls"])).is_err());
    }

    #[test]
    fn run0_options() {
        let inv = run(
            Mode::Run0,
            &["-u", "postgres", "--group=wheel", "-D/tmp", "--setenv=A=1", "--setenv", "TERM", "--pipe", "--no-ask-password", "psql", "-u", "x"],
        );
        assert_eq!(inv.user.as_deref(), Some("postgres"));
        assert_eq!(inv.group.as_deref(), Some("wheel"));
        assert_eq!(inv.chdir.as_deref(), Some("/tmp"));
        assert_eq!(inv.setenv, vec![("A".into(), Some("1".into())), ("TERM".into(), None)]);
        assert_eq!(inv.stdio, Some(Stdio::Pipe));
        assert!(!inv.interactive);
        assert_eq!(inv.command, Command::Argv(args(&["psql", "-u", "x"])));
        assert_eq!(run(Mode::Run0, &[]).command, Command::Shell);
    }

    #[test]
    fn run0_refuses() {
        assert!(parse(Mode::Run0, &args(&["--empower"])).is_err());
        assert!(parse(Mode::Run0, &args(&["--unit=x", "ls"])).is_err());
        assert!(parse(Mode::Run0, &args(&["--property=User=root", "ls"])).is_err());
        assert!(parse(Mode::Run0, &args(&["--pty=yes"])).is_err());
        assert!(parse(Mode::Run0, &args(&["--setenv=1A=x"])).is_err());
        assert!(parse(Mode::Run0, &args(&["-u"])).is_err());
    }
}
