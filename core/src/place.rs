//! Where a conversation ran: the tmux session and window it was last seen in.
//!
//! A pane id dies with its pane, so the sessions cache can say which pane a LIVE
//! conversation is on and nothing at all about one that has ended. Resuming one
//! used to open a bare `new-window` wherever the client happened to be, which
//! tmux then named after what ran in it: `claude`, in a session whose other
//! windows all carry names somebody chose. This remembers the window instead,
//! so Enter on a past row puts the conversation back beside the panes it used
//! to sit with, and a window it has to open carries a name rather than
//! `claude`.
//!
//! **Two writers.** The indexer pass records every live conversation it can
//! name, for every agent, each time the picker opens. Claude's `SessionStart`
//! hook records the pane a session starts in, which covers a session the picker
//! was never opened during. Both only ever record where a conversation IS, so
//! the last one to write is the right one. A third source fills in the
//! conversations that ended before either existed: tmux-resurrect's saves,
//! read once per host (`backfill_once`), which never override a live record.
//!
//! **Under `XDG_STATE_HOME`, not the runtime directory.** The window a
//! conversation ran in is worth most right after a reboot, when tmux-resurrect
//! has brought the sessions and windows back by name and every pane and window
//! id has changed. So a place is matched by its window id only on the tmux
//! server that issued it, and by session and window name on any other.
//!
//! **One file per conversation**, named after a hash of its agent and key:
//! writers never rewrite each other's lines, and a write is a rename, so a
//! reader never sees half of one.

use std::path::{Path, PathBuf};

/// Asked of every pane at once by the indexer, and of one by the hook. The
/// server's pid and start time say which tmux issued the window id: a pid alone
/// comes round again after a reboot. The window name goes last because it is
/// the one field that can hold anything.
const PANE_FMT: &str = "#{pane_id}\t#{pid}.#{start_time}\t#{session_name}\t#{window_id}\t#{window_index}\t#{automatic-rename}\t#{window_name}";

/// The windows a place can be matched against, in the same shape.
const WINDOW_FMT: &str = "#{window_id}\t#{pid}.#{start_time}\t#{session_name}\t#{window_index}\t#{automatic-rename}\t#{window_name}";

/// A record older than this is rewritten even when nothing moved, so its age
/// says when the conversation was last seen rather than when it last moved.
const REFRESH: i64 = 24 * 3600;

/// How long a place whose conversation has no file to check is kept after it
/// was last seen. One that has a file is kept exactly as long as the file is.
const KEEP: i64 = 180 * 24 * 3600;

/// Where one conversation was last seen running.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    /// When, in epoch seconds.
    pub at: i64,
    pub agent: String,
    pub key: String,
    /// The tmux server, as `<pid>.<start time>`.
    pub server: String,
    pub session: String,
    /// `@N`, which means something only to `server`.
    pub window: String,
    pub index: String,
    pub name: String,
    /// Whether somebody chose `name`, i.e. tmux's automatic-rename was off for
    /// the window. An automatic name is only whatever was running in it, so it
    /// identifies nothing and is never given to a new window.
    pub named: bool,
    pub pane: String,
}

impl Place {
    /// One line, tab-separated, behind a format tag: a file written by any other
    /// version of this is skipped rather than misread.
    pub fn line(&self) -> String {
        format!(
            "p1\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            self.at,
            self.server,
            self.session,
            self.window,
            self.index,
            if self.named { 1 } else { 0 },
            self.pane,
            self.agent,
            self.key,
            self.name
        )
    }

    pub fn parse(text: &str) -> Option<Place> {
        let line = text.lines().next()?;
        let f: Vec<&str> = line.splitn(11, '\t').collect();
        if f.len() != 11 || f[0] != "p1" {
            return None;
        }
        Some(Place {
            at: f[1].parse().ok()?,
            server: f[2].to_string(),
            session: f[3].to_string(),
            window: f[4].to_string(),
            index: f[5].to_string(),
            named: f[6] == "1",
            pane: f[7].to_string(),
            agent: f[8].to_string(),
            key: f[9].to_string(),
            name: f[10].to_string(),
        })
    }

    /// Everything but the time: what decides whether a record has to be
    /// written again.
    fn same_spot(&self, o: &Place) -> bool {
        Place {
            at: 0,
            ..self.clone()
        } == Place { at: 0, ..o.clone() }
    }
}

