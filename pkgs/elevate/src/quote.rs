//! How a command is written in the polkit prompt.
//!
//! The line has to be read by a person deciding whether to give root to it,
//! so nothing in an argument may hide or disguise another part of it: no
//! control characters (a newline that starts a fake second line, an escape
//! sequence), no bidi overrides or zero-width characters that make
//! `/etc/hosts\u{202e}txt.` read as `/etc/hosts.txt`, no right-to-left
//! letters that reorder their neighbours, no blanks that are not a space, no
//! combining marks stacked on a slash, no `а` that is not an `a`.
//!
//! Rather than a table of the Unicode that is dangerous (which would always
//! be one release behind), everything outside printable ASCII is escaped:
//! `\uXXXX` says exactly which code point it is. A run of three or more
//! spaces is escaped too, so a column of blanks cannot push the rest of an
//! argument off the edge of a dialog. The result is still valid to paste
//! into bash or zsh and names exactly the bytes that will run. Nothing is
//! truncated.

/// One argument, quoted for a POSIX shell.
pub fn quote(arg: &str) -> String {
    // `#` starts a comment only at the start of a word.
    if !arg.is_empty() && !arg.starts_with('#') && arg.chars().all(|c| is_bare(c) || c == '#') {
        return arg.to_string();
    }
    if !needs_escape(arg) {
        return format!("'{}'", arg.replace('\'', r"'\''"));
    }
    let chars: Vec<char> = arg.chars().collect();
    let mut out = String::from("$'");
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == ' ' {
            let run = chars[i..].iter().take_while(|&&c| c == ' ').count();
            if run >= SPACE_RUN {
                out.push_str(&r"\x20".repeat(run));
            } else {
                out.push_str(&" ".repeat(run));
            }
            i += run;
            continue;
        }
        match c {
            '\\' => out.push_str(r"\\"),
            '\'' => out.push_str(r"\'"),
            '\n' => out.push_str(r"\n"),
            '\t' => out.push_str(r"\t"),
            '\r' => out.push_str(r"\r"),
            c if !printable(c) => {
                let n = c as u32;
                if n < 0x80 {
                    out.push_str(&format!(r"\x{n:02x}"));
                } else if n <= 0xffff {
                    out.push_str(&format!(r"\u{n:04x}"));
                } else {
                    out.push_str(&format!(r"\U{n:08x}"));
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    out.push('\'');
    out
}

/// An argv, quoted and joined with spaces.
pub fn quote_argv<S: AsRef<str>>(argv: &[S]) -> String {
    argv.iter()
        .map(|a| quote(a.as_ref()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Free text (a directory, a process name) for a detail line: the same
/// escaping, without quotes around something harmless.
pub fn display(text: &str) -> String {
    if needs_escape(text) {
        quote(text)
    } else {
        text.to_string()
    }
}

/// Spaces in a row from which they are written as `\x20`.
const SPACE_RUN: usize = 3;

/// Characters that need no quoting at all.
fn is_bare(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c)
}

/// Printable ASCII, the only thing written as itself.
fn printable(c: char) -> bool {
    (' '..='~').contains(&c)
}

/// Whether the text needs the `$'...'` form.
fn needs_escape(text: &str) -> bool {
    !text.chars().all(printable) || text.contains(&" ".repeat(SPACE_RUN))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_stay_bare() {
        assert_eq!(quote("switch"), "switch");
        assert_eq!(quote("--flake=/home/caleb/git/stewos#framework13"), "--flake=/home/caleb/git/stewos#framework13");
        assert_eq!(quote("#x"), "'#x'");
        assert_eq!(quote("/etc/nixos/configuration.nix"), "/etc/nixos/configuration.nix");
    }

    #[test]
    fn spaces_and_quotes_are_single_quoted() {
        assert_eq!(quote("my file"), "'my file'");
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(quote(""), "''");
        assert_eq!(quote("$(reboot)"), "'$(reboot)'");
    }

    #[test]
    fn controls_are_escaped() {
        assert_eq!(quote("a\nb"), r"$'a\nb'");
        assert_eq!(quote("\x1b[2J"), r"$'\x1b[2J'");
        assert_eq!(quote("x\x7f"), r"$'x\x7f'");
        assert_eq!(quote("\u{85}"), r"$'\u0085'");
        assert_eq!(quote("it's\n"), r"$'it\'s\n'");
        assert_eq!(quote("a\\b\t"), r"$'a\\b\t'");
    }

    #[test]
    fn invisible_characters_are_escaped() {
        assert_eq!(quote("/etc/hosts\u{202e}txt."), r"$'/etc/hosts\u202etxt.'");
        assert_eq!(quote("r\u{200b}m"), r"$'r\u200bm'");
        assert_eq!(quote("\u{feff}ls"), r"$'\ufeffls'");
        assert_eq!(quote("x\u{e0041}"), r"$'x\U000e0041'");
        assert_eq!(quote("a\u{2028}b"), r"$'a\u2028b'");
    }

    #[test]
    fn everything_outside_ascii_is_escaped() {
        assert_eq!(quote("naïve"), r"$'na\u00efve'");
        // Cyrillic а in place of a Latin a.
        assert_eq!(quote("/etc/p\u{430}sswd"), r"$'/etc/p\u0430sswd'");
        // right-to-left letters, a no-break space, a combining mark.
        assert_eq!(quote("\u{5d0}b"), r"$'\u05d0b'");
        assert_eq!(quote("a\u{a0}b"), r"$'a\u00a0b'");
        assert_eq!(quote("/\u{338}"), r"$'/\u0338'");
    }

    #[test]
    fn long_runs_of_spaces_are_counted() {
        assert_eq!(quote("a  b"), "'a  b'");
        assert_eq!(quote("a    b"), r"$'a\x20\x20\x20\x20b'");
        assert_eq!(display("/tmp/a   b"), r"$'/tmp/a\x20\x20\x20b'");
    }

    #[test]
    fn argv_is_joined() {
        assert_eq!(
            quote_argv(&["/run/current-system/sw/bin/tee", "/etc/my hosts"]),
            "/run/current-system/sw/bin/tee '/etc/my hosts'"
        );
    }

    #[test]
    fn display_only_quotes_when_it_must() {
        assert_eq!(display("/home/caleb/my dir"), "/home/caleb/my dir");
        assert_eq!(display("zsh\x1b]0;"), r"$'zsh\x1b]0;'");
    }
}
