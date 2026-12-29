//! atuin's threads: the agent sessions atuin captured, here and on every
//! machine it syncs with.
//!
//! taimux reads each agent's own files where they lie, which is why the past
//! list stops at this machine: another host's conversations are not on this
//! disk, and the ssh federation only ever asks another host about its PANES.
//! atuin 18.24 and later (`[threads] capture = true`) keeps those conversations
//! in its record store and syncs them, knows which conversation forked or
//! continued which, and can write one back out as the agent's own transcript,
//! or carry it into a different agent with its tool calls intact.
//!
//! What taimux takes from it, all by asking the `atuin` binary rather than
//! reading its database, whose schema is atuin's business:
//!
//! - **Threads only atuin has** join the past list as `dead:atuin:<atuin id>`
//!   rows: another host's sessions, and those of agents taimux has no reader
//!   for. A thread whose session is also on this disk is left to the row taimux
//!   already has for it, so nothing is listed twice, unless atuin's copy went
//!   on past this disk's: then atuin's row stands in for the stale copy.
//! - **Forks and continuations** are drawn under the conversation they came
//!   from, whichever machine either is on.
//! - **Which host** a thread came from, where atuin says, named through a small
//!   table every host's taimux keeps in atuin's synced key-value store.
//! - **Which conversation a live Codex, OpenCode or Pi pane is on**, which
//!   those agents do not publish the way Claude Code does.
//! - **atuin's own search**, alongside taimux's, in the past list.
//! - **A handoff between two agents atuin knows** goes through
//!   `atuin resume --in`, which carries the whole conversation over, where the
//!   prompt only has room for the last few turns.
//!
//! Everything falls back to what taimux did before: no `atuin` on `PATH`,
//! capture off, or `TAIMUX_ATUIN=0`, and there are no atuin rows, no tree, and
//! every handoff is a prompt.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::agents::{Meta, Prose, Turn};
use crate::index::Session;

/// The agent field of a row only atuin has: `dead:atuin:<atuin id>`.
pub const AGENT: &str = "atuin";

/// Whether atuin is here and capturing threads, asked once per process.
///
/// Asked of atuin itself rather than read out of its config file: the setting
/// has an older spelling under `[ai]` that atuin still honours, and which of the
/// two wins is atuin's rule to apply, not ours to copy. Once, because the
/// picker asks on every search, and a capture turned on or off mid-picker is
/// picked up by the next one.
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        crate::env::on("TAIMUX_ATUIN")
            && crate::handoff::on_path("atuin")
            && run(&["config", "get", "threads.capture"]).is_ok_and(|v| v.trim() == "true")
    })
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

// ── The listing ─────────────────────────────────────────────────────────────

/// One thread of atuin's listing, as much of it as taimux uses.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Thread {
    /// atuin's id for it, the same on every machine.
    pub id: String,
    /// The agent's own id for the conversation.
    pub session: String,
    /// The agent, as taimux names agents: `claude`, not `claude-code`.
    pub agent: String,
    /// The thread it came out of, empty for one of its own.
    pub parent: String,
    /// How it came out of `parent`: `subagent`, `fork` or `continuation`.
    pub kind: String,
    /// The host that recorded it, as atuin's 32-hex host id. Empty where atuin
    /// does not say, which a build without that field never does.
    pub host: String,
    /// When it last said something, in epoch seconds.
    pub mtime: i64,
    pub cwd: String,
    pub title: String,
    /// `t` for a title the thread recorded, `p` for its first prompt standing in.
    pub src: String,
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

/// The ids in a listing line's `children_atuin_ids`. atuin ids are bare hex, so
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

/// The threads of an `atuin threads list --style ndjson`, one per line.
///
/// **A child that does not say what kind it is counts as a subagent**: it was
/// captured before atuin recorded the kind, nearly all such are subagents, and
/// atuin's own picker takes them as such. So does a thread some other one names
/// among its children without naming a parent itself.
fn parse_list(ndjson: &str) -> Vec<Thread> {
    let kids: HashSet<&str> = ndjson.lines().flat_map(children).collect();
    ndjson
        .lines()
        .filter_map(|line| {
            // Nested values (the token counts, the parent's handle, the
            // children's ids) blanked, so a field can only be read at the top.
            let obj = crate::json::top_level(line);
            let id = field(&obj, "atuin_id").filter(|id| !id.is_empty())?;
            let parent = field(&obj, "parent_atuin_id").unwrap_or_default();
            let kind = match field(&obj, "parent_kind").filter(|k| !k.is_empty()) {
                Some(k) => k,
                None if !parent.is_empty() || kids.contains(id.as_str()) => "subagent".into(),
                None => String::new(),
            };
            let (title, src) = match field(&obj, "title").filter(|t| !t.is_empty()) {
                Some(t) => (t, "t"),
                None => (
                    crate::agents::title_from_prompt(&field(&obj, "preview").unwrap_or_default()),
                    "p",
                ),
            };
            Some(Thread {
                session: field(&obj, "session_id").unwrap_or_default(),
                agent: agent_of(&field(&obj, "harness").unwrap_or_default()).to_string(),
                host: field(&obj, "host").unwrap_or_default(),
                mtime: field(&obj, "updated_at")
                    .and_then(|t| crate::turn::epoch_ms(&t))
                    .map_or(0, |ms| ms / 1000),
                cwd: field(&obj, "cwd").unwrap_or_default(),
                id,
                parent,
                kind,
                title,
                src: src.into(),
            })
        })
        .collect()
}