pub fn dir() -> PathBuf {
    crate::paths::state_dir().join("places")
}

fn file_for(agent: &str, key: &str) -> PathBuf {
    let h = crate::sha256::hex(format!("{}\t{}", agent, key).as_bytes());
    dir().join(&h[..32])
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The place a conversation was last seen, if it was ever seen in tmux here.
pub fn of(agent: &str, key: &str) -> Option<Place> {
    let p = Place::parse(&std::fs::read_to_string(file_for(agent, key)).ok()?)?;
    // A hash names the file, so the record says whose it is, and is believed
    // only when it agrees.
    (p.agent == agent && p.key == key).then_some(p)
}

/// Write a place, unless the one on disk already says the same thing and is
/// recent. The indexer offers every live conversation on every pass, and
/// nearly all of them are where they were.
pub fn save(p: &Place) -> bool {
    let f = file_for(&p.agent, &p.key);
    if let Some(old) = std::fs::read_to_string(&f)
        .ok()
        .as_deref()
        .and_then(Place::parse)
    {
        if old.same_spot(p) && p.at - old.at < REFRESH {
            return false;
        }
    }
    write(p)
}

/// Write a place, whatever is on disk: a rename over the old one.
fn write(p: &Place) -> bool {
    let f = file_for(&p.agent, &p.key);
    let Some(d) = f.parent() else { return false };
    if std::fs::create_dir_all(d).is_err() {
        return false;
    }
    let tmp = f.with_extension(format!("t{}", std::process::id()));
    if std::fs::write(&tmp, p.line()).is_ok() && std::fs::rename(&tmp, &f).is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(&tmp);
    false
}

/// A place out of one line of `PANE_FMT`, for a conversation.
fn from_pane_line(line: &str, agent: &str, key: &str, at: i64) -> Option<(String, Place)> {
    let f: Vec<&str> = line.splitn(7, '\t').collect();
    if f.len() != 7 || !f[0].starts_with('%') || !f[3].starts_with('@') {
        return None;
    }
    Some((
        f[0].to_string(),
        Place {
            at,
            agent: agent.to_string(),
            key: key.to_string(),
            server: f[1].to_string(),
            session: f[2].to_string(),
            window: f[3].to_string(),
            index: f[4].to_string(),
            named: f[5] == "0",
            pane: f[0].to_string(),
            name: f[6].to_string(),
        },
    ))
}

/// Record where each live conversation is: `(pane, agent, key)` triples, local
/// panes only. One `list-panes -a` for all of them.
pub fn record_live(live: &[(String, String, String)]) {
    if live.is_empty() {
        return;
    }
    let Some(out) = crate::tmux::ask(&["list-panes", "-a", "-F", PANE_FMT]) else {
        return;
    };
    let at = now();
    let by_pane: std::collections::HashMap<&str, &str> = out
        .lines()
        .filter_map(|l| l.split_once('\t').map(|(p, _)| (p, l)))
        .collect();
    for (pane, agent, key) in live {
        if let Some(line) = by_pane.get(pane.as_str()) {
            if let Some((_, p)) = from_pane_line(line, agent, key, at) {
                save(&p);
            }
        }
    }
}

/// Record where one conversation is, off its pane: what a `SessionStart` hook
/// does, from inside the pane, so `TMUX` already names the right server.
pub fn record_pane(pane: &str, agent: &str, key: &str) {
    if let Some(line) = crate::tmux::ask(&["display-message", "-p", "-t", pane, PANE_FMT]) {
        if let Some((got, p)) = from_pane_line(&line, agent, key, now()) {
            if got == pane {
                save(&p);
            }
        }
    }
}

/// Forget the places nothing can resume any more: a conversation whose file has
/// gone, and one with no file that has not been seen for `KEEP`. At most once a
/// day, off the mtime of a stamp, since it reads every record.
///
/// Not by membership of the sessions cache, the way the index is pruned: a
/// picker run against a throwaway tmux server, or the demo, has a cache of its
/// own, and pruning against that would forget every real place at once.
pub fn prune() {
    let d = dir();
    let stamp = d.join(".pruned");
    let fresh = std::fs::metadata(&stamp)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() < 24 * 3600);
    if fresh {
        return;
    }
    let Ok(rd) = std::fs::read_dir(&d) else {
        return;
    };
    let _ = std::fs::write(&stamp, b"");
    let now = now();
    for e in rd.flatten() {
        let path = e.path();
        // The stamps (`.pruned`, `.backfilled`) are not records.
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if stale(Place::parse(&text).as_ref(), now, &path) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn stale(p: Option<&Place>, now: i64, path: &Path) -> bool {
    let Some(p) = p else {
        // Not a record: half of a write that died, or another version's. Left a
        // day, so a write in flight is never taken for litter.
        return std::fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() > 24 * 3600);
    };
    if p.key.starts_with('/') {
        return !Path::new(&p.key).exists();
    }
    now - p.at > KEEP
}

// ---- where a conversation goes back to.

/// A window as `WINDOW_FMT` describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Win {
    pub id: String,
    pub server: String,
    pub session: String,
    pub index: String,
    pub named: bool,
    pub name: String,
}

