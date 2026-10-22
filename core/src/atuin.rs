//! atuin's threads: the agent sessions atuin captured, here and on every
//! machine it syncs with.
//!
//! taimux reads each agent's own files where they lie, which is why the past
//! list stops at this machine: another host's conversations are not on this
//! disk, and the ssh federation only ever asks another host about its PANES.
//! atuin 18.24 and later (`[threads] capture = true`) keeps those conversations
//! in its record store and syncs them, and it can write one back out as the
//! agent's own transcript, or carry it into a different agent with its tool
//! calls intact.
//!
//! So this does two things, both by asking the `atuin` binary rather than
//! reading its database, whose schema is atuin's business:
//!
//! - **Threads only atuin has** join the past list as `dead:atuin:<atuin id>`
//!   rows: another host's sessions, and those of agents taimux has no reader
//!   for. A thread whose session is also on this disk is left to the row taimux
//!   already has for it, so nothing is listed twice.
//! - **A handoff between two agents atuin knows** goes through
//!   `atuin resume --in`, which carries the whole conversation over, where the
//!   prompt only has room for the last few turns.
//!
//! Everything falls back to what taimux did before: no `atuin` on `PATH`,
//! capture off, or `TAIMUX_ATUIN=0`, and there are no atuin rows and every
//! handoff is a prompt.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::agents::{Meta, Prose, Turn};
use crate::index::Session;

/// The agent field of a row only atuin has: `dead:atuin:<atuin id>`.
pub const AGENT: &str = "atuin";

/// Where the threads cache lives, beside the sessions cache and in its format.
pub fn threads_file() -> PathBuf {
    crate::paths::runtime_dir().join("threads")
}

/// Whether atuin is here and capturing threads.
///
/// Asked of atuin itself rather than read out of its config file: the setting
/// has an older spelling under `[ai]` that atuin still honours, and which of the
/// two wins is atuin's rule to apply, not ours to copy.
pub fn enabled() -> bool {
    crate::env::on("TAIMUX_ATUIN")
        && crate::handoff::on_path("atuin")
        && run(&["config", "get", "threads.capture"]).is_ok_and(|v| v.trim() == "true")
}

/// The atuin to run: its own binary, found once per process.
///
/// Through `PATH` that is often a mise shim, a link to `mise` that works out
/// which version to run on every call: 20 ms of a 22 ms `atuin --version`,
/// measured here, and still 20 with `MISE_OFFLINE=1`, against 2 ms for the
/// binary itself. Asking mise where it is costs those 20 ms once.
///
/// Why not atuin's daemon, which answers the listing and the reading over gRPC?
/// It answers only a client of its own exact build (`x-atuin-build`), on
/// purpose: there is no protocol version, and the messages change between
/// releases. A client built against one would break on the next upgrade, and
/// resume, fork and `--in` are not the daemon's to do anyway.
fn bin() -> &'static str {
    static BIN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BIN.get_or_init(|| own_binary().unwrap_or_else(|| "atuin".into()))
}

fn own_binary() -> Option<String> {
    let found = crate::handoff::which("atuin")?;
    let target = std::fs::canonicalize(&found).ok()?;
    if target.file_name()? != "mise" {
        return Some(found.to_string_lossy().into_owned()); // not a shim
    }
    let out = Command::new(&target)
        .args(["which", "atuin"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && Path::new(&path).is_file()).then_some(path)
}

/// atuin's stdout, or what it said went wrong.
///
/// **stdin is /dev/null**, so nothing atuin runs can stop to ask: with no
/// terminal on stdout it prints rather than runs, and a question nobody can see
/// would hang the picker behind it.
fn run(args: &[&str]) -> Result<String, String> {
    let out = Command::new(bin())
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run atuin: {}", e))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if err.is_empty() {
        format!("`atuin {}` failed", args.join(" "))
    } else {
        err
    })
}

/// The agents taimux and atuin both know, by the name each uses.
///
/// atuin lists Claude Code as `claude-code` and takes it as `claude` after
/// `--in`; the other two are spelled alike everywhere.
const SHARED: [(&str, &str); 3] = [
    ("claude", "claude-code"),
    ("codex", "codex"),
    ("opencode", "opencode"),
];