/// Where the threads cache lives, beside the sessions cache.
pub fn threads_file() -> PathBuf {
    crate::paths::runtime_dir().join("threads")
}

/// The version of the threads cache format this build writes and will read.
const FORMAT: &str = "1";

/// The threads cache: a `thr <epoch> <format>` header, then one thread a line,
/// `<id> <session> <agent> <parent> <kind> <host> <mtime> <cwd> <title> <src>`,
/// tab-separated. Every text field went through `clean`, so none holds a tab.
fn cache_text(threads: &[Thread], now: i64) -> String {
    let mut s = format!("thr {} {}\n", now, FORMAT);
    for t in threads {
        s.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            t.id, t.session, t.agent, t.parent, t.kind, t.host, t.mtime, t.cwd, t.title, t.src
        ));
    }
    s
}

fn parse_cache(text: &str) -> Vec<Thread> {
    let mut lines = text.lines();
    // A cache another build wrote is one pass of staleness, not something to
    // misread: its fields may be elsewhere.
    if lines.next().and_then(|h| h.split(' ').nth(2)) != Some(FORMAT) {
        return Vec::new();
    }
    lines
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 10).then(|| Thread {
                id: f[0].into(),
                session: f[1].into(),
                agent: f[2].into(),
                parent: f[3].into(),
                kind: f[4].into(),
                host: f[5].into(),
                mtime: f[6].parse().unwrap_or(0),
                cwd: f[7].into(),
                title: f[8].into(),
                src: f[9].into(),
            })
        })
        .collect()
}

/// Every thread atuin listed at the last refresh, subagents included.
pub fn all() -> Vec<Thread> {
    std::fs::read_to_string(threads_file())
        .map(|t| parse_cache(&t))
        .unwrap_or_default()
}

fn thread(id: &str) -> Option<Thread> {
    all().into_iter().find(|t| t.id == id)
}

/// The sessions on this disk, by the id atuin knows them by.
fn local_sessions() -> HashSet<String> {
    crate::index::sessions()
        .iter()
        .filter_map(|e| thread_id(&e.agent, &e.key))
        .collect()
}

/// How far atuin's copy of a conversation must run past this disk's before this
/// disk's counts as left behind, in seconds. Capture trails the transcript by a
/// moment: on poulpy no copy that was current trailed atuin's by more than 60 s,
/// while each one continued on another machine was days behind.
const AHEAD: i64 = 300;

/// The past sessions on this disk that went on somewhere else, by the id atuin
/// knows them by: atuin's copy has said something since this disk's newest copy
/// last did.
///
/// A conversation copied to another machine and resumed there is still one
/// thread to atuin, so the copy left here would otherwise stand in for it on the
/// list, dated the day it stopped and searched only up to there, and resuming it
/// would split the conversation rather than carry it on.
///
/// **Against the newest copy here, not each one**: a conversation can sit in
/// two project directories (a repository renamed under it), one stale and one
/// current, and the stale one says nothing about whether atuin is ahead. A live
/// pane's session is never behind, since it is being written here, and a
/// subagent's thread never stands in for anything, since it is never listed.
fn behind(local: &[Session], threads: &[Thread]) -> HashSet<String> {
    let mut newest: HashMap<&str, i64> = HashMap::new();
    for t in threads.iter().filter(|t| t.kind != "subagent") {
        let m = newest.entry(t.session.as_str()).or_insert(t.mtime);
        *m = (*m).max(t.mtime);
    }
    let mut here: HashMap<String, i64> = HashMap::new();
    for e in local {
        let Some(id) = thread_id(&e.agent, &e.key) else {
            continue;
        };
        let m = if e.pane == "-" { e.mtime } else { i64::MAX };
        let h = here.entry(id).or_insert(m);
        *h = (*h).max(m);
    }
    here.into_iter()
        .filter(|(id, m)| {
            newest
                .get(id.as_str())
                .is_some_and(|&n| n > m.saturating_add(AHEAD))
        })
        .map(|(id, _)| id)
        .collect()
}

/// The sessions on this disk atuin's rows leave to this disk's own: all of
/// them but the ones left behind.
fn current(local: &[Session], behind: &HashSet<String>) -> HashSet<String> {
    local
        .iter()
        .filter_map(|e| thread_id(&e.agent, &e.key))
        .filter(|id| !behind.contains(id))
        .collect()
}

/// Whether a row of this disk's is one atuin went on past.
fn left_behind(e: &Session, behind: &HashSet<String>) -> bool {
    e.pane == "-" && thread_id(&e.agent, &e.key).is_some_and(|id| behind.contains(&id))
}

/// The past list's atuin rows: every thread this disk lacks or has only a
/// stale copy of, except subagents, in the sessions cache's own fields so the
/// list reads them alike. The version field carries the agent instead, since a
/// thread from another machine has no version anyone here can check.
///
/// **Subagents are left out**, as atuin's own picker leaves them out: the
/// listing is flat, and listed they outnumbered the conversations they work for
/// five to one (257 of 308 here). Forks and continuations stay, and the list
/// draws them under the conversation they came from.
pub fn rows() -> Vec<Session> {
    let local = crate::index::sessions();
    let threads = all();
    listed(&threads, &current(&local, &behind(&local, &threads)))
}