impl Win {
    pub fn parse(line: &str) -> Option<Win> {
        let f: Vec<&str> = line.splitn(6, '\t').collect();
        if f.len() != 6 || !f[0].starts_with('@') {
            return None;
        }
        Some(Win {
            id: f[0].to_string(),
            server: f[1].to_string(),
            session: f[2].to_string(),
            index: f[3].to_string(),
            named: f[4] == "0",
            name: f[5].to_string(),
        })
    }
}

/// Every window on this tmux server.
pub fn windows() -> Vec<Win> {
    crate::tmux::ask(&["list-windows", "-a", "-F", WINDOW_FMT])
        .map(|o| o.lines().filter_map(Win::parse).collect())
        .unwrap_or_default()
}

/// Where to open a conversation again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    /// The window it ran in is still there: back into it, as a pane of its own.
    /// Its session and name come along for the case where the window has no
    /// room left for another pane, which then gets a window beside it.
    Into {
        window: String,
        session: String,
        name: String,
    },
    /// A window of its own, named `name`: in `session` when the session it ran
    /// in is still there, else wherever the client is.
    Window {
        session: Option<String>,
        name: String,
    },
    /// The pane it ran in is still there, sitting at a shell that stays, with
    /// nothing running in it: the resume is typed there, the way a restart types
    /// one. `cd` is the conversation's directory when the shell has moved away
    /// from it since. `or` is where it goes when the pane cannot be typed into
    /// after all, which tmux only says once it is tried.
    Shell {
        pane: String,
        cd: Option<String>,
        or: Box<Spot>,
    },
}

/// The name a window gets when nobody chose one for it: the last component of
/// the directory the conversation ran in, which is what a project is called.
/// `~` for the home directory, whose own name says nothing, and the agent's
/// name when there is no directory at all.
pub fn name_for(cwd: &str, home: &str, agent: &str) -> String {
    let cwd = cwd.trim_end_matches('/');
    if !home.is_empty() && cwd == home.trim_end_matches('/') {
        return "~".into();
    }
    match cwd.rsplit('/').next() {
        Some(b) if !b.is_empty() => b.to_string(),
        _ => agent.to_string(),
    }
}

/// The decision, as a pure function of what was recorded and what is there now.
///
/// 1. On the same tmux server, the window id, wherever that window has been
///    moved or however it has been renamed since.
/// 2. A window in the same session under the same name, which is how
///    tmux-resurrect brings a window back after a reboot. Only for a name
///    somebody chose: every window running claude is called `claude` while
///    automatic-rename is on, so that name would pick one at random. Several
///    under the one name: the one at the same index, else the first.
/// 3. A new window in the same session, under the window's name when somebody
///    chose it, else `fallback`.
/// 4. A new window wherever the client is, named the same way.
pub fn spot(place: Option<&Place>, wins: &[Win], fallback: &str) -> Spot {
    let Some(p) = place else {
        return Spot::Window {
            session: None,
            name: fallback.to_string(),
        };
    };
    let into = |w: &Win| Spot::Into {
        window: w.id.clone(),
        session: w.session.clone(),
        name: if w.named {
            w.name.clone()
        } else {
            fallback.to_string()
        },
    };
    if let Some(w) = wins
        .iter()
        .find(|w| w.server == p.server && w.id == p.window)
    {
        return into(w);
    }
    let name = if p.named && !p.name.is_empty() {
        p.name.clone()
    } else {
        fallback.to_string()
    };
    if p.named {
        let same: Vec<&Win> = wins
            .iter()
            .filter(|w| w.session == p.session && w.named && w.name == p.name)
            .collect();
        if let Some(w) = same.iter().find(|w| w.index == p.index).or(same.first()) {
            return into(w);
        }
    }
    let session = wins
        .iter()
        .any(|w| w.session == p.session)
        .then(|| p.session.clone());
    Spot::Window { session, name }
}