/// Whether atuin can carry a conversation into `target`, one of taimux's agent
/// names. Gemini and Antigravity are taimux's alone.
pub fn can_continue_in(target: &str) -> bool {
    SHARED.iter().any(|(t, _)| *t == target)
}

/// A harness from atuin's listing as taimux names agents, or as atuin spelled
/// it when taimux has no name for it (`pi`, say).
fn agent_of(harness: &str) -> &str {
    SHARED
        .iter()
        .find(|(_, h)| *h == harness)
        .map_or(harness, |(t, _)| t)
}

/// The id atuin knows a conversation by, for a row taimux has: the agent's own
/// session id, which `atuin resume` takes as readily as its own, and which is
/// the same on every machine.
///
/// None for an agent atuin does not capture.
pub fn thread_id(agent: &str, key: &str) -> Option<String> {
    let stem = || Path::new(key).file_stem()?.to_str().map(str::to_string);
    match agent {
        AGENT | "opencode" => Some(key.to_string()),
        "claude" => stem(),
        // rollout-<yyyy-mm-ddThh-mm-ss>-<id>: the id is everything after the
        // fixed-width timestamp and its dash.
        "codex" => stem()?
            .strip_prefix("rollout-")?
            .get(20..)
            .filter(|id| !id.is_empty())
            .map(str::to_string),
        _ => None,
    }
}

/// The value of one top-level string field of a listing line, unescaped the way
/// every other reader here unescapes: flattened to one line of plain text.
///
/// The listing is compact JSON (`"key":"value"`), and a key quoted inside some
/// string value is escaped there (`\"title\"`), so the first match is the field.
fn field(obj: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\":\"", key);
    let at = obj.find(&needle)? + needle.len();
    Some(crate::transcript::clean(&crate::transcript::json_body(
        &obj[at..],
    )))
}

/// The ids in a listing line's `children_atuin_ids`: the subagents, forks and
/// continuations atuin recorded under that thread. atuin ids are bare hex, so
/// there is nothing to unescape.
fn children(line: &str) -> impl Iterator<Item = &str> {
    let needle = "\"children_atuin_ids\":[";
    let list = line.find(needle).map_or("", |at| {
        let rest = &line[at + needle.len()..];
        &rest[..rest.find(']').unwrap_or(0)]
    });
    list.split(',')
        .map(|s| s.trim().trim_matches('"'))
        .filter(|s| !s.is_empty())
}

/// The threads cache body for an `atuin threads list --style ndjson`: the
/// threads that are nobody's child, leaving out every one whose session is in
/// `local`.
///
/// **Children are left out** because the listing is flat: a subagent's
/// transcript, a workflow agent's, an OpenCode child session and a fork each
/// come back as a thread of their own, and listed they outnumbered the
/// conversations they belong to five to one (257 of 308 here). atuin's own
/// picker hides them the same way, under the thread they came from.
///
/// One line per thread, in the sessions cache's own eight fields, so the past
/// list reads the two files alike: `<mtime> - atuin <atuin id> <cwd> <agent>
/// <title> <t|p>`. The version field carries the agent instead, since a thread
/// from another machine has no version anyone here can check.
fn cache_lines(ndjson: &str, local: &HashSet<String>) -> String {
    let kids: HashSet<&str> = ndjson.lines().flat_map(children).collect();
    let mut out = String::new();
    for line in ndjson.lines() {
        // Nested values (the token counts, the children's ids) blanked, so a
        // field can only be read at the top level.
        let obj = crate::json::top_level(line);
        let Some(id) = field(&obj, "atuin_id").filter(|id| !id.is_empty()) else {
            continue;
        };
        if kids.contains(id.as_str()) {
            continue; // listed under the thread it belongs to, as atuin does
        }
        if field(&obj, "session_id").is_some_and(|s| local.contains(&s)) {
            continue; // on this disk, and on the list already under its own agent
        }
        let mtime = field(&obj, "updated_at")
            .and_then(|t| crate::turn::epoch_ms(&t))
            .map_or(0, |ms| ms / 1000);
        let harness = field(&obj, "harness").unwrap_or_default();
        let (title, src) = match field(&obj, "title").filter(|t| !t.is_empty()) {
            Some(t) => (t, "t"),
            None => (
                crate::agents::title_from_prompt(&field(&obj, "preview").unwrap_or_default()),
                "p",
            ),
        };
        out.push_str(&format!(
            "{}\t-\t{}\t{}\t{}\t{}\t{}\t{}\n",
            mtime,
            AGENT,
            id,
            field(&obj, "cwd").unwrap_or_default(),
            agent_of(&harness),
            title,
            src
        ));
    }
    out
}

