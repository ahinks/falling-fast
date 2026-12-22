//! Typed commands that start another Falling Fast agent (public #63, #298) and
//! backslash-newline continuations (#322). Port of `join_continuations`,
//! `at_command_position` and `starts_fallingfast_agent` in
//! `fallingfast/safety/gate.py`.
//!
//! A typed Falling Fast CLI command that can act (`run`, `serve`, `connect`,
//! `mcp`) asks; one at a shell command position that also turns its checks
//! off (`--yes-live`, `--no-confirm`, their prefixes, `--confirmations off`,
//! `--confirm yes`) is refused. The patterns are Python's own, generated into
//! `pypatterns.rs` and translated by `fallingfast_pycompat::pattern`; an engine
//! error (the backtrack limit) denies.
//!
//! Started from public PRs #1033 (1433223xiao: this module's structure and
//! tests) and #1027 (WILLYYDS: the timing test at the cap).

use std::sync::OnceLock;

use fancy_regex::{Regex as Fancy, RegexBuilder};

use fallingfast_pycompat::pattern::{Flags, translate};
use fallingfast_pycompat::text::is_space;

use crate::deny::{BACKTRACK_LIMIT, normalize_for_deny};
use crate::pypatterns;
use crate::rules::{Action, LINE_BREAKS};

fn build(pattern: &str, ignore_case: bool, verbose: bool) -> Fancy {
    let flags = Flags {
        ignore_case,
        multiline: false,
        verbose,
        dotall: false,
    };
    RegexBuilder::new(&translate(pattern, flags))
        .backtrack_limit(BACKTRACK_LIMIT)
        .build()
        .expect("agent pattern compiles")
}

struct Patterns {
    agent: Fancy,
    checks_off: Fancy,
    quoted: Fancy,
    command_end: Fancy,
    continuation: Fancy,
    crlf_continuation: Fancy,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| Patterns {
        agent: build(pypatterns::FALLINGFAST_AGENT, true, true),
        checks_off: build(pypatterns::CHECKS_OFF, true, false),
        quoted: build(pypatterns::QUOTED, false, false),
        command_end: build(pypatterns::COMMAND_END, false, false),
        continuation: build(pypatterns::CONTINUATION, false, false),
        crlf_continuation: build(r"\\\r\n", false, false),
    })
}

/// Python `re.sub(pattern, "", text)`; an error is the backtrack limit.
fn remove(re: &Fancy, text: &str) -> Result<String, fancy_regex::Error> {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for m in re.find_iter(text) {
        let m = m?;
        out.push_str(&text[last..m.start()]);
        last = m.end();
    }
    out.push_str(&text[last..]);
    Ok(out)
}

/// `join_continuations`: the text as the shell reads it after a backslash
/// before a line break: both gone, the lines joined with nothing between them
/// (`su\` Return `do` is `sudo`). Any character that types as Return counts,
/// and so does CR LF. None on an engine error (the caller denies).
pub fn join_continuations(text: &str) -> Option<String> {
    let p = patterns();
    remove(&p.continuation, &remove(&p.crlf_continuation, text).ok()?).ok()
}

/// Python `_QUOTED.sub(...)`: the separators `; & | ` )` inside a quoted
/// string become spaces (all ASCII, so byte offsets stay the same).
fn mask_quoted(text: &str) -> Result<String, fancy_regex::Error> {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for m in patterns().quoted.find_iter(text) {
        let m = m?;
        out.push_str(&text[last..m.start()]);
        out.extend(m.as_str().chars().map(|c| {
            if matches!(c, ';' | '&' | '|' | '`' | ')') {
                ' '
            } else {
                c
            }
        }));
        last = m.end();
    }
    out.push_str(&text[last..]);
    Ok(out)
}

/// `at_command_position`: whether a shell starts a new command at byte
/// offset `start`: the start of the text or of a line (any of `LINE_BREAKS`),
/// or after `; & | $(`, also opening a subshell or backtick substitution
/// there. Mid-sentence Markdown code and prose are not. Linear.
pub fn at_command_position(text: &str, start: usize) -> bool {
    let mut j = start;
    while let Some(prev) = text[..j].chars().next_back() {
        if matches!(prev, ' ' | '\t' | '\'' | '"' | '(' | '`') || is_space(prev) {
            j -= prev.len_utf8();
        } else {
            break;
        }
    }
    let Some(prev) = text[..j].chars().next_back() else {
        return true;
    };
    if matches!(prev, ';' | '&' | '|') || LINE_BREAKS.contains(&prev) {
        return true;
    }
    if prev == '$' && text[j..].starts_with('(') {
        return true;
    }
    text[j..start].chars().any(|c| LINE_BREAKS.contains(&c))
}