/// Where a conversation goes back to, asked of tmux now: the pane it ran in
/// when that is idle at a shell (see `shell_at`), else what `spot` decides.
pub fn spot_for(agent: &str, key: &str, cwd: &str) -> Spot {
    let home = std::env::var("HOME").unwrap_or_default();
    let fallback = name_for(cwd, &home, agent);
    let Some(p) = of(agent, key) else {
        return spot(None, &[], &fallback);
    };
    let there = spot(Some(&p), &windows(), &fallback);
    match idle_shell(&p) {
        Some((pane, path)) => Spot::Shell {
            pane,
            cd: (path.trim_end_matches('/') != cwd.trim_end_matches('/')).then(|| cwd.to_string()),
            or: Box::new(there),
        },
        None => there,
    }
}

/// What a recorded pane is doing now, in one ask. The id comes back so a pane
/// that has gone is told from one that answered: tmux 3.7 expands a format for
/// a pane that is not there to nothing, and still succeeds.
const SHELL_FMT: &str = "#{pane_id}\t#{pid}.#{start_time}\t#{pane_pid}\t#{pane_dead}\t#{pane_in_mode}\t#{pane_current_path}";

/// The pane a conversation ran in, and the directory its shell is in, when the
/// resume can be typed straight into it.
fn idle_shell(p: &Place) -> Option<(String, String)> {
    if !p.pane.starts_with('%') || p.server.is_empty() {
        return None;
    }
    let line = crate::tmux::ask(&["display-message", "-p", "-t", &p.pane, SHELL_FMT])?;
    let pid: i32 = line.split('\t').nth(2)?.parse().ok()?;
    let argv = crate::conv::argv_of(pid);
    let tpgid = crate::proc::tpgid_of(pid)?;
    shell_at(&line, p, &argv, tpgid)
}

/// The decision behind `idle_shell`, as a pure function of what was read.
///
/// All of it has to hold, because the alternative to a split pane is keys
/// typed into a terminal somebody else may be using:
///
/// - **the same pane on the same tmux server**: a pane id means nothing to any
///   other, and comes back with the pane's own answer or not at all;
/// - **alive, and not in copy mode**, which would take the keys as its own;
/// - **a shell that stays** at the root of the pane, as a login or
///   interactive one does: a `sh -c` started to run a command, the way taimux
///   opens one, exits with it, and anything else is not a shell;
/// - **nothing in the foreground but that shell**: an interactive shell gives
///   each command its own process group, so the terminal's foreground group is
///   the shell's own only while it waits at its prompt.
pub fn shell_at(line: &str, p: &Place, argv: &[String], tpgid: i64) -> Option<(String, String)> {
    let f: Vec<&str> = line.splitn(6, '\t').collect();
    if f.len() != 6 || f[0] != p.pane || f[1] != p.server {
        return None;
    }
    let pid: i64 = f[2].parse().ok()?;
    if f[3] != "0" || f[4] != "0" || pid <= 0 || tpgid != pid {
        return None;
    }
    crate::proc::shell_that_stays(argv).then(|| (f[0].to_string(), f[5].to_string()))
}

/// The name a window opened for a conversation gets when it is not going back
/// into one: the name of the window it ran in when somebody chose that, else
/// `name_for`. What a handoff's window is called.
pub fn window_name(agent: &str, key: &str, cwd: &str) -> String {
    match of(agent, key) {
        Some(p) if p.named && !p.name.is_empty() => p.name,
        _ => name_for(cwd, &std::env::var("HOME").unwrap_or_default(), agent),
    }
}

// ---- what tmux-resurrect remembers, for conversations that ended before this.