/// Seconds since a file was written, or forever when it was not.
fn age(f: &Path) -> u64 {
    std::fs::metadata(f)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map_or(u64::MAX, |d| d.as_secs())
}

/// Rewrite the threads cache, at most every `TAIMUX_ATUIN_TTL` seconds.
///
/// Called by the indexer right after the sessions cache, which it needs: that
/// is what says which sessions are on this disk already. With atuin absent or
/// not capturing, the cache is still written, empty, so the next pass inside the
/// TTL does not ask atuin again, and turning capture off empties the list
/// within one TTL rather than leaving yesterday's threads on it.
///
/// A listing that fails keeps the cache as it was: one failed call is not
/// evidence that every thread has gone.
pub fn refresh() {
    let f = threads_file();
    if age(&f) < crate::env::num("TAIMUX_ATUIN_TTL", 30) {
        return;
    }
    let body = if enabled() {
        let Ok(list) = run(&["threads", "list", "--style", "ndjson"]) else {
            return;
        };
        let local: HashSet<String> = crate::index::sessions()
            .iter()
            .filter_map(|e| thread_id(&e.agent, &e.key))
            .collect();
        cache_lines(&list, &local)
    } else {
        String::new()
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let tmp = f.with_extension(format!("t{}", std::process::id()));
    let text = format!("{}{}", crate::index::header(now), body);
    if std::fs::write(&tmp, text).is_err() || std::fs::rename(&tmp, &f).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    prune_turns(&body.lines().filter_map(|l| l.split('\t').nth(3)).collect());
}

/// The threads cache, as sessions.
pub fn threads() -> Vec<Session> {
    crate::index::read_sessions(&threads_file())
}

/// What the threads cache says about one thread.
pub fn meta(id: &str) -> Meta {
    threads()
        .into_iter()
        .find(|e| e.key == id)
        .map(|e| Meta {
            src: if e.src == "t" { "t" } else { "p" },
            cwd: e.cwd,
            version: e.version,
            title: e.title,
        })
        .unwrap_or_default()
}

/// Where each atuin row's last turns are kept, so the preview reads a file
/// rather than asking atuin every time the cursor lands on the row.
fn turns_dir() -> PathBuf {
    crate::paths::runtime_dir().join("atuin")
}

/// How many turns are kept. The preview and the handoff both ask for six by
/// default, so either can be raised a long way before the file stops covering it.
const KEPT: usize = 20;

/// A thread's turns file, or None for an id that is not one: the id comes from a
/// row, and only atuin's bare hex ever names a file here.
fn turns_file(id: &str) -> Option<PathBuf> {
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| turns_dir().join(id))
}

/// When a thread last said something, off the threads cache: what "unchanged
/// since the last pass" means for one, asked without calling atuin.
pub fn fingerprint(id: &str) -> Option<u64> {
    threads()
        .into_iter()
        .find(|e| e.key == id)
        .map(|e| e.mtime.max(0) as u64)
}

/// A thread's searchable prose, whole, with its last turns kept while it is
/// read anyway: one `atuin threads show` serves the search index and the
/// preview both.
pub fn prose(id: &str) -> Option<Prose> {
    let stamp = fingerprint(id)?;
    let text = run(&["threads", "show", id, "--style", "ndjson"]).ok()?;
    keep_turns(id, stamp, &turns_in(&text, KEPT));
    Some(Prose {
        fingerprint: stamp,
        text: prose_in(&text),
        whole: true,
    })
}

/// What a thread said, as the search index keeps it: the user's and the agent's
/// messages through the same extractor every transcript goes through, so a
/// thread and a transcript are searched alike. Tool results are left out, as
/// they are everywhere else.
fn prose_in(ndjson: &str) -> String {
    let mut out = String::new();
    for line in ndjson.lines() {
        if matches!(
            crate::json::first(line, "role").as_deref(),
            Some("user" | "assistant")
        ) {
            crate::transcript::extract_line(line, &mut out);
        }
    }
    out
}

