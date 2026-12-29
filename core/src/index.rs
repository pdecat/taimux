//! Reading the search index and the sessions cache.
//!
//! Step 5 of removing fzf. The picker's two remaining features both live in
//! files the bash indexer writes, so this READS those files rather than porting
//! the writer with them. That keeps the step small and keeps both implementations
//! working off one copy of the data, which is also what makes them diffable.
//! Moving the writer is the rest of stage 4 and it is a separate job.
//!
//! Two formats, both deliberately built for a shell to read with one `read`:
//!
//! ```text
//! index/<pane id with everything awkward flattened>
//!   idx <fingerprint of what has been indexed> <epoch> <pane id> <key>
//!   <the blob, one line, no tabs>
//!
//! sessions
//!   sess <epoch> 4
//!   <mtime> <pane|-> <agent> <key> <cwd> <version> <title> <t|p> <said>
//! ```
//!
//! One index file per PANE, not per transcript: the pane is what the list is
//! keyed by, and a `/clear` moving a pane onto a new conversation is then just a
//! header naming a transcript that is no longer this pane's.
//!
//! `mtime` is when the conversation's store last changed, and only says whether to
//! read it again; `said` is when it last said something, which is what the list
//! shows and sorts on. Both are epoch seconds.
//!
//! The `4` on the sessions header is a format version, and the only thing that
//! reads it is the check that refuses an older file. There is nothing to migrate:
//! this cache lives in `XDG_RUNTIME_DIR`, dies with the boot, and is rewritten
//! whole on every pass, so a version taimux does not recognise is one pass of
//! staleness rather than a problem.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// Enough context to read a hit as a phrase, and no more: a snippet has to fit on
/// a row behind a label and a summary. The preview is where the wide version of
/// the same thing lives.
const ROW_CTX: usize = 20;
const PREVIEW_CTX: usize = 46;

pub fn index_dir() -> PathBuf {
    crate::paths::runtime_dir().join("index")
}

/// An index file's name: the pane id with everything awkward flattened out, so a
/// remote id (`ha:%6`) is a legal filename. The id itself is carried IN the file
/// rather than reverse-engineered from the name.
pub fn key_for(pane: &str) -> String {
    pane.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

pub fn sessions_file() -> PathBuf {
    crate::paths::runtime_dir().join("sessions")
}

/// The query split the way the picker splits it. **Case-insensitive, always.**
///
/// It was fzf's smart case until now: all lower case matched either way, and a
/// capital anywhere made the whole query literal. That is a reasonable default
/// for matching file names and a poor one for matching what was SAID. You do
/// not remember two days later how a hostname, an error string or a URL was
/// capitalised, and one capital turned every term strict at once, so a pasted
/// link with a capital in its path quietly matched nothing at all while the
/// same link typed in lower case matched fine. The row matcher folds the same
/// way, so the row and the transcript behind it still never disagree about what
/// a capital means.
pub struct Query {
    /// Already folded, since the haystack is.
    pub terms: Vec<String>,
}

impl Query {
    pub fn new(q: &str) -> Query {
        Query {
            terms: q.split_whitespace().map(|t| t.to_lowercase()).collect(),
        }
    }

    fn haystack(&self, line: &str) -> String {
        line.to_lowercase()
    }
}

/// One index file, split into the pane it is about and its blob.
fn read_entry(path: &std::path::Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    let head: Vec<&str> = lines.next()?.split(' ').collect();
    // Anything that is not a well-formed header is a file being rewritten under
    // us or left by an older version, and it is skipped rather than guessed at.
    if head.first() != Some(&"idx") || head.len() < 4 {
        return None;
    }
    Some((head[3].to_string(), lines.next().unwrap_or("").to_string()))
}

/// Take one window of context around a hit, marking each end that was cut.
///
/// Character-wise, not byte-wise: a snippet cut mid-character is not text any
/// more, and these blobs carry whatever the sessions said.
///
/// `at` is an offset into the FOLDED blob and the window is cut from the
/// original, which for a handful of characters are not the same length: `İ`
/// lower-cases to two. So both ends are clamped, since the alternative to a
/// window a character or two out of place is a panicking picker.
fn window(blob: &str, at: usize, len: usize, ctx: usize) -> String {
    let chars: Vec<char> = blob.chars().collect();
    let s = at.saturating_sub(ctx).min(chars.len());
    let e = (at + len + ctx).clamp(s, chars.len());
    let mut out = String::new();
    if s > 0 {
        out.push('…');
    }
    out.extend(&chars[s..e]);
    if e < chars.len() {
        out.push('…');
    }
    out
}

/// Where a term is in the blob, as a CHARACTER offset.
fn find_at(hay: &str, term: &str) -> Option<(usize, usize)> {
    let b = hay.find(term)?;
    Some((hay[..b].chars().count(), term.chars().count()))
}

/// Which conversations a search reads.
///
/// The index keeps the live panes' and the past list's side by side, and a list
/// can only ever show its own: a hit in a past conversation has no row among the
/// panes. Reading them all on every keystroke was a tolerable waste while the
/// live lists searched only on ctrl-t; searching there by default made it 794
/// files a keystroke where 38 could ever match.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    /// Everything, for `taimux snips`.
    All,
    /// The panes', this host's and other hosts'.
    Live,
    /// The past list's.
    Past,
}