/// The places a tmux-resurrect save file holds: one per claude pane whose
/// command resumes a conversation, which is what `taimux resurrect` writes into
/// every save. No server and no ids, since those died with the server that
/// saved it, so such a place is only ever matched by session and window name.
///
/// `window` lines carry the name and whether automatic-rename was on; `pane`
/// lines carry the session, the window index and the command, field 11, behind
/// the `:` resurrect puts there.
pub fn from_resurrect(save: &str, at: i64) -> Vec<Place> {
    let mut wins: std::collections::HashMap<(&str, &str), (&str, bool)> =
        std::collections::HashMap::new();
    for l in save.lines().filter(|l| l.starts_with("window\t")) {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() >= 8 {
            let name = f[3].strip_prefix(':').unwrap_or(f[3]);
            wins.insert((f[1], f[2]), (name, f[7] == "off"));
        }
    }
    let mut out = Vec::new();
    for l in save.lines().filter(|l| l.starts_with("pane\t")) {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 11 {
            continue;
        }
        let cmd = f[10].strip_prefix(':').unwrap_or(f[10]);
        if crate::panes::agent_of(cmd) != Some("claude") {
            continue;
        }
        let Some(key) = resumed(cmd) else { continue };
        let (name, named) = wins.get(&(f[1], f[2])).copied().unwrap_or(("", false));
        out.push(Place {
            at,
            agent: "claude".into(),
            key,
            session: f[1].to_string(),
            index: f[2].to_string(),
            name: name.to_string(),
            named,
            ..Place::default()
        });
    }
    out
}

/// The transcript a claude command line resumes: the word after `--resume` or
/// `-r`, a path as `taimux resurrect` writes it, or a session id, which is
/// looked up.
fn resumed(cmd: &str) -> Option<String> {
    let words: Vec<&str> = cmd.split_whitespace().collect();
    let i = words.iter().position(|w| *w == "--resume" || *w == "-r")?;
    let v = words.get(i + 1)?.trim_matches(|c| c == '\'' || c == '"');
    if v.starts_with('/') {
        return Some(v.to_string());
    }
    if v.is_empty() || v.starts_with('-') {
        return None;
    }
    crate::conv::transcript_by_id(v).map(|t| t.to_string_lossy().into_owned())
}

/// Where tmux-resurrect keeps its saves: its `@resurrect-dir` option when tmux
/// has one, else the first of its two defaults that exists.
pub fn resurrect_dir() -> Option<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    if let Some(d) = crate::tmux::ask(&["show-options", "-gqv", "@resurrect-dir"])
        .filter(|d| !d.trim().is_empty())
    {
        let d = d.trim();
        let d = d
            .strip_prefix("~/")
            .map(|r| format!("{}/{}", home, r))
            .unwrap_or_else(|| d.replace("$HOME", &home));
        return Some(PathBuf::from(d));
    }
    let data = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| format!("{}/.local/share", home));
    [
        PathBuf::from(&home).join(".tmux/resurrect"),
        PathBuf::from(data).join("tmux/resurrect"),
    ]
    .into_iter()
    .find(|d| d.is_dir())
}

/// Seed the places of conversations that ended before anything recorded them,
/// out of every save in `dir`, oldest first so the newest says where each one
/// was last.
///
/// **A place recorded live always wins**, whatever the age of either: it names
/// the server and the window id, which a save cannot. Otherwise a save replaces
/// only an older place. Answers how many saves were read and how many places
/// were written.
pub fn backfill(dir: &Path) -> (usize, usize) {
    let mut saves: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("tmux_resurrect_") && n.ends_with(".txt"))
        })
        .collect();
    // The name carries the save's time, so it sorts the saves by it.
    saves.sort();
    let mut newest: std::collections::HashMap<String, Place> = std::collections::HashMap::new();
    for save in &saves {
        let at = std::fs::metadata(save)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        let text = std::fs::read_to_string(save).unwrap_or_default();
        for p in from_resurrect(&text, at) {
            newest.insert(p.key.clone(), p);
        }
    }
    let mut wrote = 0;
    for p in newest.values() {
        let old = of(&p.agent, &p.key);
        if old
            .as_ref()
            .is_some_and(|o| !o.server.is_empty() || o.at >= p.at)
        {
            continue;
        }
        if write(p) {
            wrote += 1;
        }
    }
    (saves.len(), wrote)
}

