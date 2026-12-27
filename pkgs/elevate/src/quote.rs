//! How a command is written in the polkit prompt.
//!
//! The line has to be read by a person deciding whether to give root to it,
//! so nothing in an argument may hide or disguise another part of it: no
//! control characters (a newline that starts a fake second line, an escape
//! sequence), no bidi overrides or zero-width characters that make
//! `/etc/hosts\u{202e}txt.` read as `/etc/hosts.txt`. Anything like that is
//! written as a `$'...'` escape, so the line is still valid to paste into a
//! shell and says exactly which bytes will be run. Nothing is truncated.

/// One argument, quoted for a POSIX shell.
pub fn quote(arg: &str) -> String {
    // `#` starts a comment only at the start of a word.
    if !arg.is_empty() && !arg.starts_with('#') && arg.chars().all(|c| is_bare(c) || c == '#') {
        return arg.to_string();
    }
    if !arg.chars().any(needs_escape) {
        return format!("'{}'", arg.replace('\'', r"'\''"));
    }
    let mut out = String::from("$'");
    for c in arg.chars() {
        match c {
            '\\' => out.push_str(r"\\"),
            '\'' => out.push_str(r"\'"),
            '\n' => out.push_str(r"\n"),
            '\t' => out.push_str(r"\t"),
            '\r' => out.push_str(r"\r"),
            c if needs_escape(c) => {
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
    if text.chars().any(needs_escape) {
        quote(text)
    } else {
        text.to_string()
    }
}

/// Characters that need no quoting at all.
fn is_bare(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c)
}

/// Characters that are never written as themselves.
fn needs_escape(c: char) -> bool {
    let n = c as u32;
    // C0 controls, DEL and C1 controls.
    if n < 0x20 || (0x7f..=0x9f).contains(&n) {
        return true;
    }
    is_invisible(n)
}

/// Unicode's format characters (category Cf: bidi controls, zero-width
/// joiners and spaces, the BOM, tags), the line and paragraph separators, and
/// the few other code points that render as nothing. Listed by hand rather
/// than taken from a crate: the set is small and changes rarely, and this is
/// the one table the helper's honesty depends on, so it should be read.
fn is_invisible(n: u32) -> bool {
    const RANGES: &[(u32, u32)] = &[
        (0x00ad, 0x00ad), // soft hyphen
        (0x034f, 0x034f), // combining grapheme joiner
        (0x061c, 0x061c), // arabic letter mark
        (0x0600, 0x0605),
        (0x06dd, 0x06dd),
        (0x070f, 0x070f),
        (0x0890, 0x0891),
        (0x08e2, 0x08e2),
        (0x115f, 0x1160), // hangul fillers
        (0x17b4, 0x17b5),
        (0x180b, 0x180f), // mongolian variation selectors, vowel separator
        (0x200b, 0x200f), // zero-width space/joiners, LRM, RLM
        (0x2028, 0x2029), // line and paragraph separators
        (0x202a, 0x202e), // bidi embeddings and overrides
        (0x2060, 0x206f), // word joiner, invisible operators, bidi isolates
        (0x3164, 0x3164), // hangul filler
        (0xfe00, 0xfe0f), // variation selectors
        (0xfeff, 0xfeff), // BOM
        (0xffa0, 0xffa0), // halfwidth hangul filler
        (0xfff9, 0xfffb), // interlinear annotations
        (0x110bd, 0x110bd),
        (0x110cd, 0x110cd),
        (0x13430, 0x1343f),
        (0x1bca0, 0x1bca3),
        (0x1d173, 0x1d17a),
        (0xe0000, 0xe0fff), // tags, variation selectors supplement
    ];
    RANGES.iter().any(|&(lo, hi)| (lo..=hi).contains(&n))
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
        assert_eq!(quote("naïve"), "'naïve'");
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