impl Scope {
    /// Decided on the FILE NAME, so a file outside the scope is never opened.
    fn wants(self, file: &str) -> bool {
        match self {
            Scope::All => true,
            Scope::Live => !is_past_file(file),
            Scope::Past => is_past_file(file),
        }
    }
}

/// Whether an index file is a past conversation's. Its row id is
/// `dead:<agent>:<key>`, so its name opens with `dead_` and then the agent's
/// name, a letter. The letter is the part that matters: a pane on a host called
/// `dead` is `dead:%6`, filed as `dead__6`, and it is a live one.
fn is_past_file(name: &str) -> bool {
    name.strip_prefix("dead_")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// pane id to the snippet that says why that row is in the list.
///
/// Every term has to be in the blob, the same rule the row is kept by. A row
/// whose session merely mentions one of them is not a hit.
pub fn snippets(q: &Query, scope: Scope) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if q.terms.is_empty() {
        return out;
    }
    let Ok(dir) = std::fs::read_dir(index_dir()) else {
        return out;
    };
    for e in dir.flatten() {
        if !scope.wants(&e.file_name().to_string_lossy()) {
            continue;
        }
        let Some((pane, blob)) = read_entry(&e.path()) else {
            continue;
        };
        if let Some(s) = snippet(q, &blob) {
            out.insert(pane, s);
        }
    }
    out
}

/// The same, for rows indexed under another id than their own, as
/// `(row id, index id)`: agent view's background sessions, whose text is filed
/// as the conversation it is and whose rows are named after their job. Only
/// their own files are opened, a handful where the history is a thousand.
pub fn snippets_of(q: &Query, rows: &[(String, String)]) -> HashMap<String, String> {
    rows.iter()
        .filter_map(|(row, id)| {
            let (_, blob) = read_entry(&index_dir().join(key_for(id)))?;
            Some((row.clone(), snippet(q, &blob)?))
        })
        .collect()
}

/// What a blob shows for a query, or None unless every term is in it.
fn snippet(q: &Query, blob: &str) -> Option<String> {
    if q.terms.is_empty() {
        return None;
    }
    let hay = q.haystack(blob);
    let mut parts: Vec<String> = Vec::new();
    for t in &q.terms {
        let (at, len) = find_at(&hay, t)?;
        parts.push(window(blob, at, len, ROW_CTX));
    }
    Some(parts.join(" · "))
}

/// One place a term lands, split so the caller can pick the term out however it
/// draws: the picker styles a span, `taimux preview` writes reverse video.
pub struct Hit {
    pub before: String,
    pub term: String,
    pub after: String,
    /// Whether text was cut off that side, i.e. whether an ellipsis belongs there.
    pub cut_left: bool,
    pub cut_right: bool,
}

/// The wide version, for the preview: several windows of context rather than
/// one, since this is where you find out whether the hit is the one you were
/// after before jumping to it.
///
/// Context is around the FIRST term, which is the one the eye is looking for,
/// but every term still has to be in the blob: the same rule the row was kept
/// by, or the preview would explain a match the list did not actually make.
pub fn preview_hits(pane: &str, q: &Query, want: usize) -> Vec<Hit> {
    let Some((_, blob)) = read_entry(&index_dir().join(key_for(pane))) else {
        return Vec::new();
    };
    let hay = q.haystack(&blob);
    if q.terms.is_empty() || q.terms.iter().any(|t| !hay.contains(t.as_str())) {
        return Vec::new();
    }
    let first = &q.terms[0];
    if first.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = blob.chars().collect();
    let mut out = Vec::new();
    let mut from = 0usize;
    while out.len() < want {
        let Some(b) = hay[from..].find(first.as_str()) else {
            break;
        };
        // Clamped for the same reason `window` clamps: this offset is into the
        // folded blob and the text is cut from the original.
        let at = hay[..from + b].chars().count().min(chars.len());
        let len = first.chars().count();
        let s = at.saturating_sub(PREVIEW_CTX);
        let e = (at + len + PREVIEW_CTX).clamp(at, chars.len());
        out.push(Hit {
            before: chars[s..at].iter().collect(),
            term: chars[at..(at + len).min(chars.len())].iter().collect(),
            after: chars[(at + len).min(e)..e].iter().collect(),
            cut_left: s > 0,
            cut_right: e < chars.len(),
        });
        from += b + first.len();
    }
    out
}