/// Backfill once per host, off a stamp, so a host seeds itself on the first
/// indexer pass after it gets this version, and never again.
pub fn backfill_once() {
    let stamp = dir().join(".backfilled");
    if stamp.exists() {
        return;
    }
    if std::fs::create_dir_all(dir()).is_err() {
        return;
    }
    let _ = std::fs::write(&stamp, b"");
    if let Some(d) = resurrect_dir() {
        backfill(&d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place() -> Place {
        Place {
            at: 1_700_000_000,
            agent: "claude".into(),
            key: "/h/.claude/projects/p/a.jsonl".into(),
            server: "100.1690000000".into(),
            session: "main".into(),
            window: "@5".into(),
            index: "2".into(),
            name: "had".into(),
            named: true,
            pane: "%26".into(),
        }
    }

    fn win(id: &str, server: &str, session: &str, index: &str, name: &str, named: bool) -> Win {
        Win {
            id: id.into(),
            server: server.into(),
            session: session.into(),
            index: index.into(),
            named,
            name: name.into(),
        }
    }

    #[test]
    fn a_place_round_trips_through_its_line() {
        let p = place();
        assert_eq!(Place::parse(&p.line()), Some(p.clone()));
        // a window name may hold a tab: it is the last field, so it survives
        let q = Place {
            name: "a\tb".into(),
            named: false,
            ..p
        };
        assert_eq!(Place::parse(&q.line()), Some(q));
    }

    #[test]
    fn a_line_from_another_version_is_skipped() {
        assert_eq!(Place::parse("p0\t1\t2"), None);
        assert_eq!(Place::parse(""), None);
        assert_eq!(
            Place::parse("p1\tnot-a-time\ta\tb\tc\td\t1\te\tf\tg\th"),
            None
        );
    }

    #[test]
    fn a_pane_line_says_whether_the_name_was_chosen() {
        let (pane, p) = from_pane_line(
            "%26\t100.1690000000\tmain\t@5\t2\t0\thad",
            "claude",
            "/k.jsonl",
            7,
        )
        .unwrap();
        assert_eq!(pane, "%26");
        assert!(p.named, "automatic-rename off means somebody named it");
        assert_eq!((p.window.as_str(), p.name.as_str()), ("@5", "had"));
        let (_, p) = from_pane_line("%3\t1.2\tmain\t@1\t1\t1\tclaude", "claude", "/k", 7).unwrap();
        assert!(!p.named);
        // tmux printing something that is not a pane line is not a place
        assert!(from_pane_line("fakesess", "claude", "/k", 7).is_none());
    }

    #[test]
    fn the_same_window_on_the_same_server_wins_whatever_it_is_called_now() {
        let wins = [
            win("@5", "100.1690000000", "other", "9", "renamed", true),
            win("@6", "100.1690000000", "main", "2", "had", true),
        ];
        assert_eq!(
            spot(Some(&place()), &wins, "proj"),
            Spot::Into {
                window: "@5".into(),
                session: "other".into(),
                name: "renamed".into()
            }
        );
    }

    /// After a reboot every id is new, and the window comes back by name.
    #[test]
    fn on_another_server_the_window_is_found_by_session_and_name() {
        let wins = [
            win("@0", "200.1700000000", "main", "1", "ha", true),
            win("@1", "200.1700000000", "main", "2", "had", true),
            win("@9", "200.1700000000", "adm", "2", "had", true),
        ];
        assert_eq!(
            spot(Some(&place()), &wins, "proj"),
            Spot::Into {
                window: "@1".into(),
                session: "main".into(),
                name: "had".into()
            }
        );
        // two of that name: the one at the same index
        let wins = [
            win("@3", "200.1", "main", "7", "had", true),
            win("@4", "200.1", "main", "2", "had", true),
        ];
        assert!(
            matches!(spot(Some(&place()), &wins, "p"), Spot::Into { window, .. } if window == "@4")
        );
    }

    /// `claude` names whichever window runs it, so it identifies none of them.
    #[test]
    fn an_automatic_name_never_finds_a_window() {
        let p = Place {
            name: "claude".into(),
            named: false,
            server: "old".into(),
            ..place()
        };
        let wins = [win("@1", "new", "main", "2", "claude", false)];
        assert_eq!(
            spot(Some(&p), &wins, "taimux"),
            Spot::Window {
                session: Some("main".into()),
                name: "taimux".into()
            }
        );
    }

    #[test]
    fn a_window_that_has_gone_gets_a_new_one_in_its_session_under_its_name() {
        let wins = [win("@0", "200.1", "main", "1", "ha", true)];
        assert_eq!(
            spot(Some(&place()), &wins, "proj"),
            Spot::Window {
                session: Some("main".into()),
                name: "had".into()
            }
        );
    }

    #[test]
    fn a_session_that_has_gone_leaves_the_window_where_the_client_is() {
        let wins = [win("@0", "200.1", "adm", "1", "gopass", true)];
        assert_eq!(
            spot(Some(&place()), &wins, "proj"),
            Spot::Window {
                session: None,
                name: "had".into()
            }
        );
        assert_eq!(
            spot(None, &wins, "proj"),
            Spot::Window {
                session: None,
                name: "proj".into()
            }
        );
    }

    #[test]
    fn a_new_window_is_named_after_the_project() {
        assert_eq!(
            name_for("/home/p/workspaces/ai/taimux", "/home/p", "claude"),
            "taimux"
        );
        assert_eq!(name_for("/home/p/w/x/", "/home/p", "claude"), "x");
        assert_eq!(name_for("/home/p", "/home/p", "claude"), "~");
        assert_eq!(name_for("/home/p/", "/home/p", "claude"), "~");
        assert_eq!(name_for("", "/home/p", "codex"), "codex");
        assert_eq!(name_for("/", "/home/p", "codex"), "codex");
    }

    #[test]
    fn a_place_is_written_when_it_moved_and_not_when_it_did_not() {
        let _g = crate::env::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let had = std::env::var_os("XDG_STATE_HOME");
        let root = std::env::temp_dir().join(format!("taimux-place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::env::set_var("XDG_STATE_HOME", &root);

        let p = place();
        assert!(save(&p), "the first sighting is written");
        assert_eq!(of(&p.agent, &p.key), Some(p.clone()));
        assert!(
            !save(&Place {
                at: p.at + 60,
                ..p.clone()
            }),
            "nothing moved"
        );
        assert!(
            save(&Place {
                at: p.at + REFRESH,
                ..p.clone()
            }),
            "a day on, it is written again so its age stays true"
        );
        let moved = Place {
            at: p.at + REFRESH + 1,
            window: "@9".into(),
            ..p.clone()
        };
        assert!(save(&moved), "a move is written at once");
        assert_eq!(of(&p.agent, &p.key), Some(moved));
        assert_eq!(
            of("codex", &p.key),
            None,
            "another agent's key is another place"
        );

        match had {
            Some(v) => std::env::set_var("XDG_STATE_HOME", v),
            None => std::env::remove_var("XDG_STATE_HOME"),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_places_nothing_can_resume_are_forgotten() {
        let d = std::env::temp_dir().join(format!("taimux-stale-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let tr = d.join("a.jsonl");
        std::fs::write(&tr, "").unwrap();
        let now = 1_800_000_000;
        let on_disk = Place {
            key: tr.to_string_lossy().into_owned(),
            at: 0,
            ..place()
        };
        assert!(
            !stale(Some(&on_disk), now, &d),
            "its file is there, however old"
        );
        let gone = Place {
            key: d.join("gone.jsonl").to_string_lossy().into_owned(),
            at: now,
            ..place()
        };
        assert!(stale(Some(&gone), now, &d), "its file has gone");
        let db = Place {
            agent: "opencode".into(),
            key: "ses_1".into(),
            at: now - KEEP + 1,
            ..place()
        };
        assert!(!stale(Some(&db), now, &d));
        assert!(stale(
            Some(&Place {
                at: now - KEEP - 1,
                ..db
            }),
            now,
            &d
        ));
        let _ = std::fs::remove_dir_all(&d);
    }

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// Typed into only when every condition holds: the alternative to a new
    /// pane is keys landing in a terminal somebody else may be using.
    #[test]
    fn a_resume_is_typed_only_into_a_shell_waiting_at_its_prompt() {
        let p = place(); // pane %26 on server 100.1690000000
        let ok = "%26\t100.1690000000\t4242\t0\t0\t/w/had";
        let bash = argv(&["-bash"]);
        assert_eq!(
            shell_at(ok, &p, &bash, 4242),
            Some(("%26".into(), "/w/had".into()))
        );
        assert!(shell_at(ok, &p, &argv(&["/usr/bin/zsh", "-l"]), 4242).is_some());
        // something running in it: the foreground group is that command's
        assert_eq!(shell_at(ok, &p, &bash, 5000), None);
        // a command shell, the way taimux opens a pane, exits with its command
        assert_eq!(
            shell_at(ok, &p, &argv(&["sh", "-c", "command claude"]), 4242),
            None
        );
        // not a shell at all
        assert_eq!(shell_at(ok, &p, &argv(&["vim", "x"]), 4242), None);
        // dead, or in copy mode, which would take the keys as its own
        assert_eq!(
            shell_at("%26\t100.1690000000\t4242\t1\t0\t/w", &p, &bash, 4242),
            None
        );
        assert_eq!(
            shell_at("%26\t100.1690000000\t4242\t0\t1\t/w", &p, &bash, 4242),
            None
        );
        // another server's pane by the same id, or a pane that has gone
        assert_eq!(
            shell_at("%26\t999.1\t4242\t0\t0\t/w", &p, &bash, 4242),
            None
        );
        assert_eq!(shell_at("\t\t\t\t\t", &p, &bash, 4242), None);
    }

    const SAVE: &str = "\
window\tmain\t2\t:had\t1\t:*\tlayout\toff
window\tmain\t4\t:claude\t0\t:-\tlayout\ton
pane\tmain\t2\t1\t:*\t1\ttitle\t:/w/had\t1\tclaude\t:command claude --permission-mode auto --resume /h/.claude/projects/p/a.jsonl
pane\tmain\t2\t1\t:*\t2\ttitle\t:/w/had\t0\tbash\t:
pane\tmain\t4\t0\t:-\t1\ttitle\t:/w/x\t1\tclaude\t:claude --resume '/h/.claude/projects/p/b.jsonl'
pane\tmain\t4\t0\t:-\t2\ttitle\t:/w/x\t0\tclaude\t:claude -p --resume /h/c.jsonl
pane\tmain\t4\t0\t:-\t3\ttitle\t:/w/x\t0\tclaude\t:command claude
";

    #[test]
    fn a_resurrect_save_gives_each_resumed_claude_pane_its_window() {
        let got = from_resurrect(SAVE, 99);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].key, "/h/.claude/projects/p/a.jsonl");
        assert_eq!(
            (
                got[0].session.as_str(),
                got[0].index.as_str(),
                got[0].name.as_str()
            ),
            ("main", "2", "had")
        );
        assert!(got[0].named, "automatic-rename off");
        assert!(got[0].server.is_empty() && got[0].window.is_empty() && got[0].pane.is_empty());
        assert_eq!(got[0].at, 99);
        // quotes come off; automatic-rename on means the name is no one's choice
        assert_eq!(got[1].key, "/h/.claude/projects/p/b.jsonl");
        assert!(!got[1].named);
        // a headless claude and one resuming nothing are not places
    }

    #[test]
    fn a_save_never_overrides_a_place_recorded_live() {
        let _g = crate::env::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let had = std::env::var_os("XDG_STATE_HOME");
        let root = std::env::temp_dir().join(format!("taimux-backfill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::env::set_var("XDG_STATE_HOME", root.join("state"));
        let saves = root.join("resurrect");
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("tmux_resurrect_20261201T100000.txt"), SAVE).unwrap();
        std::fs::write(saves.join("last"), SAVE).unwrap();

        // b was seen live, long ago; a never was
        let live = Place {
            key: "/h/.claude/projects/p/b.jsonl".into(),
            at: 1,
            ..place()
        };
        assert!(write(&live));
        assert_eq!(backfill(&saves), (1, 1), "one save read, only a written");
        assert_eq!(of("claude", "/h/.claude/projects/p/b.jsonl"), Some(live));
        let a = of("claude", "/h/.claude/projects/p/a.jsonl").expect("seeded");
        assert_eq!((a.session.as_str(), a.name.as_str()), ("main", "had"));
        // a second run has nothing newer to say
        assert_eq!(backfill(&saves), (1, 0));

        match had {
            Some(v) => std::env::set_var("XDG_STATE_HOME", v),
            None => std::env::remove_var("XDG_STATE_HOME"),
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