/// This disk's sessions with atuin's rows among them, each conversation once:
/// a copy here that atuin went on past gives way to atuin's row.
pub fn merged(local: Vec<Session>) -> Vec<Session> {
    merged_in(local, &all())
}

fn merged_in(local: Vec<Session>, threads: &[Thread]) -> Vec<Session> {
    let behind = behind(&local, threads);
    let rows = listed(threads, &current(&local, &behind));
    local
        .into_iter()
        .filter(|e| !left_behind(e, &behind))
        .chain(rows)
        .collect()
}

fn listed(all: &[Thread], local: &HashSet<String>) -> Vec<Session> {
    all.iter()
        .filter(|t| t.kind != "subagent" && !local.contains(&t.session))
        .map(|t| Session {
            mtime: t.mtime,
            said: t.mtime,
            pane: "-".into(),
            agent: AGENT.into(),
            key: t.id.clone(),
            cwd: t.cwd.clone(),
            version: t.agent.clone(),
            title: t.title.clone(),
            src: t.src.clone(),
        })
        .collect()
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
/// Called by the indexer right after the sessions cache, which the rows need:
/// that is what says which sessions are on this disk already. With atuin absent
/// or not capturing, the cache is still written, empty, so the next pass inside
/// the TTL does not ask atuin again, and turning capture off empties the list
/// within one TTL rather than leaving yesterday's threads on it.
///
/// A listing that fails keeps the cache as it was: one failed call is not
/// evidence that every thread has gone.
pub fn refresh() {
    let f = threads_file();
    if age(&f) < crate::env::num("TAIMUX_ATUIN_TTL", 30) {
        return;
    }
    let threads = if enabled() {
        let Ok(list) = run(&["threads", "list", "--style", "ndjson"]) else {
            return;
        };
        let threads = parse_list(&list);
        // The listing just taken, not the cache it is about to replace, is
        // what the last fallback reads.
        let here = run(&["info"])
            .ok()
            .and_then(|out| info_host(&out))
            .or_else(host_id_file)
            .or_else(|| recorded_here(&threads, &local_sessions()));
        sync_hosts(here);
        threads
    } else {
        Vec::new()
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let tmp = f.with_extension(format!("t{}", std::process::id()));
    if std::fs::write(&tmp, cache_text(&threads, now)).is_err()
        || std::fs::rename(&tmp, &f).is_err()
    {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    let local = crate::index::sessions();
    let listed = listed(&threads, &current(&local, &behind(&local, &threads)));
    prune_turns(&listed.iter().map(|e| e.key.as_str()).collect());
}

/// What the threads cache says about one thread.
pub fn meta(id: &str) -> Meta {
    thread(id)
        .map(|t| Meta {
            src: if t.src == "t" { "t" } else { "p" },
            cwd: t.cwd,
            version: t.agent,
            title: t.title,
        })
        .unwrap_or_default()
}

// ── Forks and continuations ─────────────────────────────────────────────────

/// For each past row, the row it was forked or continued from, where atuin
/// recorded that and the row is on the list too.
///
/// `rows` is each row's agent and key. A local row is matched to its thread by
/// the session id atuin knows it by, an atuin row by its atuin id. A fork whose
/// original is not listed (a subagent's, or one open in a pane) is followed up
/// to the nearest ancestor that is, and is a row of its own when none is.
pub fn parents(rows: &[(String, String)]) -> Vec<Option<usize>> {
    parents_in(&all(), rows)
}

fn parents_in(all: &[Thread], rows: &[(String, String)]) -> Vec<Option<usize>> {
    let by_id: HashMap<&str, &Thread> = all.iter().map(|t| (t.id.as_str(), t)).collect();
    let by_session: HashMap<&str, &Thread> = all
        .iter()
        .filter(|t| t.kind != "subagent")
        .map(|t| (t.session.as_str(), t))
        .collect();
    let of: Vec<Option<&Thread>> = rows
        .iter()
        .map(|(agent, key)| {
            if agent == AGENT {
                by_id.get(key.as_str()).copied()
            } else {
                by_session.get(thread_id(agent, key)?.as_str()).copied()
            }
        })
        .collect();
    let row_of: HashMap<&str, usize> = of
        .iter()
        .enumerate()
        .filter_map(|(i, t)| Some((t.as_ref()?.id.as_str(), i)))
        .collect();
    of.iter()
        .enumerate()
        .map(|(i, t)| {
            let mut cur = (*t)?;
            // Bounded: a chain of forks of forks is a handful deep, and a loop in
            // what atuin recorded must not hang the list.
            for _ in 0..8 {
                if !matches!(cur.kind.as_str(), "fork" | "continuation") || cur.parent.is_empty() {
                    return None;
                }
                if let Some(&j) = row_of.get(cur.parent.as_str()) {
                    return (j != i).then_some(j);
                }
                cur = by_id.get(cur.parent.as_str())?;
            }
            None
        })
        .collect()
}

// ── Which host ──────────────────────────────────────────────────────────────

/// The key-value namespace where every host's taimux writes its own name
/// against its atuin host id. atuin syncs it like everything else, so each host
/// learns the others' names without any of them being reachable from here.
const KV: &str = "taimux";

fn hosts_file() -> PathBuf {
    crate::paths::runtime_dir().join("atuin-hosts")
}

/// This host's atuin id.
///
/// `atuin info` says, from 18.24.4 on (atuinsh/atuin#4600). An older atuin
/// does not, and then the `host_id` file in its data directory does: atuin
/// moved the id into its own meta store but leaves the file in place for a
/// downgrade, so every host that ran an older atuin still has it. Failing both,
/// what atuin says recorded the threads whose sessions are on this disk.
fn own_host() -> Option<String> {
    static HOST: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    HOST.get_or_init(here).clone()
}

fn here() -> Option<String> {
    run(&["info"])
        .ok()
        .and_then(|out| info_host(&out))
        .or_else(host_id_file)
        .or_else(|| recorded_here(&all(), &local_sessions()))
}

/// The id on `atuin info`'s `host id:` line, where it prints one.
fn info_host(out: &str) -> Option<String> {
    out.lines()
        .find_map(|l| l.trim().strip_prefix("host id:"))
        .map(|id| id.trim().to_string())
        .filter(|id| is_host_id(id))
}

/// The host most of this disk's own sessions were recorded on.
fn recorded_here(all: &[Thread], local: &HashSet<String>) -> Option<String> {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for t in all
        .iter()
        .filter(|t| !t.host.is_empty() && local.contains(&t.session))
    {
        *count.entry(t.host.as_str()).or_default() += 1;
    }
    count
        .into_iter()
        .max_by_key(|(h, n)| (*n, *h))
        .map(|(h, _)| h.to_string())
}

/// The `host_id` file, which is in atuin's `data_dir` when its config sets one,
/// else in the XDG default.
fn host_id_file() -> Option<String> {
    {
        let home = std::env::var("HOME").unwrap_or_default();
        let set = run(&["config", "get", "data_dir"])
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| v.starts_with('/') || v.starts_with("~/"))
            .map(|v| match v.strip_prefix("~/") {
                Some(rest) => format!("{}/{}", home, rest),
                None => v,
            });
        let dir = set.unwrap_or_else(|| match std::env::var("XDG_DATA_HOME") {
            Ok(x) if !x.is_empty() => format!("{}/atuin", x),
            _ => format!("{}/.local/share/atuin", home),
        });
        let id = std::fs::read_to_string(Path::new(&dir).join("host_id")).ok()?;
        let id = id.trim().replace('-', "");
        is_host_id(&id).then_some(id)
    }
}

fn is_host_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What this host is called on the list: `TAIMUX_HOST`, else the first label of
/// its hostname. The variable is for a machine whose hostname is not the name it
/// is known by (a laptop named by its asset tag, reached as something shorter).
fn host_name() -> String {
    if let Some(n) = crate::env::var("TAIMUX_HOST").filter(|n| !n.trim().is_empty()) {
        return n.trim().to_string();
    }
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .and_then(|h| h.trim().split('.').next().map(str::to_string))
        .unwrap_or_default()
}

/// The host names atuin's key-value store holds, by host id.
fn kv_hosts() -> HashMap<String, String> {
    let Ok(keys) = run(&["kv", "list", "-n", KV]) else {
        return HashMap::new();
    };
    keys.lines()
        .map(str::trim)
        .filter(|k| is_host_id(k))
        .filter_map(|k| {
            let name = run(&["kv", "get", "-n", KV, k]).ok()?;
            let name = name.trim().replace('\t', " ");
            (!name.is_empty()).then(|| (k.to_string(), name))
        })
        .collect()
}

/// Put this host's name in the table when it is missing or has changed, and
/// write down the whole table for the list to read.
fn sync_hosts(here: Option<String>) {
    let mut names = kv_hosts();
    if let Some(id) = here {
        let name = host_name();
        if !name.is_empty()
            && names.get(&id) != Some(&name)
            && run(&["kv", "set", "-n", KV, "-k", &id, &name]).is_ok()
        {
            names.insert(id, name);
        }
    }
    let body: String = names
        .iter()
        .map(|(id, name)| format!("{}\t{}\n", id, name))
        .collect();
    let f = hosts_file();
    let tmp = f.with_extension(format!("t{}", std::process::id()));
    if std::fs::write(&tmp, body).is_err() || std::fs::rename(&tmp, &f).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn host_names() -> HashMap<String, String> {
    std::fs::read_to_string(hosts_file())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (id, name) = l.split_once('\t')?;
            Some((id.to_string(), name.to_string()))
        })
        .collect()
}

/// How a host shows on a row: `@name` from the table, else `@` and the last
/// eight digits of its id, the way atuin's own picker shows one.
fn host_label(host: &str, names: &HashMap<String, String>) -> String {
    match names.get(host) {
        Some(n) => format!("@{}", n),
        None => format!("@{}", &host[host.len().saturating_sub(8)..]),
    }
}

/// The atuin ids of the threads another host recorded, which the picker's
/// local-only switch leaves off the past list.
///
/// **Only what is known to be elsewhere**: a thread atuin names no host for (an
/// atuin before 18.24.4) is kept, and so is every thread when this host's own
/// id cannot be found, since then none can be placed. Hiding those would hide
/// this machine's own threads of an agent taimux has no reader for, Pi's.
/// atuin keeps the host that FIRST recorded a thread, so a conversation started
/// here and carried on elsewhere still counts as this host's.
pub fn recorded_elsewhere() -> HashSet<String> {
    let threads = all();
    if threads.is_empty() {
        return HashSet::new();
    }
    let Some(here) = own_host() else {
        return HashSet::new();
    };
    elsewhere_of(&threads, &here)
}

fn elsewhere_of(threads: &[Thread], here: &str) -> HashSet<String> {
    threads
        .iter()
        .filter(|t| !t.host.is_empty() && t.host != here)
        .map(|t| t.id.clone())
        .collect()
}

/// For every thread, by atuin id, the agent's own id for the session.
pub fn session_ids() -> HashMap<String, String> {
    all().into_iter().map(|t| (t.id, t.session)).collect()
}

/// For every thread whose host atuin names, by atuin id, the label its row
/// shows where a version would be.
pub fn host_labels() -> HashMap<String, String> {
    let names = host_names();
    all()
        .into_iter()
        .filter(|t| !t.host.is_empty())
        .map(|t| (t.id, host_label(&t.host, &names)))
        .collect()
}

// ── Live panes ──────────────────────────────────────────────────────────────

/// The session a live agent's command line names, where it names one:
/// `codex resume <id>`, `opencode -s <id>` or `--session <id>`.
fn argv_session(agent: &str, argv: &str) -> Option<String> {
    let words: Vec<&str> = argv.split_whitespace().collect();
    let after = |flag: &str| {
        words
            .iter()
            .position(|w| *w == flag)
            .and_then(|i| words.get(i + 1))
            .filter(|w| !w.starts_with('-'))
            .map(|w| w.to_string())
    };
    match agent {
        "codex" => after("resume"),
        "opencode" => after("-s").or_else(|| after("--session")).or_else(|| {
            words
                .iter()
                .find_map(|w| w.strip_prefix("--session="))
                .map(str::to_string)
        }),
        _ => None,
    }
}

/// The thread a live pane's agent is writing: the one its command line names,
/// else the newest of that agent's threads in the pane's directory, on this
/// host, that has said something since the process started.
///
/// Codex, OpenCode and Pi do not publish which conversation a pane is on, the
/// way Claude Code does, so this is a match rather than a reading: two panes of
/// the same agent in the same directory would both land on the newer one, which
/// is why every caller refuses a match two panes share.
fn pick_live<'a>(
    all: &'a [Thread],
    agent: &str,
    cwd: &str,
    started: i64,
    named: Option<&str>,
    here: Option<&str>,
) -> Option<&'a Thread> {
    let mine = |t: &&Thread| {
        t.agent == agent
            && t.kind != "subagent"
            && (t.host.is_empty() || here.is_none_or(|h| t.host == h))
    };
    if let Some(id) = named {
        return all
            .iter()
            .filter(mine)
            .find(|t| t.session == id || t.session.starts_with(id));
    }
    all.iter()
        .filter(mine)
        .filter(|t| t.cwd == cwd && t.mtime >= started - 5)
        .max_by_key(|t| t.mtime)
}