/// The same hits as one string each, for a caller that does its own styling.
pub fn preview_match(pane: &str, q: &Query, want: usize) -> Vec<String> {
    preview_hits(pane, q, want)
        .into_iter()
        .map(|h| {
            format!(
                "{}{}{}{}{}",
                if h.cut_left { "…" } else { "" },
                h.before,
                h.term,
                h.after,
                if h.cut_right { "…" } else { "" }
            )
        })
        .collect()
}

/// One row of the sessions cache.
pub struct Session {
    /// When its store last changed, in epoch seconds: see `agents::Past`.
    pub mtime: i64,
    /// When it last said something, in epoch seconds: see `agents::said`.
    pub said: i64,
    /// `-` when no pane is on this conversation. Only ever a pane id for claude,
    /// which is the one agent that publishes which conversation a pane is on.
    pub pane: String,
    /// Which tool wrote it.
    pub agent: String,
    /// What that tool calls it: a transcript path, or a session id for a store
    /// that keeps its conversations in a database.
    pub key: String,
    pub cwd: String,
    pub version: String,
    pub title: String,
    /// `t` for a title the session recorded, `p` for a prompt standing in for
    /// one.
    pub src: String,
}

/// The version of the cache format this build writes and will read.
const FORMAT: &str = "4";

/// The header a sessions cache opens with.
pub fn header(now: i64) -> String {
    format!("sess {} {}\n", now, FORMAT)
}

pub fn sessions() -> Vec<Session> {
    read_sessions(&sessions_file())
}

/// A cache in the sessions format: this machine's conversations, or atuin's
/// threads, which are written the same way so the past list reads both alike.
pub fn read_sessions(path: &std::path::Path) -> Vec<Session> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut lines = text.lines();
    // A cache written by another version is skipped rather than misread: its
    // fields are in different places, and this one is rewritten within a pass.
    match lines.next().and_then(|h| h.split(' ').nth(2)) {
        Some(FORMAT) => {}
        _ => return Vec::new(),
    }
    lines
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() < 9 {
                return None;
            }
            let mtime = f[0].parse().unwrap_or(0);
            Some(Session {
                mtime,
                said: f[8].parse().unwrap_or(mtime),
                pane: f[1].to_string(),
                agent: f[2].to_string(),
                key: f[3].to_string(),
                cwd: f[4].to_string(),
                version: f[5].to_string(),
                title: f[6].to_string(),
                src: f[7].to_string(),
            })
        })
        .collect()
}

/// The picker's id for a past conversation: `dead:<agent>:<key>`.
///
/// A past session has no pane, so the row needs a name of its own, and that name
/// has to carry the agent as well as the key: the key alone says which
/// conversation but not which tool knows how to open it, and two agents can key
/// by a path.
///
/// The `dead:` prefix is unchanged from when this list was claude-only, and it
/// stays: it is what every caller matches on, it appears in the golden layout
/// fixture, and renaming it would be a wire change bought with nothing.
pub fn past_id(agent: &str, key: &str) -> String {
    format!("dead:{}:{}", agent, key)
}

/// The agent and key back out of a row id, or None where it is not one.
///
/// The key can itself contain colons (a path can), so this splits ONCE: the
/// agent is the first segment and everything after it is the key.
pub fn split_past_id(id: &str) -> Option<(&str, &str)> {
    let rest = id.strip_prefix("dead:")?;
    let (agent, key) = rest.split_once(':')?;
    (!agent.is_empty() && !key.is_empty()).then_some((agent, key))
}

/// How long ago, in one column's worth: minutes under the hour, hours under two
/// days, days after that. A rounded age is what you actually remember a session
/// by, where a timestamp would be four columns of digits to date yourself.
pub fn age(then: i64, now: i64) -> String {
    let d = now - then;
    if d < 0 {
        "now".into()
    } else if d < 3600 {
        format!("{}m", d / 60)
    } else if d < 172800 {
        format!("{}h", d / 3600)
    } else {
        format!("{}d", d / 86400)
    }
}