/// The last `want` turns of a thread, oldest first, as atuin recorded them.
///
/// From the turns file while the thread has not moved on since it was written,
/// which is every time for another machine's finished conversation. Otherwise
/// one `atuin threads show`, under a tenth of a second for a thousand messages
/// measured here, whose turns are then kept for the next time.
pub fn turns(id: &str, want: usize) -> Vec<Turn> {
    let stamp = fingerprint(id);
    if want <= KEPT {
        if let Some(kept) = stamp.and_then(|s| kept_turns(id, s)) {
            return crate::agents::tail_of(kept, want);
        }
    }
    let Ok(text) = run(&["threads", "show", id, "--style", "ndjson"]) else {
        return Vec::new();
    };
    let all = turns_in(&text, want.max(KEPT));
    if let Some(s) = stamp {
        keep_turns(id, s, &all);
    }
    crate::agents::tail_of(all, want)
}

/// Write a thread's turns file: `turns <stamp>`, then one turn a line, `u` or
/// `a`, a tab, and the text, which `clean` has already flattened to one line.
fn keep_turns(id: &str, stamp: u64, turns: &[Turn]) {
    let Some(f) = turns_file(id) else { return };
    let mut body = format!("turns {}\n", stamp);
    for t in turns {
        body.push_str(if t.you { "u\t" } else { "a\t" });
        body.push_str(&t.text);
        body.push('\n');
    }
    let _ = std::fs::create_dir_all(turns_dir());
    let tmp = f.with_extension(format!("t{}", std::process::id()));
    if std::fs::write(&tmp, body).is_err() || std::fs::rename(&tmp, &f).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// A thread's kept turns, while they are still the thread's: a file written
/// before it said something new is not an answer.
fn kept_turns(id: &str, stamp: u64) -> Option<Vec<Turn>> {
    let text = std::fs::read_to_string(turns_file(id)?).ok()?;
    let mut lines = text.lines();
    if lines.next()? != format!("turns {}", stamp) {
        return None;
    }
    Some(
        lines
            .filter_map(|l| {
                let (who, what) = l.split_once('\t')?;
                Some(Turn {
                    you: who == "u",
                    text: what.to_string(),
                })
            })
            .collect(),
    )
}

/// Drop the turns files of threads no longer on the list.
fn prune_turns(listed: &HashSet<&str>) {
    for e in std::fs::read_dir(turns_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = e.file_name().to_string_lossy().into_owned();
        if !listed.contains(name.as_str()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The turns of a `threads show --style ndjson`: one message a line, each with
/// its role ahead of its content and its text in `{"type":"text","text":…}`
/// blocks, which is the shape the claude reader already matches.
fn turns_in(ndjson: &str, want: usize) -> Vec<Turn> {
    let mut out = Vec::new();
    for line in ndjson.lines().rev() {
        let you = match crate::json::first(line, "role").as_deref() {
            Some("user") => true,
            Some("assistant") => false,
            _ => continue, // tool results, attachments, titles, the header
        };
        let Some(text) = crate::transcript::first_text(line) else {
            continue;
        };
        let text = crate::transcript::clean(&text);
        if text.is_empty() {
            continue;
        }
        out.push(Turn { you, text });
        if crate::agents::enough(&out, want) {
            break;
        }
    }
    out.reverse();
    out
}

/// The line that resumes a thread in its own agent: `cd -- <dir> && <agent> …`.
///
/// **Not free**: a thread from another machine is written out as its agent's
/// own transcript first, and a stale copy here is caught up with what sync has.
/// That is what makes it resumable at all, and atuin will not write into a
/// session its agent has open: it refuses instead, and the refusal is returned.
pub fn resume_line(id: &str) -> Result<String, String> {
    last_line(run(&["resume", id, "--print"])?)
}

/// The line that continues a conversation in `target`, a different agent.
///
/// atuin writes the new session BEFORE printing the line that opens it, so this
/// has already done the work by the time it returns; the line only starts it.
pub fn continue_line(id: &str, target: &str) -> Result<String, String> {
    last_line(run(&["resume", id, "--in", target, "--print"])?)
}

/// The line that opens a fork of a conversation: a new session of its own
/// agent with the same history, written out before the line is printed, and the
/// original left as it was.
pub fn fork_line(id: &str) -> Result<String, String> {
    last_line(run(&["resume", id, "--fork", "--print"])?)
}

/// The command a `--print` ended with. What it caught up or wrote is said on
/// stderr, so stdout is the line alone, but an empty one is still an answer
/// nobody can run.
fn last_line(out: String) -> Result<String, String> {
    out.lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "atuin printed no command to run".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = concat!(
        r#"{"harness":"claude-code","session_id":"b0d18757-0e7c","atuin_id":"01a1","children_atuin_ids":["01a2"],"cwd":"/h/ha/repo","git_branch":"main","model":"opus","started_at":"2026-10-20T09:04:47.685+00:00","updated_at":"2026-10-21T17:07:42.822+00:00","message_count":961,"tokens":{"input":5,"output":2},"title":"repo: fix the \"flaky\" test","preview":"first","last_reply":"done"}"#,
        "\n",
        r#"{"harness":"claude-code","session_id":"agent-a1d6","atuin_id":"01a2","children_atuin_ids":null,"cwd":"/h/ha/repo/.claude/worktrees/agent-a1d6","git_branch":"main","model":"opus","started_at":"2026-10-21T09:00:00+00:00","updated_at":"2026-10-21T09:10:00+00:00","message_count":40,"tokens":{},"title":"a subagent","preview":"p","last_reply":"r"}"#,
        "\n",
        r#"{"harness":"opencode","session_id":"ses_local","atuin_id":"01b1","children_atuin_ids":[],"cwd":"/h/here","git_branch":null,"model":"x","started_at":"2026-10-01T00:00:00+00:00","updated_at":"2026-10-01T00:00:00+00:00","message_count":3,"tokens":{},"title":"on this disk","preview":"p","last_reply":"r"}"#,
        "\n",
        r#"{"harness":"pi","session_id":"pi-1","atuin_id":"01c1","children_atuin_ids":[],"cwd":"/h/pi","git_branch":null,"model":"x","started_at":"2026-10-02T00:00:00+00:00","updated_at":"2026-10-02T00:00:00+00:00","message_count":2,"tokens":{},"preview":"what does the \"title\": key do\nhere","last_reply":"r"}"#,
        "\n"
    );

    /// A thread whose session is on this disk is left to the row taimux has, a
    /// thread that is another's child is left to its parent, and the others
    /// become rows in the sessions cache's own fields.
    #[test]
    fn only_threads_this_disk_lacks_are_listed() {
        let local: HashSet<String> = ["ses_local".to_string()].into();
        let lines = cache_lines(LIST, &local);
        let rows: Vec<Vec<&str>> = lines.lines().map(|l| l.split('\t').collect()).collect();
        assert_eq!(rows.len(), 2, "{lines}");
        assert_eq!(
            rows[0],
            [
                "1792602462",
                "-",
                "atuin",
                "01a1",
                "/h/ha/repo",
                "claude",
                "repo: fix the flaky test",
                "t"
            ]
        );
        // No title of its own: the first prompt stands in, flattened, and a key
        // quoted inside it is not mistaken for the field.
        assert_eq!(rows[1][5], "pi");
        assert_eq!(rows[1][6], "what does the title : key do here");
        assert_eq!(rows[1][7], "p");
    }

    #[test]
    fn a_row_names_its_conversation_the_way_atuin_does() {
        assert_eq!(
            thread_id("claude", "/h/.claude/projects/p/649bf9c2-b2ba.jsonl").as_deref(),
            Some("649bf9c2-b2ba")
        );
        assert_eq!(
            thread_id(
                "codex",
                "/h/.codex/sessions/2026/09/24/rollout-2026-09-24T02-47-48-0199-abc.jsonl"
            )
            .as_deref(),
            Some("0199-abc")
        );
        assert_eq!(thread_id("opencode", "ses_x").as_deref(), Some("ses_x"));
        assert_eq!(thread_id("atuin", "01a1").as_deref(), Some("01a1"));
        // atuin does not capture these two
        assert_eq!(thread_id("gemini", "/h/x.jsonl"), None);
        assert_eq!(thread_id("agy", "/h/x.jsonl"), None);
        // a codex file that is not a rollout names nothing
        assert_eq!(thread_id("codex", "/h/other.jsonl"), None);
    }

    #[test]
    fn atuin_carries_conversations_only_into_the_agents_it_knows() {
        for t in ["claude", "codex", "opencode"] {
            assert!(can_continue_in(t), "{t}");
        }
        for t in ["gemini", "agy", "atuin", ""] {
            assert!(!can_continue_in(t), "{t}");
        }
    }

    /// The turns come off the end, from user and assistant messages only, and
    /// the rule every reader follows decides how far back to reach.
    #[test]
    fn the_turns_are_the_last_things_said() {
        let show = concat!(
            r#"{"kind":"session","harness":"claude-code","title":"t","preview":"a \"role\":\"user\" decoy"}"#,
            "\n",
            r#"{"kind":"message","id":"1","role":"user","content":[{"type":"text","text":"fix the test"}]}"#,
            "\n",
            r#"{"kind":"message","id":"2","role":"assistant","content":[{"type":"thinking"},{"type":"tool_call","name":"Bash"}]}"#,
            "\n",
            r#"{"kind":"message","id":"3","role":"tool","content":[{"type":"text","text":"output"}]}"#,
            "\n",
            r#"{"kind":"message","id":"4","role":"assistant","content":[{"type":"text","text":"Fixed.\nIt was the clock."}]}"#,
            "\n",
            r#"{"kind":"message","id":"5","role":"attachment","content":[]}"#,
            "\n"
        );
        let t = turns_in(show, 6);
        let said: Vec<(bool, &str)> = t.iter().map(|t| (t.you, t.text.as_str())).collect();
        assert_eq!(
            said,
            [(true, "fix the test"), (false, "Fixed. It was the clock.")]
        );
    }

    #[test]
    fn the_command_is_the_last_line_printed() {
        assert_eq!(
            last_line("\ncd -- /h/r && claude --resume x\n\n".into()).as_deref(),
            Ok("cd -- /h/r && claude --resume x")
        );
        assert!(last_line(" \n".into()).is_err());
    }

    /// The search index gets what the user and the agent said, and nothing a
    /// tool returned.
    #[test]
    fn the_prose_is_what_was_said() {
        let show = concat!(
            r#"{"kind":"session","title":"t","preview":"not this"}"#,
            "\n",
            r#"{"kind":"message","role":"user","content":[{"type":"text","text":"why is md2 degraded"}]}"#,
            "\n",
            r#"{"kind":"message","role":"tool","content":[{"type":"text","text":"raw mdstat output"}]}"#,
            "\n",
            r#"{"kind":"message","role":"assistant","content":[{"type":"text","text":"A member dropped out."}]}"#,
            "\n"
        );
        assert_eq!(prose_in(show), "why is md2 degraded A member dropped out. ");
    }

    /// Kept turns are the thread's only while it has not said anything since,
    /// and a row id that is not atuin's bare hex never names a file.
    #[test]
    fn kept_turns_last_until_the_thread_moves_on() {
        let _guard = crate::env::ENV_LOCK.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("taimux-atuin-{}", std::process::id()));
        let was = std::env::var_os("XDG_RUNTIME_DIR");
        std::env::set_var("XDG_RUNTIME_DIR", &dir);

        let said = [
            Turn {
                you: true,
                text: "fix it".into(),
            },
            Turn {
                you: false,
                text: "Fixed.".into(),
            },
        ];
        keep_turns("01a1", 100, &said);
        assert_eq!(kept_turns("01a1", 100).as_deref(), Some(&said[..]));
        assert_eq!(kept_turns("01a1", 101), None, "the thread moved on");
        assert_eq!(turns_file("../01a1"), None);
        assert_eq!(turns_file(""), None);

        prune_turns(&HashSet::new());
        assert_eq!(kept_turns("01a1", 100), None, "pruned once off the list");

        match was {
            Some(v) => std::env::set_var("XDG_RUNTIME_DIR", v),
            None => std::env::remove_var("XDG_RUNTIME_DIR"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