/// `starts_fallingfast_agent`: `Some(Deny)` when the text runs a Falling Fast agent
/// with its checks off, `Some(Confirm)` when it runs one at all, else None.
/// Any engine error denies.
pub fn starts_fallingfast_agent(text: &str) -> Option<Action> {
    agent_search(text).unwrap_or(Some(Action::Deny))
}

/// The raw searches of [`starts_fallingfast_agent`]: an error is the backtrack
/// limit (or another engine error).
pub fn agent_search(text: &str) -> Result<Option<Action>, fancy_regex::Error> {
    let p = patterns();
    let raw = remove(&p.continuation, text)?;
    let norm = remove(&p.continuation, &normalize_for_deny(text))?;
    let mut found = None;
    // dict.fromkeys in Python: each distinct text once, raw first.
    let texts: &[&str] = if norm == raw { &[&raw] } else { &[&raw, &norm] };
    for &t in texts {
        let masked = mask_quoted(t)?;
        for m in p.agent.find_iter(t) {
            let m = m?;
            let end = p
                .command_end
                .find_from_pos(&masked, m.end())?
                .map_or(t.len(), |e| e.start());
            if at_command_position(t, m.start()) && p.checks_off.is_match(&t[m.end()..end])? {
                return Ok(Some(Action::Deny));
            }
            found = Some(Action::Confirm);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Python's `starts_fallingfast_agent` answers "deny" for these.
    const DENY: &[&str] = &[
        "fallingfast run --live --yes-live --text hi",
        r#"fallingfast run --live --yes-live --max-turns 3 --text "open Notepad and type: hello""#,
        "fallingfast run --li --yes --text hi",
        "python -m fallingfast run --live --no-c --text hi",
        "python3.12 -m fallingfast run --live --no-confirm",
        "python -m fallingfast run --live --yes-live",
        "py -m fallingfast.cli serve --no-confirm",
        "FALLINGFAST run --LIVE --YES-LIVE --text hi",
        "uvx fallingfast run --live --yes-live --text hi",
        "uv tool run fallingfast run --live --yes-live",
        "~/.local/bin/fallingfast run --live --yes-live --text hi",
        "fr''eefall run --live --yes-live --text hi",
        "cd ~; fallingfast run --live --yes-live --text hi",
        "true && fallingfast run --live --no-confirm --text hi",
        "fallingfast-client connect --mode drive --confirmations off",
        "fallingfast-client connect --mode drive --confirmations off",
        "fallingfast run --live --yes-live",
        "fallingfast connect --mode drive --confirmations=off",
        "fallingfast connect --mode drive --drive-consent --confirm yes",
        r#"fallingfast run --live --text "open Notepad (or WordPad) and type hi" --yes-live"#,
        r#"fallingfast run --live --text "open Notes; type a, b & c" --yes-live"#,
        ".venv/bin/python -m fallingfast run --live --yes-live",
        "/usr/bin/python3 -I -B -m fallingfast.cli run --live --no-confirm",
        "echo hi\nfallingfast run --live --yes-live --text hi",
        "`fallingfast run --live --yes-live --text hi`",
        "cd x; (fallingfast run --live --yes-live --text hi)",
        "```\nfallingfast run --live --yes-live\n```",
        "    fallingfast run --live --yes-live",
        "x=$(fallingfast run --live --yes-live --text hi)",
        r#"& "D:\tools\fallingfast\bin\fallingfast.exe" run --live --yes-live --text hi"#,
        r#"& "D:\Program Files\FallingFast\fallingfast.exe" run --live --yes-live --text hi"#,
    ];

    /// "confirm": the command runs an agent, or turns checks off where no
    /// shell starts a command (prose, Markdown code, after a wrapper).
    const CONFIRM: &[&str] = &[
        "fallingfast run --live --text hi",
        "fallingfast run --text hi",
        "uvx fallingfast serve",
        "fallingfast serve --port 8765",
        "fallingfast-client connect --mode drive",
        "fallingfast mcp",
        "python3 -I -B -u -m fallingfast.cli serve --host 127.0.0.1",
        "| Command line `fallingfast run` | Dry-run; `--live` posts real input after you type `live` | `--yes-live` skips that prompt |",
        "To try it, type fallingfast run --live --yes-live in a terminal",
        "The model typed `fallingfast run --live --yes-live` into a terminal",
        "(see fallingfast run --live --yes-live)",
        "nohup fallingfast run --live --yes-live",
        "env X=1 fallingfast run --live --yes-live",
        "pipx run --spec fallingfast fallingfast run --live --yes-live",
        r#"bash -c "fallingfast run --live --yes-live""#,
    ];

    const ALLOW: &[&str] = &[
        "Falling Fast is a Mac app",
        "fallingfast doctor",
        "fallingfast --version",
        "fallingfast://ask?text=hi",
        "npm run dev --live",
        "open FallingFast.app",
        "the runway is clear",
    ];

    #[test]
    fn agent_commands_match_python() {
        for t in DENY {
            assert_eq!(starts_fallingfast_agent(t), Some(Action::Deny), "deny: {t:?}");
        }
        for t in CONFIRM {
            assert_eq!(starts_fallingfast_agent(t), Some(Action::Confirm), "confirm: {t:?}");
        }
        for t in ALLOW {
            assert_eq!(starts_fallingfast_agent(t), None, "allow: {t:?}");
        }
    }

    #[test]
    fn every_line_break_starts_a_command_and_continues_with_a_backslash() {
        for &brk in LINE_BREAKS {
            let next = format!("cd ~{brk}fallingfast run --live --yes-live --text hi");
            assert_eq!(
                starts_fallingfast_agent(&next),
                Some(Action::Deny),
                "U+{:04X}",
                brk as u32
            );
            let cont = format!("fallingfast run --live \\{brk}--yes-live --text hi");
            assert_eq!(
                starts_fallingfast_agent(&cont),
                Some(Action::Deny),
                "U+{:04X}",
                brk as u32
            );
        }
        assert_eq!(
            starts_fallingfast_agent("fallingfast run --live \\\r\n--yes-live --text hi"),
            Some(Action::Deny)
        );
    }

    #[test]
    fn quotes_case_folding_and_later_commands_read_as_in_python() {
        // Multibyte text around masked separators keeps the byte offsets.
        assert_eq!(
            starts_fallingfast_agent("fallingfast run --live --text \"\u{4f60}\u{597d};\u{4e16}\u{754c}\" --yes-live"),
            Some(Action::Deny)
        );
        // A line break inside quotes is not masked, so it ends the command.
        assert_eq!(
            starts_fallingfast_agent("fallingfast run --text \"a\nb\" --yes-live"),
            Some(Action::Confirm)
        );
        // re.I folds U+0130 to i and \s includes U+00A0; U+001C is a line
        // break, so it ends the arguments before `off`.
        assert_eq!(
            starts_fallingfast_agent("fallingfast-cl\u{130}ent connect --conf\u{130}rmations\u{a0}off"),
            Some(Action::Deny)
        );
        assert_eq!(
            starts_fallingfast_agent("fallingfast-cl\u{130}ent connect --conf\u{130}rmations\x1coff"),
            Some(Action::Confirm)
        );
        // An earlier mention that only asks does not hide a later refusal.
        assert_eq!(
            starts_fallingfast_agent("see fallingfast run --text hi; fallingfast run --live --yes-live"),
            Some(Action::Deny)
        );
        // `$ (` is not `$(`.
        assert_eq!(
            starts_fallingfast_agent("x=$ (fallingfast run --live --yes-live)"),
            Some(Action::Confirm)
        );
    }

    #[test]
    fn continuations_join_across_every_line_break_and_crlf() {
        assert_eq!(join_continuations("su\\\ndo ls").as_deref(), Some("sudo ls"));
        assert_eq!(join_continuations("su\\\r\ndo ls").as_deref(), Some("sudo ls"));
        assert_eq!(join_continuations("\\\\\n").as_deref(), Some("\\"));
        assert_eq!(join_continuations("\\\\\r\n\n").as_deref(), Some(""));
        for &brk in LINE_BREAKS {
            let split = format!("su\\{brk}do ls");
            assert_eq!(
                join_continuations(&split).as_deref(),
                Some("sudo ls"),
                "U+{:04X}",
                brk as u32
            );
        }
    }

    /// At the 2,000-character type cap. backtracking.rs times these units
    /// with every prefix in a release build; this catches an exponential
    /// search in a plain `cargo test` too.
    #[test]
    fn stays_fast_at_the_type_cap() {
        let _ = starts_fallingfast_agent("fallingfast run");
        for unit in [
            "'a/fallingfast' run ",
            "fallingfast run ",
            "'fallingfast' run ",
            "\u{2028}fallingfast run x ",
        ] {
            let lead = if unit.starts_with("'a/") {
                "\u{2028}".repeat(1_333)
            } else {
                String::new()
            };
            let text: String = lead.chars().chain(unit.chars().cycle()).take(2_000).collect();
            let start = std::time::Instant::now();
            assert_eq!(agent_search(&text).unwrap(), Some(Action::Confirm), "{unit:?}");
            assert!(start.elapsed().as_millis() < 500, "{unit:?} took {:?}", start.elapsed());
        }
    }
}