/// The past-sessions list, in the same eight fields a pane row has so the layout
/// does not have to know the difference.
///
/// **A claude session open in a pane is left out**, since it is right there in
/// every other list; one belonging to any other agent is not, because taimux
/// cannot tell. Which conversation a pane is on is something the agent has to
/// publish, and claude is the only one that does. That asymmetry is the whole
/// reason this list is "past sessions" rather than "ended" ones: it is the
/// history, and a conversation you happen to be in is still part of it.
///
/// `open` holds the claude conversations open in a pane on another host, by
/// session id (`panes::open_elsewhere`). atuin has them on this list too, and
/// with every host's rows on they were nine of its first twelve, each one also
/// on the live lists. `local` says those rows are off, and then a conversation
/// recorded here stays: nothing else on screen would show it.
pub fn dead_rows(now: i64, open: &HashSet<String>, local: bool) -> String {
    if !sessions_file().is_file() {
        // The indexer runs behind the picker, so the first time this mode is
        // opened after a boot it can genuinely have nothing to say. Better that
        // it says so than that it looks like a box with no history in it.
        return "dead:!\t-\t-\t-\t\tdead\t-\tstill reading your conversations…\n".to_string();
    }
    // atuin's threads go in among this machine's, as the history they are: the
    // ones this disk lacks as rows of their own, and what it knows about forks
    // as the tree they hang in.
    // A conversation an agent view job writes is not past either, running or
    // parked: it has a list of its own, and resuming it here would branch a
    // conversation agent view still owns. See `detached`.
    let jobs = crate::detached::active_sessions();
    let all: Vec<Session> = crate::atuin::merged(sessions())
        .into_iter()
        .filter(|e| e.pane == "-" && !of_a_job(e, &jobs))
        .collect();
    // Asked only where there is an atuin row to place: it costs this host's
    // atuin id, which is a run of atuin the first time a process asks.
    let far = if all.iter().any(|e| e.agent == crate::atuin::AGENT) {
        crate::atuin::recorded_elsewhere()
    } else {
        HashSet::new()
    };
    let all = if open.is_empty() {
        all
    } else {
        not_open(all, open, &crate::atuin::session_ids(), &far, local)
    };
    let keys: Vec<(String, String)> = all
        .iter()
        .map(|e| (e.agent.clone(), e.key.clone()))
        .collect();
    let parent = crate::atuin::parents(&keys);
    past_rows(all, &parent, &crate::atuin::host_labels(), &far, now)
}

/// The past sessions without the ones `open` says are in a pane on another host:
/// see `dead_rows`. `ids` gives the session behind each atuin row, which is keyed
/// by atuin's own id for it, and `far` the atuin rows recorded elsewhere.
///
/// Taken out before the tree is built, as one open here is, so a fork of one
/// stands on its own.
fn not_open(
    all: Vec<Session>,
    open: &HashSet<String>,
    ids: &HashMap<String, String>,
    far: &HashSet<String>,
    local: bool,
) -> Vec<Session> {
    all.into_iter()
        .filter(|e| {
            let id = if e.agent == crate::atuin::AGENT {
                ids.get(&e.key).cloned()
            } else {
                crate::atuin::thread_id(&e.agent, &e.key)
            };
            let there = id.is_some_and(|id| open.contains(&id));
            !there || (local && !far.contains(&e.key))
        })
        .collect()
}

/// Whether a past row is the conversation of an active background job, which
/// `jobs` holds by session id: a claude transcript is named after its session.
fn of_a_job(e: &Session, jobs: &HashSet<String>) -> bool {
    !jobs.is_empty()
        && e.agent == "claude"
        && std::path::Path::new(&e.key)
            .file_stem()
            .is_some_and(|s| jobs.contains(&*s.to_string_lossy()))
}

/// The tenth field of a past row atuin recorded on another host, which is
/// what the picker's local-only switch (`F10` / `Ctrl-f`) leaves out.
///
/// A field of its own rather than read back off the host label, which says
/// `@poulpy` for this machine as readily as `@ha` for another, and only a
/// tenth: no other row in the past list has one, and a live row's tenth is
/// `bg`, which this never is.
pub const ELSEWHERE: &str = "elsewhere";

/// One past conversation's cache entry, from whichever cache keeps its agent.
pub fn past_session(agent: &str, key: &str) -> Option<Session> {
    let all = if agent == crate::atuin::AGENT {
        crate::atuin::rows()
    } else {
        sessions()
    };
    all.into_iter().find(|e| e.agent == agent && e.key == key)
}