/// The thread a live Codex, OpenCode or Pi pane is on, from the threads cache,
/// or with `fresh` from a listing of its own when the cache has not caught up
/// with a session that started since it was written.
pub fn live_thread(agent: &str, pid: i32, cwd: &str, fresh: bool) -> Option<Thread> {
    if !matches!(agent, "codex" | "opencode" | "pi") {
        return None; // Claude Code says which conversation it is on itself
    }
    let named = argv_session(agent, &crate::proc::read_argv(pid).unwrap_or_default());
    let started = crate::proc::started_epoch(pid).unwrap_or(0);
    let here = own_host();
    let cached = all();
    if let Some(t) = pick_live(
        &cached,
        agent,
        cwd,
        started,
        named.as_deref(),
        here.as_deref(),
    ) {
        return Some(t.clone());
    }
    if !fresh || !enabled() {
        return None;
    }
    let listed = parse_list(&run(&["threads", "list", "--style", "ndjson"]).ok()?);
    pick_live(
        &listed,
        agent,
        cwd,
        started,
        named.as_deref(),
        here.as_deref(),
    )
    .cloned()
}

// ── Search ──────────────────────────────────────────────────────────────────

/// What atuin's own search finds for `query`, as past-list row ids, each with
/// the snippet that says why.
///
/// It is the search atuin's picker runs: every word matches a whole word,
/// ranked by relevance, over what was said and the tool calls' input and the
/// files they changed, on every machine. taimux's own matches whole substrings
/// over what was said, here, so the two find different things, and the picker
/// shows both. A hit on a session open in a pane names no row, and is dropped.
pub fn search(query: &str) -> Vec<(String, String)> {
    if query.split_whitespace().next().is_none() || !enabled() {
        return Vec::new();
    }
    let limit = crate::env::num("TAIMUX_ATUIN_HITS", 50).to_string();
    let Ok(out) = run(&[
        "threads", "search", query, "--style", "ndjson", "--limit", &limit,
    ]) else {
        return Vec::new();
    };
    let sessions = crate::index::sessions();
    let behind = behind(&sessions, &all());
    let local: HashMap<String, String> = sessions
        .into_iter()
        .filter(|e| e.pane == "-" && !left_behind(e, &behind))
        .filter_map(|e| {
            Some((
                thread_id(&e.agent, &e.key)?,
                crate::index::past_id(&e.agent, &e.key),
            ))
        })
        .collect();
    let listed: HashSet<String> = rows().into_iter().map(|e| e.key).collect();
    search_in(&out, &local, &listed)
}

