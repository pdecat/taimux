//! Which model an alias, `opus`, means to one release of Claude Code.
//!
//! It is the release that decides: on one machine 2.1.353 took `opus` for Opus
//! 5.5 and 2.1.355 for Opus 5.6. A session started with `--model opus` that has
//! not replied since has nothing written down that says which, and a resumed one
//! is where that matters, since its last reply names the model it was on before.
//!
//! So the release is asked, with the control request Claude Code answers for its
//! SDK (`get_settings`), which gives the settings it would run with. Measured on
//! 2.1.355: 0.25 to 0.45 seconds, answered before any call to a model, and with
//! no session, transcript or hook left behind it. Asked once per release and
//! alias, and remembered in the runtime directory, since `taimux list` is a new
//! process each time another host's picker asks.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::json;

/// What `--model <alias>` runs, for the Claude Code binary `exe`.
///
/// `None` when it would not say, which is remembered for a while too: a list
/// that is drawn every second must not ask again every second.
pub fn model_of(exe: &Path, alias: &str) -> Option<String> {
    let cache = crate::paths::runtime_dir().join("alias");
    resolve(&cache, exe, alias, &|| ask(exe, alias))
}

/// How long a release that gave no answer is left alone.
const RETRY: Duration = Duration::from_secs(600);

fn resolve(
    cache: &Path,
    exe: &Path,
    alias: &str,
    ask: &dyn Fn() -> Option<String>,
) -> Option<String> {
    let f = cache.join(name_for(exe, alias)?);
    if let Ok(known) = std::fs::read_to_string(&f) {
        if !known.is_empty() {
            return Some(known);
        }
        let age = std::fs::metadata(&f).and_then(|m| m.modified()).ok()?;
        if age.elapsed().is_ok_and(|a| a < RETRY) {
            return None;
        }
    }
    let found = ask();
    if std::fs::create_dir_all(cache).is_ok() {
        let _ = std::fs::write(&f, found.as_deref().unwrap_or_default());
    }
    found
}

/// The file an answer is kept in: the release, which its installer never
/// rewrites in place, and the alias.
///
/// `None` for anything but one of Claude Code's own binaries. A claude run by
/// `node` has `node` for its executable, which would take these arguments for
/// something else entirely, and one replaced under a running session is gone.
fn name_for(exe: &Path, alias: &str) -> Option<PathBuf> {
    let (_, release) = exe.to_str()?.split_once("/claude/versions/")?;
    let plain = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._[]".contains(&b))
    };
    let release = release.replace('/', "_");
    (plain(&release) && plain(alias) && !alias.starts_with('-'))
        .then(|| PathBuf::from(format!("{}-{}", release, alias)))
}

fn ask(exe: &Path, alias: &str) -> Option<String> {
    const REQUEST: &str =
        "{\"type\":\"control_request\",\"request_id\":\"taimux\",\"request\":{\"subtype\":\"get_settings\"}}\n";
    let child = Command::new(exe)
        .args(["-p", "--input-format", "stream-json"])
        .args(["--output-format", "stream-json", "--verbose"])
        // Nothing of the user's runs for this: no hook, no MCP server, and no
        // project's settings, from a directory that has none.
        .args(["--settings", "{\"disableAllHooks\":true}"])
        .args(["--strict-mcp-config", "--no-session-persistence"])
        .args(["--model", alias])
        .current_dir("/")
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env_remove("CLAUDECODE")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .env_remove("TMUX_PANE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let said = crate::stat::probe(|| crate::proc::said(child, REQUEST, Duration::from_secs(4)))?;
    applied(&said)
}

/// The model in a `get_settings` answer:
/// `{"type":"control_response","response":{"response":{"applied":{"model":...`.
fn applied(said: &str) -> Option<String> {
    said.lines().find_map(|l| {
        let outer = json::member(l, "response")?;
        let applied = json::member(json::member(outer, "response")?, "applied")?;
        json::first(&json::top_level(applied), "model").filter(|m| !m.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const EXE: &str = "/home/p/.local/share/claude/versions/2.1.355";

    #[test]
    fn the_answer_names_the_model_applied() {
        let said = concat!(
            r#"{"type":"system","model":"not this"}"#,
            "\n",
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"taimux","response":{"effective":{"model":"opus"},"applied":{"model":"claude-opus-5-6[1m]","effort":"xhigh"}}}}"#,
            "\n"
        );
        assert_eq!(applied(said).as_deref(), Some("claude-opus-5-6[1m]"));
        assert_eq!(applied("error: unknown option\n"), None);
        assert_eq!(applied(""), None);
    }

    #[test]
    fn only_a_release_of_claude_code_is_asked() {
        let name = |exe: &str, alias: &str| {
            name_for(Path::new(exe), alias).map(|p| p.display().to_string())
        };
        assert_eq!(name(EXE, "opus").as_deref(), Some("2.1.355-opus"));
        assert_eq!(
            name(&format!("{EXE}/claude"), "opus[1m]").as_deref(),
            Some("2.1.355_claude-opus[1m]")
        );
        assert_eq!(name("/usr/bin/node", "opus"), None);
        assert_eq!(name(&format!("{EXE} (deleted)"), "opus"), None);
        for odd in ["", "--help", "../x", "a b"] {
            assert_eq!(name(EXE, odd), None, "{odd:?}");
        }
    }

    /// Once per release and alias, an answer or none.
    #[test]
    fn a_release_is_asked_once() {
        let dir = std::env::temp_dir().join(format!("taimux-alias-{}", std::process::id()));
        let asked = Cell::new(0);
        let get = |exe: &str, says: Option<&str>| {
            resolve(&dir, Path::new(exe), "opus", &|| {
                asked.set(asked.get() + 1);
                says.map(str::to_string)
            })
        };
        assert_eq!(
            get(EXE, Some("claude-opus-5-6")).unwrap(),
            "claude-opus-5-6"
        );
        assert_eq!(get(EXE, Some("other")).unwrap(), "claude-opus-5-6");
        assert_eq!(asked.get(), 1);
        // another release is another question
        let older = "/h/.local/share/claude/versions/2.1.353";
        assert_eq!(get(older, None), None);
        assert_eq!(get(older, Some("claude-opus-5-5")), None, "not yet again");
        assert_eq!(asked.get(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