/// The order the past list opens in: **newest first**, each fork or
/// continuation straight under the conversation it came from, as
/// `(row, depth, when its whole tree last said something)`.
///
/// A tree goes where its newest member would, so a conversation forked an hour
/// ago comes up with the fork rather than at its own date a month back, and the
/// rows under it are newest first too. Ties go by key, as the indexer breaks
/// them. A loop in `parent` cannot hide a row: whatever no root reaches is
/// listed as a root of its own.
fn tree_order(said: &[i64], key: &[&str], parent: &[Option<usize>]) -> Vec<(usize, usize, i64)> {
    let n = said.len();
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut roots = Vec::new();
    for i in 0..n {
        match parent
            .get(i)
            .copied()
            .flatten()
            .filter(|&p| p < n && p != i)
        {
            Some(p) => kids[p].push(i),
            None => roots.push(i),
        }
    }
    // The newest moment anywhere in each row's tree, from the leaves up.
    fn newest(
        i: usize,
        kids: &[Vec<usize>],
        said: &[i64],
        memo: &mut [Option<i64>],
        depth: usize,
    ) -> i64 {
        if let Some(v) = memo[i] {
            return v;
        }
        let mut v = said[i];
        if depth < 32 {
            for &k in &kids[i] {
                v = v.max(newest(k, kids, said, memo, depth + 1));
            }
        }
        memo[i] = Some(v);
        v
    }
    let mut memo = vec![None; n];
    let tree: Vec<i64> = (0..n)
        .map(|i| newest(i, &kids, said, &mut memo, 0))
        .collect();
    let by_recency = |list: &mut Vec<usize>| {
        list.sort_by(|&a, &b| tree[b].cmp(&tree[a]).then_with(|| key[a].cmp(key[b])));
    };
    by_recency(&mut roots);
    for k in kids.iter_mut() {
        by_recency(k);
    }
    let mut out = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    let walk = |root: usize, seen: &mut [bool], out: &mut Vec<(usize, usize, i64)>| {
        let mut stack = vec![(root, 0usize)];
        while let Some((i, d)) = stack.pop() {
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            out.push((i, d, tree[root]));
            for &k in kids[i].iter().rev() {
                stack.push((k, d + 1));
            }
        }
    };
    for &r in &roots {
        walk(r, &mut seen, &mut out);
    }
    for i in 0..n {
        if !seen[i] {
            walk(i, &mut seen, &mut out);
        }
    }
    out
}

/// The rows themselves, in `tree_order`, each carrying in the ninth field a pane
/// row has, in epoch milliseconds, when its tree last said something: that is
/// what the picker's by-date order sorts on, and a stable sort on it keeps a
/// fork under its original. The age column is still each row's own.
///
/// A fork reads `↳ ` before its title, indented one step per generation. An
/// atuin row shows its agent where a past row's agent goes and its host, where
/// atuin names it, where a version would be (`claude @ha`), else `atuin`. One
/// in `far`, by atuin id, was recorded on another host and says so in a tenth
/// field, `ELSEWHERE`.
fn past_rows(
    all: Vec<Session>,
    parent: &[Option<usize>],
    hosts: &HashMap<String, String>,
    far: &HashSet<String>,
    now: i64,
) -> String {
    // Rows still open in a pane are on every other list already; a fork of one
    // stands on its own here.
    let keep: Vec<usize> = (0..all.len()).filter(|&i| all[i].pane == "-").collect();
    let at: HashMap<usize, usize> = keep.iter().enumerate().map(|(j, &i)| (i, j)).collect();
    let said: Vec<i64> = keep.iter().map(|&i| all[i].said).collect();
    let key: Vec<&str> = keep.iter().map(|&i| all[i].key.as_str()).collect();
    let up: Vec<Option<usize>> = keep
        .iter()
        .map(|&i| {
            parent
                .get(i)
                .copied()
                .flatten()
                .and_then(|p| at.get(&p).copied())
        })
        .collect();
    let mut s = String::new();
    for (j, depth, tree) in tree_order(&said, &key, &up) {
        let e = &all[keep[j]];
        let title = if e.title.is_empty() {
            "(no title)"
        } else {
            &e.title
        };
        let title = if depth == 0 {
            title.to_string()
        } else {
            format!("{}↳ {}", "  ".repeat(depth.min(4) - 1), title)
        };
        let cwd = if e.cwd.is_empty() { "?" } else { &e.cwd };
        let (agent, version) = if e.agent == crate::atuin::AGENT {
            (
                e.version.as_str(),
                hosts
                    .get(&e.key)
                    .map_or(crate::atuin::AGENT, |h| h.as_str()),
            )
        } else {
            (e.agent.as_str(), e.version.as_str())
        };
        s.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\tdead\t-\t{}\t{}",
            past_id(&e.agent, &e.key),
            age(e.said, now),
            cwd,
            agent,
            version,
            title,
            tree * 1000
        ));
        if e.agent == crate::atuin::AGENT && far.contains(&e.key) {
            s.push('\t');
            s.push_str(ELSEWHERE);
        }
        s.push('\n');
    }
    s
}