fn search_in(
    ndjson: &str,
    local: &HashMap<String, String>,
    listed: &HashSet<String>,
) -> Vec<(String, String)> {
    ndjson
        .lines()
        .filter_map(|line| {
            // The session object comes first in a match, so its ids are the
            // first of their names on the line.
            let session = field(line, "session_id")?;
            let id = field(line, "atuin_id")?;
            let row = local.get(&session).cloned().or_else(|| {
                listed
                    .contains(&id)
                    .then(|| crate::index::past_id(AGENT, &id))
            })?;
            let needle = "\"preview\":{\"text\":\"";
            let at = line.find(needle)? + needle.len();
            let snip = crate::transcript::clean(&crate::transcript::json_body(&line[at..]));
            (!snip.is_empty()).then_some((row, snip))
        })
        .collect()
}

// ── What a thread said ──────────────────────────────────────────────────────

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
    thread(id).map(|t| t.mtime.max(0) as u64)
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

// ── Resume, fork, continue ──────────────────────────────────────────────────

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
        r#"{"harness":"claude-code","session_id":"b0d18757-0e7c","atuin_id":"01a1","host":"0189f306f8211b7b891de1e30d1c0e70","children_atuin_ids":["01a2","01a3"],"cwd":"/h/ha/repo","git_branch":"main","model":"opus","started_at":"2026-10-20T09:04:47.685+00:00","updated_at":"2026-10-21T17:07:42.822+00:00","message_count":961,"tokens":{"input":5,"output":2},"title":"repo: fix the \"flaky\" test","preview":"first","last_reply":"done"}"#,
        "\n",
        r#"{"harness":"claude-code","session_id":"agent-a1d6","atuin_id":"01a2","parent":{"harness":"claude-code","session_id":"b0d18757-0e7c"},"parent_kind":"subagent","parent_atuin_id":"01a1","root_atuin_id":"01a1","cwd":"/h/ha/repo/.claude/worktrees/agent-a1d6","updated_at":"2026-10-21T09:10:00+00:00","message_count":40,"tokens":{},"title":"a subagent","preview":"p","last_reply":"r"}"#,
        "\n",
        r#"{"harness":"claude-code","session_id":"f0rk","atuin_id":"01a3","parent_kind":"fork","parent_atuin_id":"01a1","root_atuin_id":"01a1","cwd":"/h/ha/repo","updated_at":"2026-10-21T18:00:00+00:00","message_count":4,"tokens":{},"title":"⑂ repo: fix the flaky test","preview":"p","last_reply":"r"}"#,
        "\n",
        r#"{"harness":"opencode","session_id":"ses_local","atuin_id":"01b1","cwd":"/h/here","git_branch":null,"model":"x","updated_at":"2026-10-01T00:00:00+00:00","message_count":3,"tokens":{},"title":"on this disk","preview":"p","last_reply":"r"}"#,
        "\n",
        r#"{"harness":"pi","session_id":"pi-1","atuin_id":"01c1","cwd":"/h/pi","git_branch":null,"model":"x","updated_at":"2026-10-02T00:00:00+00:00","message_count":2,"tokens":{},"preview":"what does the \"title\": key do\nhere","last_reply":"r"}"#,
        "\n",
        r#"{"harness":"codex","session_id":"old-child","atuin_id":"01d1","cwd":"/h/c","updated_at":"2026-10-02T00:00:00+00:00","message_count":2,"tokens":{},"title":"named only by its parent","preview":"p","last_reply":"r"}"#,
        "\n",
        r#"{"harness":"codex","session_id":"old-parent","atuin_id":"01d0","children_atuin_ids":["01d1"],"cwd":"/h/c","updated_at":"2026-10-02T00:00:00+00:00","message_count":2,"tokens":{},"title":"old","preview":"p","last_reply":"r"}"#,
        "\n"
    );

    /// Every field the list, the tree and the host labels read, and a child
    /// that does not say what kind it is taken for a subagent, as atuin does.
    #[test]
    fn the_listing_reads_into_threads() {
        let t = parse_list(LIST);
        assert_eq!(t.len(), 7);
        assert_eq!(
            t[0],
            Thread {
                id: "01a1".into(),
                session: "b0d18757-0e7c".into(),
                agent: "claude".into(),
                parent: String::new(),
                kind: String::new(),
                host: "0189f306f8211b7b891de1e30d1c0e70".into(),
                mtime: 1792602462,
                cwd: "/h/ha/repo".into(),
                title: "repo: fix the flaky test".into(),
                src: "t".into(),
            }
        );
        assert_eq!(
            (t[1].kind.as_str(), t[1].parent.as_str()),
            ("subagent", "01a1")
        );
        assert_eq!((t[2].kind.as_str(), t[2].parent.as_str()), ("fork", "01a1"));
        // no title of its own: the first prompt stands in, flattened, and a key
        // quoted inside it is not mistaken for the field
        assert_eq!(
            (t[4].agent.as_str(), t[4].title.as_str(), t[4].src.as_str()),
            ("pi", "what does the title : key do here", "p")
        );
        // listed among another's children with no kind or parent of its own
        assert_eq!(t[5].kind, "subagent");
        assert_eq!(parse_cache(&cache_text(&t, 7)), t, "the cache round-trips");
        assert!(parse_cache("thr 7 0\n01a1\tx").is_empty(), "another format");
    }

    /// A thread whose session is on this disk is left to the row taimux has,
    /// a subagent is left out, and forks stay.
    #[test]
    fn only_threads_this_disk_lacks_are_listed() {
        let local: HashSet<String> = ["ses_local".to_string()].into();
        let rows = listed(&parse_list(LIST), &local);
        let ids: Vec<&str> = rows.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(ids, ["01a1", "01a3", "01c1", "01d0"]);
        let r = &rows[0];
        assert_eq!(
            (r.agent.as_str(), r.pane.as_str(), r.version.as_str()),
            ("atuin", "-", "claude")
        );
    }

    /// A copy here that atuin's went on past gives way to atuin's row, while
    /// one that is current, or only a moment behind, keeps its own. So does a
    /// stale copy beside a current one of the same conversation, a live pane's,
    /// and one atuin knows only as a subagent's thread, which it never lists.
    #[test]
    fn a_stale_copy_here_gives_way_to_atuins_row() {
        let threads = parse_list(LIST);
        let at = |session: &str| threads.iter().find(|t| t.session == session).unwrap().mtime;
        let (oc, sub) = (at("ses_local"), at("agent-a1d6"));
        let here = |agent: &str, key: &str, mtime: i64, pane: &str| Session {
            mtime,
            said: mtime,
            pane: pane.into(),
            agent: agent.into(),
            key: key.into(),
            cwd: "/h/here".into(),
            version: "x".into(),
            title: "on this disk".into(),
            src: "t".into(),
        };
        let oc_here = |mtime: i64, pane: &str| here("opencode", "ses_local", mtime, pane);
        let rows = |local: Vec<Session>| -> Vec<String> {
            merged_in(local, &threads)
                .into_iter()
                .map(|e| format!("{}:{}:{}", e.agent, e.key, e.mtime))
                .filter(|k| {
                    ["ses_local", "01b1", "a1d6", "01a2"]
                        .iter()
                        .any(|s| k.contains(s))
                })
                .collect()
        };
        let day = 86_400;
        assert_eq!(
            rows(vec![oc_here(oc, "-")]),
            [format!("opencode:ses_local:{oc}")]
        );
        let lag = oc - 60;
        assert_eq!(
            rows(vec![oc_here(lag, "-")]),
            [format!("opencode:ses_local:{lag}")]
        );
        assert_eq!(
            rows(vec![oc_here(oc - day, "-")]),
            [format!("atuin:01b1:{oc}")],
            "went on elsewhere"
        );
        assert_eq!(
            rows(vec![oc_here(oc - day, "-"), oc_here(oc, "-")]),
            [
                format!("opencode:ses_local:{}", oc - day),
                format!("opencode:ses_local:{oc}")
            ],
            "a current copy beside it"
        );
        assert_eq!(
            rows(vec![oc_here(oc - day, "%3")]),
            [format!("opencode:ses_local:{}", oc - day)],
            "open here"
        );
        let key = "/h/.claude/projects/p/agent-a1d6.jsonl";
        assert_eq!(
            rows(vec![here("claude", key, sub - day, "-"), oc_here(oc, "-")]),
            [
                format!("claude:{key}:{}", sub - day),
                format!("opencode:ses_local:{oc}")
            ],
            "a subagent's thread"
        );
    }

    /// A fork hangs under the row it came from, whether that row is atuin's or
    /// this disk's own, and a subagent's rows never become parents.
    #[test]
    fn a_fork_hangs_under_its_original() {
        let all = parse_list(LIST);
        let rows: Vec<(String, String)> = vec![
            ("atuin".into(), "01a3".into()),
            (
                "claude".into(),
                "/h/.claude/projects/p/b0d18757-0e7c.jsonl".into(),
            ),
            ("atuin".into(), "01c1".into()),
            ("gemini".into(), "/g.jsonl".into()),
        ];
        assert_eq!(parents_in(&all, &rows), [Some(1), None, None, None]);
        // the original is not listed: the fork is a row of its own
        assert_eq!(parents_in(&all, &rows[..1]), [None]);
    }

    #[test]
    fn a_host_shows_by_name_or_by_the_end_of_its_id() {
        let names: HashMap<String, String> = [(
            "0189f306f8211b7b891de1e30d1c0e70".to_string(),
            "ha".to_string(),
        )]
        .into();
        assert_eq!(
            host_label("0189f306f8211b7b891de1e30d1c0e70", &names),
            "@ha"
        );
        assert_eq!(
            host_label("0189f31a1b5e76a7ad199c5e41341acf", &names),
            "@41341acf"
        );
        assert!(is_host_id("0189f31a1b5e76a7ad199c5e41341acf"));
        assert!(!is_host_id("0189f31a-1b5e"));
    }

    /// `atuin info`'s last section names this host from 18.24.4 on; before
    /// that it has no such line, and an error in its place is not an id.
    #[test]
    fn atuin_info_names_this_host() {
        let info = "Config files:\nclient config: \"/h/.config/atuin/config.toml\"\n\n\
                    Host info:\nhost id: 0189f31a1b5e76a7ad199c5e41341acf\n";
        assert_eq!(
            info_host(info).as_deref(),
            Some("0189f31a1b5e76a7ad199c5e41341acf")
        );
        assert_eq!(info_host("Config files:\nclient config: x\n"), None);
        assert_eq!(
            info_host("Host info:\nhost id: unknown (no meta store)\n"),
            None
        );
    }

    #[test]
    fn a_live_agent_names_its_session_on_its_command_line_or_not_at_all() {
        assert_eq!(
            argv_session("codex", "node /x/codex resume 0199-abc").as_deref(),
            Some("0199-abc")
        );
        assert_eq!(argv_session("codex", "codex resume --last"), None);
        assert_eq!(
            argv_session("opencode", "opencode -s ses_1").as_deref(),
            Some("ses_1")
        );
        assert_eq!(
            argv_session("opencode", "opencode --session=ses_2").as_deref(),
            Some("ses_2")
        );
        assert_eq!(argv_session("opencode", "opencode"), None);
        assert_eq!(argv_session("pi", "pi --session /x.jsonl"), None);
    }

    fn live(id: &str, agent: &str, cwd: &str, mtime: i64, host: &str) -> Thread {
        Thread {
            id: id.into(),
            session: format!("s-{id}"),
            agent: agent.into(),
            cwd: cwd.into(),
            mtime,
            host: host.into(),
            ..Thread::default()
        }
    }

    /// Elsewhere is a host atuin names that is not this one: a thread with no
    /// host could be this machine's, so it is never counted as another's.
    #[test]
    fn only_a_thread_another_host_recorded_is_elsewhere() {
        let here = "0189f31a1b5e76a7ad199c5e41341acf";
        let ha = "0189f306f8211b7b891de1e30d1c0e70";
        let threads = [
            live("a", "claude", "/w", 1, ha),
            live("b", "pi", "/w", 1, here),
            live("c", "claude", "/w", 1, ""),
        ];
        let far = elsewhere_of(&threads, here);
        assert_eq!(far, ["a".to_string()].into());
    }

    /// The newest of that agent's threads in that directory that has spoken
    /// since the process started, on this host; or the one its argv names.
    #[test]
    fn a_live_pane_is_matched_to_its_thread() {
        let here = "0189f31a1b5e76a7ad199c5e41341acf";
        let all = [
            live("old", "codex", "/w", 900, here),
            live("new", "codex", "/w", 1_100, here),
            live("newer-elsewhere", "codex", "/other", 1_200, here),
            live("other-agent", "opencode", "/w", 1_300, here),
            live(
                "other-host",
                "codex",
                "/w",
                1_400,
                "0189f306f8211b7b891de1e30d1c0e70",
            ),
        ];
        let pick = |named: Option<&str>| {
            pick_live(&all, "codex", "/w", 1_000, named, Some(here)).map(|t| t.id.as_str())
        };
        assert_eq!(pick(None), Some("new"));
        assert_eq!(pick(Some("s-old")), Some("old"), "the command line wins");
        // nothing said since it started: no match rather than an older one
        assert_eq!(
            pick_live(&all, "codex", "/w", 1_500, None, Some(here)).map(|t| t.id.as_str()),
            None
        );
    }

    /// A hit names the past row it belongs to: this disk's own for a local
    /// session, the atuin row for one only atuin has, none for anything else.
    #[test]
    fn a_search_hit_names_its_row() {
        let out = concat!(
            r#"{"session":{"harness":"claude-code","session_id":"loc","atuin_id":"01e1","title":"t","preview":"x"},"score":3.2,"title":{"text":"t"},"preview":{"text":"…the hba firmware check…","matches":[[5,8]]},"message_index":4}"#,
            "\n",
            r#"{"session":{"harness":"claude-code","session_id":"rem","atuin_id":"01e2","title":"t","preview":"x"},"score":2.0,"title":{"text":"t"},"preview":{"text":"…on ha…","matches":[]},"message_index":1}"#,
            "\n",
            r#"{"session":{"harness":"claude-code","session_id":"open","atuin_id":"01e3"},"score":1.0,"title":{"text":"t"},"preview":{"text":"…in a pane…","matches":[]},"message_index":1}"#,
            "\n"
        );
        let local: HashMap<String, String> =
            [("loc".to_string(), "dead:claude:/l.jsonl".to_string())].into();
        let listed: HashSet<String> = ["01e2".to_string()].into();
        assert_eq!(
            search_in(out, &local, &listed),
            [
                (
                    "dead:claude:/l.jsonl".to_string(),
                    "…the hba firmware check…".to_string()
                ),
                ("dead:atuin:01e2".to_string(), "…on ha…".to_string()),
            ]
        );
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