/// pane id to the title its conversation recorded, for a live pane that publishes
/// none of its own.
///
/// Only a REAL title (`t`), never a last prompt. A session started as
/// `claude attach <id>` through the shell alias has the subcommand shifted out of
/// its slot and reads it as a prompt, so its fallback is the word "attach", which
/// as a summary says nothing at all.
pub fn pane_titles() -> HashMap<String, String> {
    sessions()
        .into_iter()
        .filter(|e| e.pane != "-" && !e.title.is_empty() && e.src == "t")
        .map(|e| (e.pane, e.title))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_read_the_way_you_remember_a_session() {
        assert_eq!(age(1000, 1000), "0m");
        assert_eq!(age(0, 1800), "30m");
        assert_eq!(age(0, 7200), "2h");
        assert_eq!(age(0, 172800), "2d");
        // a clock that has gone backwards is not a negative age
        assert_eq!(age(2000, 1000), "now");
    }

    /// A list reads only the conversations it can show, told apart by file name
    /// before anything is opened. A pane on a host called `dead` is still live.
    #[test]
    fn a_search_reads_only_the_conversations_its_list_can_show() {
        let past = key_for(&past_id("claude", "/p/a.jsonl"));
        let (pane, remote, odd) = (key_for("%57"), key_for("ha:%6"), key_for("dead:%6"));
        assert!(Scope::Past.wants(&past) && !Scope::Live.wants(&past));
        for live in [&pane, &remote, &odd] {
            assert!(
                Scope::Live.wants(live) && !Scope::Past.wants(live),
                "{live}"
            );
        }
        assert!([&past, &pane, &remote, &odd]
            .iter()
            .all(|f| Scope::All.wants(f)));
    }

    fn sess(mtime: i64, pane: &str, key: &str) -> Session {
        Session {
            mtime,
            said: mtime,
            pane: pane.into(),
            agent: "claude".into(),
            key: key.into(),
            cwd: "/w".into(),
            version: "1".into(),
            title: "t".into(),
            src: "t".into(),
        }
    }

    /// Newest first whatever order the cache holds them in, since that is the
    /// order the list opens in. Ties go by key, as the indexer breaks them, and a
    /// conversation open in a pane stays out.
    #[test]
    fn past_rows_come_newest_first_whatever_order_they_were_read_in() {
        let now = 100_000;
        let rows = past_rows(
            vec![
                sess(now - 90_000, "-", "/old"),
                sess(now - 60, "-", "/new"),
                sess(now - 3_600, "%4", "/open"),
                sess(now - 7_200, "-", "/b"),
                sess(now - 7_200, "-", "/a"),
            ],
            &[],
            &HashMap::new(),
            &HashSet::new(),
            now,
        );
        let ids: Vec<&str> = rows.lines().filter_map(|l| l.split('\t').next()).collect();
        assert_eq!(
            ids,
            [
                "dead:claude:/new",
                "dead:claude:/a",
                "dead:claude:/b",
                "dead:claude:/old"
            ]
        );
        // …each carrying its date, in milliseconds like a live row's, after the
        // eight fields every reader of a row already knows
        let first: Vec<&str> = rows.lines().next().unwrap().split('\t').collect();
        assert_eq!(first.len(), 9);
        assert_eq!(first[8], ((now - 60) * 1000).to_string());
    }

    /// A conversation open on another host is on the live lists, so not here:
    /// neither atuin's row for it nor a copy this disk has. With the other hosts'
    /// rows off, one recorded here stays, since nothing else would show it.
    #[test]
    fn a_conversation_open_on_another_host_is_not_a_past_one() {
        let atuin = |key: &str| Session {
            agent: crate::atuin::AGENT.into(),
            ..sess(1, "-", key)
        };
        let all = || {
            vec![
                sess(1, "-", "/p/5e551017.jsonl"),
                sess(1, "-", "/p/0ther.jsonl"),
                atuin("t-there"),
                atuin("t-here"),
                atuin("t-closed"),
            ]
        };
        let open: HashSet<String> = ["5e551017", "aaaa", "bbbb"].map(String::from).into();
        let ids = [
            ("t-there", "aaaa"),
            ("t-here", "bbbb"),
            ("t-closed", "cccc"),
        ]
        .map(|(t, s)| (t.to_string(), s.to_string()))
        .into();
        let far: HashSet<String> = ["t-there", "t-closed"].map(String::from).into();
        let left = |local| -> Vec<String> {
            not_open(all(), &open, &ids, &far, local)
                .into_iter()
                .map(|e| e.key)
                .collect()
        };
        assert_eq!(left(false), ["/p/0ther.jsonl", "t-closed"]);
        assert_eq!(
            left(true),
            ["/p/5e551017.jsonl", "/p/0ther.jsonl", "t-here", "t-closed"]
        );
    }

    /// Resuming a conversation touches its transcript with nothing said, so one
    /// last spoken to in September came up as yesterday's, above everything said
    /// since. When it last SAID something is what counts, for its place, for the
    /// date the picker sorts on and for the age the row shows.
    #[test]
    fn a_past_row_is_dated_by_what_was_said_and_not_by_its_file() {
        let now = 100_000_000;
        let touched = Session {
            said: now - 90 * 86_400,
            ..sess(now - 3_600, "-", "/touched")
        };
        let rows = past_rows(
            vec![touched, sess(now - 5 * 86_400, "-", "/spoken")],
            &[],
            &HashMap::new(),
            &HashSet::new(),
            now,
        );
        let rows: Vec<Vec<&str>> = rows.lines().map(|l| l.split('\t').collect()).collect();
        assert_eq!(rows[0][0], "dead:claude:/spoken");
        assert_eq!(rows[1][0], "dead:claude:/touched");
        assert_eq!(rows[1][1], age(now - 90 * 86_400, now));
        assert_eq!(rows[1][8], ((now - 90 * 86_400) * 1000).to_string());
    }

    /// A fork goes straight under its original, and the two go where the
    /// newer of them would: the original's age stays its own, the date the
    /// by-date order sorts on is the fork's, and a fork of a row open in a pane
    /// stands on its own.
    #[test]
    fn a_fork_is_listed_under_its_original() {
        let now = 100_000;
        let mut fork = sess(now - 60, "-", "01f1");
        fork.agent = "atuin".into();
        fork.version = "claude".into();
        let all = vec![
            sess(now - 7_200, "-", "/newer"),
            sess(now - 90_000, "-", "/original"),
            fork,
            sess(now - 3_600, "%4", "/open"),
            sess(now - 30, "-", "/fork-of-open"),
        ];
        let parent = [None, None, Some(1), None, Some(3)];
        let hosts: HashMap<String, String> = [("01f1".to_string(), "@ha".to_string())].into();
        let rows = past_rows(all, &parent, &hosts, &HashSet::new(), now);
        let f: Vec<Vec<&str>> = rows.lines().map(|l| l.split('\t').collect()).collect();
        let ids: Vec<&str> = f.iter().map(|r| r[0]).collect();
        assert_eq!(
            ids,
            [
                "dead:claude:/fork-of-open",
                "dead:claude:/original",
                "dead:atuin:01f1",
                "dead:claude:/newer"
            ]
        );
        assert_eq!(f[1][1], "25h", "the original keeps its own age");
        assert_eq!(
            f[1][8],
            ((now - 60) * 1000).to_string(),
            "and dates by its fork"
        );
        assert_eq!((f[2][3], f[2][4], f[2][7]), ("claude", "@ha", "↳ t"));
    }

    /// An atuin row another host recorded says so in a tenth field, and nothing
    /// else does: not this host's atuin rows, and not this disk's own, even one
    /// whose key happens to be in the set.
    #[test]
    fn only_an_atuin_row_from_another_host_is_marked_elsewhere() {
        let now = 100_000;
        let atuin = |key: &str| {
            let mut e = sess(now - 60, "-", key);
            e.agent = "atuin".into();
            e.version = "claude".into();
            e
        };
        let all = vec![atuin("0aaa"), atuin("0bbb"), sess(now - 30, "-", "0aaa")];
        let far: HashSet<String> = ["0aaa".to_string()].into();
        let rows = past_rows(all, &[], &HashMap::new(), &far, now);
        let tenth = |id: &str| {
            rows.lines()
                .map(|l| l.split('\t').collect::<Vec<_>>())
                .find(|f| f[0] == id)
                .map(|f| f.get(9).map(|s| s.to_string()))
        };
        assert_eq!(tenth("dead:atuin:0aaa"), Some(Some(ELSEWHERE.into())));
        assert_eq!(tenth("dead:atuin:0bbb"), Some(None), "recorded here");
        assert_eq!(tenth("dead:claude:0aaa"), Some(None), "on this disk");
    }

    /// A past row whose conversation an active background job writes is that
    /// job's, by the transcript's name, and only a claude one is.
    #[test]
    fn a_conversation_a_job_writes_is_not_past() {
        let jobs: HashSet<String> = ["d26c9184-df27".to_string()].into();
        let mut e = sess(1, "-", "/p/proj/d26c9184-df27.jsonl");
        assert!(of_a_job(&e, &jobs));
        e.key = "/p/proj/0aaa.jsonl".into();
        assert!(!of_a_job(&e, &jobs));
        let mut other = sess(1, "-", "/p/proj/d26c9184-df27.jsonl");
        other.agent = "codex".into();
        assert!(!of_a_job(&other, &jobs));
        assert!(!of_a_job(
            &sess(1, "-", "/p/proj/d26c9184-df27.jsonl"),
            &HashSet::new()
        ));
    }

    /// Whatever a loop in the parents leaves unreached is still listed.
    #[test]
    fn a_loop_in_the_parents_hides_nothing() {
        let order = tree_order(&[3, 2, 1], &["a", "b", "c"], &[Some(1), Some(0), None]);
        let mut rows: Vec<usize> = order.iter().map(|o| o.0).collect();
        rows.sort();
        assert_eq!(rows, [0, 1, 2]);
    }

    #[test]
    fn a_window_marks_the_ends_it_cut() {
        let blob = "the quick brown fox jumps over the lazy dog and keeps going";
        let w = window(blob, 10, 5, 4);
        assert!(w.starts_with('…'));
        assert!(w.ends_with('…'));
        assert!(w.contains("brown"));

        // a hit at the very start is not marked as cut there
        let w = window(blob, 0, 3, 4);
        assert!(!w.starts_with('…'));
        assert!(w.ends_with('…'));
    }

    /// Character offsets, not byte offsets. A blob carries whatever the sessions
    /// said, and a snippet cut mid-character is not text any more.
    #[test]
    fn windows_are_cut_on_characters_not_bytes() {
        let blob = "ééé needle ééé";
        let hay = blob.to_lowercase();
        let (at, len) = find_at(&hay, "needle").expect("found");
        assert_eq!(at, 4); // three e-acutes and a space
        let w = window(blob, at, len, 4);
        assert!(w.contains("needle"));
        assert!(w.chars().count() <= 4 + 6 + 4 + 2);
    }

    /// Whatever you type, whatever was said. A capital used to make the whole
    /// query literal, which is how a pasted link with one in its path found
    /// nothing at all.
    #[test]
    fn matching_ignores_case_whichever_side_carries_it() {
        let q = Query::new("auth layer");
        assert_eq!(q.terms, ["auth", "layer"]);
        assert_eq!(q.haystack("AUTH Layer"), "auth layer");

        let q = Query::new("https://Github.com/Pdecat");
        assert_eq!(q.terms, ["https://github.com/pdecat"]);
        assert_eq!(
            q.haystack("HTTPS://GITHUB.COM/PDECAT"),
            "https://github.com/pdecat"
        );
    }

    #[test]
    fn a_header_that_is_not_a_header_is_skipped() {
        let d = std::env::temp_dir().join(format!("jmidx{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let good = d.join("good");
        std::fs::write(&good, "idx 10 20 %7 /a/b.jsonl\nsome words here\n").unwrap();
        assert_eq!(
            read_entry(&good),
            Some(("%7".into(), "some words here".into()))
        );

        let bad = d.join("bad");
        std::fs::write(&bad, "half a line\n").unwrap();
        assert_eq!(read_entry(&bad), None);

        // a file being rewritten under us: the header is there but truncated
        let short = d.join("short");
        std::fs::write(&short, "idx 10 20\n").unwrap();
        assert_eq!(read_entry(&short), None);

        // …and one with no blob yet reads as an empty blob rather than failing
        let head = d.join("head");
        std::fs::write(&head, "idx 10 20 %8 /a/b.jsonl\n").unwrap();
        assert_eq!(read_entry(&head), Some(("%8".into(), String::new())));
        let _ = std::fs::remove_dir_all(&d);
    }
}
