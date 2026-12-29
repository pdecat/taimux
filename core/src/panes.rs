//! Which tmux panes are running a coding agent.
//!
//! A port of the bash prototype's `agent_of()` and the join in `_agent_rows`, kept
//! deliberately faithful: the prototype was the specification, its tests are the
//! ones that found these rules, and this had to agree with it row for row before
//! it could replace it.

use crate::proc::Foreground;
use std::collections::{HashMap, HashSet};

/// The agent a foreground argv names, or None.
///
/// Headless, SDK and sub-agent claude invocations are excluded: they are never a
/// pane's foreground, and listing one would offer a jump to a throwaway session.
pub fn agent_of(argv: &str) -> Option<&'static str> {
    if argv.is_empty() {
        return None;
    }
    let word = |w: &str| -> bool {
        // the awk original is /(^|\/| )claude( |$)/: a whole word, possibly at the
        // end of a path
        argv.split([' ', '/']).any(|t| t == w)
    };
    // claude self-updates by writing a whole new binary under
    // .../claude/versions/<version> and repointing the launcher, so a session
    // started from one of those files directly has no "claude" word in its argv
    // at all: the version IS the filename.
    let versioned = argv.contains("/claude/versions/");
    if (word("claude") || versioned)
        && !argv.contains("--output-format")
        && !argv.split(' ').any(|t| t == "-p" || t == "--print")
    {
        return Some("claude");
    }
    for name in ["codex", "opencode", "agy", "pi"] {
        if word(name) {
            return Some(name);
        }
    }
    if argv.contains("gemini") {
        return Some("gemini");
    }
    if argv.contains("antigravity") {
        return Some("antigravity");
    }
    None
}

/// One row of `tmux list-panes -a`, before the agent join.
#[derive(Debug, Clone)]
pub struct Pane {
    pub tty: String,
    pub id: String,
    pub target: String,
    pub cwd: String,
    pub comm: String,
    pub title: String,
}

impl Pane {
    pub fn parse(line: &str) -> Option<Pane> {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 5 {
            return None;
        }
        Some(Pane {
            tty: f[0].trim_start_matches("/dev/").to_string(),
            id: f[1].to_string(),
            target: f[2].to_string(),
            cwd: f[3].to_string(),
            comm: f[4].to_string(),
            // Only the title may be empty, and it may also be absent: tmux drops
            // the trailing field when the title is unset.
            title: f.get(5).unwrap_or(&"").to_string(),
        })
    }
}

/// The agent row for a pane: `pane_id \t target \t cwd \t agent \t pid \t argv \t title`.
///
/// The two passes are load-bearing. A launcher can name the agent in its own
/// argv (`npm exec opencode`), so a process whose argv[0] IS the agent wins over
/// one that merely mentions it, and the pid decides where the version is read.
pub fn agent_row(pane: &Pane, fg: &[Foreground]) -> Option<String> {
    let mine: Vec<&Foreground> = fg.iter().filter(|p| p.tty == pane.tty).collect();

    let mut found: Option<(&'static str, i32, String)> = None;
    for exact in [true, false] {
        if found.is_some() {
            break;
        }
        for p in &mine {
            let Some(agent) = agent_of(&p.argv) else {
                continue;
            };
            if exact {
                let arg0 = p.argv.split(' ').next().unwrap_or("");
                let base = arg0.rsplit('/').next().unwrap_or(arg0);
                if base != agent {
                    continue;
                }
            }
            found = Some((agent, p.pid, p.argv.clone()));
            break;
        }
    }

    // Fallback only when NO foreground argv was seen for this tty, i.e. the scan
    // missed it. It must not override a deliberate exclusion: a headless claude
    // still has comm "claude".
    let (agent, pid, argv) = match found {
        Some(v) => v,
        None => {
            if mine.is_empty()
                && matches!(
                    pane.comm.as_str(),
                    "claude" | "codex" | "opencode" | "gemini" | "antigravity" | "agy" | "pi"
                )
            {
                (
                    match pane.comm.as_str() {
                        "claude" => "claude",
                        "codex" => "codex",
                        "opencode" => "opencode",
                        "gemini" => "gemini",
                        "antigravity" => "antigravity",
                        "agy" => "agy",
                        _ => "pi",
                    },
                    0,
                    "-".to_string(),
                )
            } else {
                return None;
            }
        }
    };

    let mut title = pane.title.clone();
    if agent == "agy" {
        title = title
            .trim_start_matches(['¯', '‾', '_'])
            .trim_start()
            .to_string();
        title = if title.is_empty() {
            "✳".to_string()
        } else {
            format!("✳ {}", title)
        };
    }
    let cwd = if pane.cwd.is_empty() { "?" } else { &pane.cwd };

    Some(format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}",
        pane.id, pane.target, cwd, agent, pid, argv, title
    ))
}

/// One `tmux list-panes -a`, in the same format the bash version asks for.
///
/// The only fork left on this path. tmux offers no other way in; control mode
/// would remove even this, which is the obvious next step.
pub fn tmux_panes() -> Vec<Pane> {
    let out = crate::tmux::command()
        .args([
            "list-panes",
            "-a",
            "-F",
            "#{pane_tty}\t#{pane_id}\t#{session_name}:#{window_index}.#{pane_index}\t#{pane_current_path}\t#{pane_current_command}\t#{pane_title}",
        ])
        .output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter_map(Pane::parse)
            .collect(),
        _ => Vec::new(),
    }
}

// ---- every pane, agent or not: the picker's every-pane stop and `list --panes`.

/// The state a row carries for a pane that runs no agent.
///
/// A state rather than a flag of its own, because the state field is what every
/// list already filters on: a row in this state is in the every-pane list and in
/// no other, and a picker that never asked for such rows never sees one.
pub const PANE: &str = "pane";

/// What `listing` asks tmux for. The title goes last because it is the one
/// field that can hold anything at all.
const LISTING: &str = "#{pane_id}\t#{pane_tty}\t#{session_name}:#{window_index}.#{pane_index}\t#{pane_current_path}\t#{pane_current_command}\t#{host}\t#{window_name}\t#{pane_title}";

/// One pane as `tmux list-panes -a` describes it, for the every-pane list.
///
/// Its own ask rather than more fields on `Pane`: that one is the agent scan's,
/// ported row for row from the bash prototype, and nothing here needs it to
/// change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub tty: String,
    pub target: String,
    pub cwd: String,
    pub comm: String,
    pub host: String,
    pub window: String,
    pub title: String,
}

impl Listed {
    pub fn parse(line: &str) -> Option<Listed> {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 7 || !f[0].starts_with('%') {
            return None;
        }
        Some(Listed {
            id: f[0].to_string(),
            tty: f[1].to_string(),
            target: f[2].to_string(),
            cwd: f[3].to_string(),
            comm: f[4].to_string(),
            host: f[5].to_string(),
            window: f[6].to_string(),
            // A tab inside a title is folded into a space rather than read as
            // the end of the row, which would shift every field a reader takes
            // by position.
            title: f[7..].join(" "),
        })
    }

    /// What the row says about a pane with no agent in it: the pane's title when
    /// something set one, else its window's name.
    ///
    /// tmux titles every pane with the host name until a program says otherwise,
    /// so a shell at its prompt would otherwise read as the machine it is on,
    /// which every row of the list would then say. A title with no letter or
    /// digit in it says nothing either: a prompt that sets one to `_` was found
    /// doing it on a dozen panes at once.
    fn summary(&self) -> &str {
        if untitled(&self.title, &self.host) {
            &self.window
        } else {
            &self.title
        }
    }

    /// This pane's row, in the ten fields an agent row has.
    ///
    /// The command goes where an agent's name would, and everything only an agent
    /// can report (version, mode, when it last spoke, work left running) is left
    /// as not known.
    pub fn row(&self) -> String {
        let or_q = |s: &str| {
            if s.is_empty() {
                "?".to_string()
            } else {
                s.to_string()
            }
        };
        format!(
            "{}\t{}\t{}\t{}\t\t{}\t-\t{}\t-\t-",
            self.id,
            self.target,
            or_q(&self.cwd),
            or_q(&self.comm),
            PANE,
            self.summary()
        )
    }
}

/// Every pane on this server, in tmux's order. One fork, and the picker spends
/// none more on it: the host discovery it already ran each refresh asked tmux
/// for the same panes, and now reads them off this.
pub fn listing() -> Vec<Listed> {
    crate::tmux::ask_raw(&["list-panes", "-a", "-F", LISTING])
        .unwrap_or_default()
        .lines()
        .filter_map(Listed::parse)
        .collect()
}

/// Every pane in tmux's order: its agent row where it has one, else the row
/// `Listed::row` makes for it.
///
/// Merged by pane id rather than appended, so the list reads the way the server
/// is laid out, each session where its pane is. An agent row whose pane the
/// listing did not see, one opened between the two asks, is kept at the end
/// rather than dropped.
pub fn with_panes(rows: &str, panes: &[Listed]) -> String {
    let id_of = |l: &str| l.split('\t').next().unwrap_or("").to_string();
    let agent: HashMap<String, &str> = rows
        .lines()
        .filter(|l| !id_of(l).is_empty())
        .map(|l| (id_of(l), l))
        .collect();
    let mut s = String::with_capacity(rows.len() + panes.len() * 64);
    for p in panes {
        match agent.get(&p.id) {
            Some(r) => s.push_str(r),
            None => s.push_str(&p.row()),
        }
        s.push('\n');
    }
    for l in rows.lines() {
        let id = id_of(l);
        if !id.is_empty() && !panes.iter().any(|p| p.id == id) {
            s.push_str(l);
            s.push('\n');
        }
    }
    s
}

// ---- moved out of main.rs: composing the rows a pane scan turns into.
/// The full row the picker consumes:
///   pane_id \t target \t cwd \t agent \t version \t state \t mode \t title \t last \t bg \t job \t model \t session
///
/// `job` is the agent view background job the pane shows, or `-`: what the list
/// of background sessions no pane shows leaves out (see `detached`). It is
/// this host's alone and `wire` never sends it. `model` is the one the session is
/// on and its effort, `O5.6/xh` (see `model`), or `-`: only claude's is read.
/// `session` is the id of the conversation it is on, or `-`, likewise: another
/// host's picker leaves it off its past list by that (see `open_elsewhere`).
///
/// `last` is when the session last said something, in epoch milliseconds (see
/// `hook::last_said`), or `-` where nothing tells: only claude reports it, and
/// only through its hook line. `bg` says whether a finished turn left work in
/// flight, a shell or a subagent still running (see `state::background`), and is
/// `bg` or `-`. Both ride at the END so that everything reading the first eight
/// fields by position reads them as it always did, and they stay out of what
/// another host is sent unless that host asks: see `wire`.
///
/// Only the title may be empty. Every other field carries a placeholder instead,
/// because bash's `read` collapses runs of tabs and a blank field would silently
/// shift every field after it.
///
/// A pane with a restart in flight is listed at the row it had when the restart
/// began, whatever it is running meanwhile: see `restarting`.
pub fn list_rows(
    prober: &mut crate::version::Prober,
    captures: &mut HashMap<String, String>,
) -> String {
    let fg = crate::proc::foreground_map();
    let mut recorded = Recorded::default();
    compose(&tmux_panes(), &crate::restarting::held(), |pane| {
        row_of(pane, &fg, prober, captures, &mut |id| recorded.get(id))
    })
}

/// One pane's row, exactly as `list_rows` would list it, for a restart to hold
/// the pane at. None for a pane that is not running an agent, or not there.
pub fn list_row(id: &str) -> Option<String> {
    let pane = tmux_panes().into_iter().find(|p| p.id == id)?;
    let mut recorded = Recorded::default();
    row_of(
        &pane,
        &crate::proc::foreground_map(),
        &mut crate::version::Prober::new(),
        &mut HashMap::new(),
        &mut |id| recorded.get(id),
    )
}

/// The titles this host's index recorded for its live panes, read the first
/// time a pane turns out to need one and not at all otherwise.
#[derive(Default)]
struct Recorded(Option<HashMap<String, String>>);

impl Recorded {
    fn get(&mut self, id: &str) -> Option<String> {
        self.0
            .get_or_insert_with(crate::index::pane_titles)
            .get(id)
            .cloned()
    }
}

/// Whether a pane's title says nothing of its own.
///
/// tmux titles every pane with the host name until a program says otherwise,
/// so a pane nothing has titled reads as the machine it is on, which every such
/// row would then say. A title with no letter or digit in it says nothing
/// either: a prompt that sets one to `_` was found doing it on a dozen panes at
/// once.
fn untitled(title: &str, host: &str) -> bool {
    let t = title.trim();
    let short = host.split('.').next().unwrap_or("");
    !t.chars().any(char::is_alphanumeric) || (!host.is_empty() && (t == host || t == short))
}

/// The name tmux titles a pane with until something sets one: this machine's
/// hostname, which is what `#{host}` gives, and not `TAIMUX_HOST`.
fn local_host() -> &'static str {
    static HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HOST.get_or_init(|| {
        std::fs::read_to_string("/proc/sys/kernel/hostname")
            .map(|h| h.trim().to_string())
            .unwrap_or_default()
    })
}

/// The title a row carries: the pane's own, or, for a pane that publishes none,
/// the one its conversation recorded.
///
/// A `claude attach` client never sets a pane title, and neither has a session
/// that tmux-resurrect restored and nobody has prompted since. The picker used
/// to fill those in itself, from its own host's index, which knows only its
/// own host's panes: every such row from another host came up blank. Filled in
/// here, on the host that has the pane, it travels in the row.
///
/// "None" includes the host name tmux puts there by default. Read as a title,
/// it named a `claude attach` pane on pdecatlttd `FR-LAP877777777`, its asset
/// tag, while the index had the session's real title recorded for that pane.
fn row_title(
    title: &str,
    id: &str,
    host: &str,
    recorded: &mut dyn FnMut(&str) -> Option<String>,
) -> String {
    if !untitled(title, host) {
        return title.to_string();
    }
    recorded(id)
        .filter(|t| !t.contains(['\t', '\n']))
        .unwrap_or_else(|| title.to_string())
}

/// The list, in tmux's order, a held pane at its held row and every other one as
/// `live` reads it.
///
/// The held row goes where the PANE is rather than where its row last was: the
/// pane outlives the session it is restarting, so its place in tmux's list is
/// its place in this one, and nothing has to remember an index.
fn compose(
    panes: &[Pane],
    held: &HashMap<String, String>,
    mut live: impl FnMut(&Pane) -> Option<String>,
) -> String {
    let mut s = String::new();
    for pane in panes {
        let row = match held.get(&pane.id).filter(|r| !r.is_empty()) {
            Some(r) => Some(r.clone()),
            None => live(pane),
        };
        if let Some(r) = row {
            s.push_str(&r);
            s.push('\n');
        }
    }
    s
}

/// The version the process `pid` is running, read off the process itself,
/// cheapest source first: see `version`.
pub fn running(
    pid: i32,
    agent: &str,
    argv: &str,
    prober: &mut crate::version::Prober,
) -> Option<String> {
    let exe = std::fs::read_link(format!("/proc/{}/exe", pid))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let exe = exe.trim_end_matches(" (deleted)"); // replaced by an update
    crate::version::from_path(exe, agent)
        .or_else(|| crate::version::from_script(argv))
        .or_else(|| prober.probe(exe, agent))
}

/// When the session a pane SHOWS last said something, in epoch milliseconds:
/// what ctrl-s sorts the live lists on.
///
/// A pane that only shows a session another process runs is dated by that
/// session's transcript, the way its version is that process's. Its own hook
/// line is no use: an attach client fires no hook at all, and a pane whose
/// conversation was moved into the background has one frozen at the move. Read
/// off the hook line alone, an attach pane went out with no date, and ctrl-s put
/// it after every session that had one, under sessions idle for days.
///
/// Every other pane is dated by its hook line, which `hook::current` has already
/// brought up to date from its transcript.
///
/// Either way that is when its turn opened or closed, so a session part way
/// through one keeps its place while it works, and two working side by side do
/// not trade places at every refresh. One that stops to ask has said something,
/// though, and is dated by the question: 45 minutes into its turn, it otherwise
/// sorted under a session that had been done for 40. A turn a schedule opened
/// is no turn of anybody's and moves nothing, short of such a question.
pub fn last_said(
    own: Option<&crate::status::Own>,
    hook: Option<&crate::hook::Entry>,
) -> Option<i64> {
    let turn = own
        .filter(|o| o.via.elsewhere())
        // by id where it is not under its own directory's project, as in
        // `conv::shown_in_pane`
        .and_then(|o| {
            o.transcript()
                .or_else(|| crate::conv::transcript_by_id(&o.session_id))
        })
        .and_then(|t| crate::turn::last_turn_in(&t))
        .or_else(|| hook.map(|e| e.last).filter(|&t| t > 0));
    // `None` is the smallest, so this is the later of the two, or the one there is
    turn.max(own.and_then(|o| o.asked_at()))
}

/// The transcript of the session a claude pane shows, and the process running
/// it, which is not the pane's own when the pane only shows a session another
/// process runs.
fn session_of(
    id: &str,
    pid: i32,
    own: Option<&crate::status::Own>,
) -> Option<(std::path::PathBuf, i32)> {
    match own.filter(|o| o.via.elsewhere()) {
        Some(o) => {
            let t = o
                .transcript()
                .or_else(|| crate::conv::transcript_by_id(&o.session_id))?;
            Some((t, o.pid))
        }
        None => {
            let cwd = std::fs::read_link(format!("/proc/{}/cwd", pid)).ok()?;
            let found = crate::conv::resolve_from_pane(id, &cwd.to_string_lossy(), pid)?;
            Some((found.transcript, pid))
        }
    }
}

/// The conversations open in a pane on another host, by session id, off the rows
/// of a picker's scan: what the past list leaves out, since each has a row of
/// its own on the live lists. A host too old to say names none.
pub fn open_elsewhere(tsv: &str) -> HashSet<String> {
    tsv.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let (_, pane) = f[0].split_once(':')?;
            let session = *f.get(12)?;
            (pane.starts_with('%') && session != "-" && !session.is_empty())
                .then(|| session.to_string())
        })
        .collect()
}

/// The full row for one pane, without its line end, or None when it runs no
/// agent.
fn row_of(
    pane: &Pane,
    fg: &[Foreground],
    prober: &mut crate::version::Prober,
    captures: &mut HashMap<String, String>,
    recorded: &mut dyn FnMut(&str) -> Option<String>,
) -> Option<String> {
    let row = agent_row(pane, fg)?;
    let f: Vec<&str> = row.split('\t').collect();
    let (id, target, cwd, agent) = (f[0], f[1], f[2], f[3]);
    let pid: i32 = f[4].parse().unwrap_or(0);
    let argv = f[5];
    let title = row_title(f[6], id, local_host(), recorded);

    let screen = match captures.get(id) {
        Some(c) => c.clone(),
        None => {
            let c = crate::tmux::capture(id).unwrap_or_default();
            captures.insert(id.to_string(), c.clone());
            c
        }
    };
    let hook = crate::hook::current(id, pid);
    // What the session says it is doing, which is the answer wherever there
    // is one: see `state::reading`. Only claude publishes it.
    let own = if agent == "claude" {
        crate::status::of(pid, &|| crate::status::Seen {
            screen: screen.clone(),
            title: pane.title.clone(),
        })
    } else {
        None
    };
    let merged = crate::state::reading(
        &screen,
        own.as_ref().and_then(|o| o.state()),
        hook.as_ref().map(|e| e.state.as_str()),
    );
    // Its own field rather than a state of its own: the session is idle
    // meanwhile, and the two readings must never be folded back into one.
    let bg = if crate::state::background(&screen, hook.as_ref().map(|e| e.state.as_str())) {
        "bg"
    } else {
        "-"
    };
    let last =
        last_said(own.as_ref(), hook.as_ref()).map_or_else(|| "-".to_string(), |at| at.to_string());
    let mode = hook.map(|e| e.mode).unwrap_or_else(|| "-".into());

    // The version of the process running the session the pane SHOWS, which is
    // not the pane's own process when that is only agent view's client: an
    // attached session runs on whatever release its worker started on, while
    // the client is usually newer, having been started to attach.
    let ver = match own.as_ref().filter(|o| o.via.elsewhere() && o.pid > 0) {
        Some(o) => {
            let argv = crate::conv::argv_of(o.pid).join(" ");
            running(o.pid, agent, &argv, prober)
        }
        None if pid == 0 => None,
        None => running(pid, agent, argv, prober),
    };

    // The background job the pane shows, for the list of the ones no pane
    // does: a pane attached to one, or left showing it as agent view's client.
    // Never sent to another host: see `wire`.
    let job = own
        .as_ref()
        .filter(|o| o.via.elsewhere() && !o.job.is_empty())
        .map_or("-", |o| o.job.as_str());
    let on = (agent == "claude" && pid > 0)
        .then(|| session_of(id, pid, own.as_ref()))
        .flatten();
    let model = on
        .as_ref()
        .and_then(|(t, pid)| crate::model::of_session(t, *pid))
        .map(|r| r.short());
    let session = on
        .as_ref()
        .and_then(|(t, _)| t.file_stem())
        .map(|s| s.to_string_lossy().into_owned());

    Some(format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        id,
        target,
        cwd,
        agent,
        ver.unwrap_or_default(),
        merged.as_str(),
        mode,
        title,
        last,
        bg,
        job,
        model.as_deref().unwrap_or("-"),
        session.as_deref().unwrap_or("-")
    ))
}

/// How many fields `taimux list` sends: the eight every taimux reads, the ninth
/// for `--since`, the tenth for `--background`, the twelfth for `--model` and the
/// thirteenth for `--session`. Each brings the ones before it, since fields are read by position.
pub fn wire_fields(since: bool, background: bool, model: bool, session: bool) -> usize {
    if session {
        13
    } else if model {
        12
    } else if background {
        10
    } else if since {
        9
    } else {
        8
    }
}

/// The rows as `taimux list` prints them: their first `fields` fields.
///
/// `list` is the wire format, and another host's picker keeps only rows of the
/// shapes it knows, calling anything else "another format" and dropping it: a
/// picker from before `--since` takes exactly eight fields, and one from before
/// `--background` eight or nine. So an extra field would blank this host out of
/// every picker that has not upgraded yet. A picker that knows a field asks for
/// it, and a taimux too old to know the flag ignores it, answering the fields it
/// always did.
///
/// The eleventh, the background job a pane shows, is this host's alone, and a
/// row long enough to have one goes out with nothing in it. Such a row is filled
/// out to the length asked for: one held through a restart can be a field short,
/// having been written down by the build before this one.
pub fn wire(rows: &str, fields: usize) -> String {
    let mut out = String::with_capacity(rows.len());
    for line in rows.lines() {
        let mut f: Vec<&str> = line.split('\t').take(fields).collect();
        if f.len() > 10 {
            f[10] = "-";
            f.resize(fields, "-");
        }
        out.push_str(&f.join("\t"));
        out.push('\n');
    }
    out
}

/// What the session in one pane is doing, read exactly as the list reads it:
/// what the session says about itself, else the hook line brought up to date by
/// the transcript, then the screen. For the callers that ask about a pane at a
/// time, `print-cmds` and `resurrect`.
///
/// With it, off the same capture, the permission mode the session is in now
/// (`conv::current_mode`), which those two replay on the command line.
pub fn look(id: &str, pid: i32) -> (crate::state::State, Option<String>) {
    let screen = crate::tmux::capture(id).unwrap_or_default();
    let hook = crate::hook::current(id, pid);
    let state = crate::state::reading(
        &screen,
        crate::status::of(pid, &|| crate::status::Seen::with(id, screen.clone()))
            .and_then(|o| o.state()),
        hook.as_ref().map(|e| e.state.as_str()),
    );
    let mode = crate::conv::current_mode(&screen, hook.as_ref().map(|e| e.mode.as_str()));
    (state, mode)
}

pub fn agent_rows() -> String {
    let fg = crate::proc::foreground_map();
    let mut s = String::new();
    for pane in tmux_panes() {
        if let Some(row) = agent_row(&pane, &fg) {
            s.push_str(&row);
            s.push('\n');
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fg(tty: &str, pid: i32, argv: &str) -> Foreground {
        Foreground {
            tty: tty.into(),
            pid,
            argv: argv.into(),
        }
    }
    fn pane(tty: &str, id: &str, comm: &str, title: &str) -> Pane {
        Pane {
            tty: tty.into(),
            id: id.into(),
            target: "w:1.1".into(),
            cwd: "/w".into(),
            comm: comm.into(),
            title: title.into(),
        }
    }

    #[test]
    fn native_agents_are_matched_as_whole_words() {
        assert_eq!(agent_of("claude --effort max"), Some("claude"));
        assert_eq!(agent_of("/home/u/.local/bin/claude"), Some("claude"));
        assert_eq!(agent_of("codex"), Some("codex"));
        assert_eq!(agent_of("/home/u/.bun/bin/opencode run"), Some("opencode"));
    }

    #[test]
    fn a_node_wrapped_cli_is_matched_on_its_argv() {
        assert_eq!(
            agent_of("node /usr/lib/node_modules/@google/gemini-cli/dist/index.js"),
            Some("gemini")
        );
    }

    #[test]
    fn headless_and_sdk_claude_are_excluded() {
        assert_eq!(agent_of("claude -p hi --output-format stream-json"), None);
        assert_eq!(agent_of("claude --print hi"), None);
    }

    #[test]
    fn a_self_updated_claude_has_no_claude_word_at_all() {
        // the version IS the filename after a self-update
        assert_eq!(
            agent_of("/home/u/.local/share/claude/versions/2.1.239"),
            Some("claude")
        );
        assert_eq!(
            agent_of(
                "/home/u/.local/share/claude/versions/2.1.239 -p hi --output-format stream-json"
            ),
            None
        );
    }

    #[test]
    fn programs_that_merely_look_like_agents_are_not() {
        assert_eq!(agent_of("python -m pip install foo"), None); // not `pi`
        assert_eq!(agent_of("vim README.md"), None);
        assert_eq!(agent_of(""), None);
    }

    #[test]
    fn a_pane_joins_to_the_agent_on_its_own_tty() {
        let fgs = vec![
            fg("pts/10", 1010, "claude --effort max"),
            fg("pts/99", 9, "vim"),
        ];
        let row = agent_row(&pane("pts/10", "%10", "claude", "✳ A"), &fgs).unwrap();
        assert_eq!(
            row,
            "%10\tw:1.1\t/w\tclaude\t1010\tclaude --effort max\t✳ A"
        );
    }

    #[test]
    fn the_agent_wins_over_the_launcher_leading_its_group() {
        // npm names opencode in its own argv; the agent's own process must win,
        // because the pid decides where the version is read from
        let fgs = vec![
            fg("pts/14", 100, "npm exec opencode"),
            fg("pts/14", 101, "/home/u/.bun/bin/opencode run"),
        ];
        let row = agent_row(&pane("pts/14", "%14", "node", ""), &fgs).unwrap();
        assert!(
            row.contains("\t101\t"),
            "expected the agent's own pid, got {row}"
        );
    }

    #[test]
    fn comm_is_the_fallback_only_when_nothing_was_seen() {
        let row = agent_row(&pane("pts/19", "%19", "codex", "I"), &[]).unwrap();
        assert!(row.contains("\tcodex\t0\t-\t"), "{row}");
        // …and it must not resurrect a pane the argv rules deliberately excluded
        let fgs = vec![fg(
            "pts/11",
            1011,
            "claude -p hi --output-format stream-json",
        )];
        assert!(agent_row(&pane("pts/11", "%11", "claude", ""), &fgs).is_none());
    }

    #[test]
    fn a_pane_running_nothing_interesting_is_not_a_row() {
        let fgs = vec![fg("pts/18", 1018, "vim README.md")];
        assert!(agent_row(&pane("pts/18", "%18", "vim", "H"), &fgs).is_none());
    }

    #[test]
    fn agy_titles_are_normalised_the_way_the_picker_expects() {
        let fgs = vec![fg("pts/20", 1020, "agy --resume")];
        let row = agent_row(&pane("pts/20", "%20", "agy", "¯J"), &fgs).unwrap();
        assert!(row.ends_with("\t✳ J"), "{row}");
        let row = agent_row(&pane("pts/20", "%20", "agy", "_"), &fgs).unwrap();
        assert!(row.ends_with("\t✳"), "{row}");
    }

    /// A `claude attach` pane publishes no title, and the picker on another host
    /// cannot look one up: the row has to bring it. The index is asked only for
    /// a pane with no title of its own.
    #[test]
    fn a_pane_with_no_title_brings_the_one_its_conversation_recorded() {
        let mut asked = Vec::new();
        let mut recorded = |id: &str| {
            asked.push(id.to_string());
            (id == "%47").then(|| "inventorying: http2-access".to_string())
        };
        assert_eq!(
            row_title("", "%47", "box", &mut recorded),
            "inventorying: http2-access"
        );
        assert_eq!(
            row_title("  ", "%47", "box", &mut recorded),
            "inventorying: http2-access"
        );
        // nothing recorded for it: blank, as before
        assert_eq!(row_title("", "%48", "box", &mut recorded), "");
        // a title of its own stands, and nothing is looked up for it
        assert_eq!(
            row_title("✳ its own", "%47", "box", &mut recorded),
            "✳ its own"
        );
        assert_eq!(asked, ["%47", "%47", "%48"]);
        // a recorded title that would break the row is not used
        assert_eq!(row_title("", "%1", "box", &mut |_| Some("a\tb".into())), "");
    }

    /// tmux titles a pane with the host name until something sets one, which
    /// is no title at all: pdecatlttd's attach pane read `FR-LAP877777777`,
    /// its asset tag, with the session's real title recorded for it.
    #[test]
    fn the_host_name_tmux_titles_a_pane_with_is_no_title() {
        let mut recorded =
            |id: &str| (id == "%161").then(|| "claranet-ai: litellm-upgrade-plan".to_string());
        let host = "FR-LAP877777777";
        assert_eq!(
            row_title(host, "%161", host, &mut recorded),
            "claranet-ai: litellm-upgrade-plan"
        );
        // the short form of a dotted host name, too
        assert_eq!(
            row_title("box", "%161", "box.example.com", &mut recorded),
            "claranet-ai: litellm-upgrade-plan"
        );
        // nothing recorded: the host name stays, as before, rather than blank
        assert_eq!(row_title(host, "%9", host, &mut recorded), host);
        // a title that only contains the host name is a real one
        assert_eq!(
            row_title("✳ FR-LAP877777777 setup", "%161", host, &mut recorded),
            "✳ FR-LAP877777777 setup"
        );
    }

    #[test]
    fn tmux_drops_the_trailing_field_when_a_title_is_unset() {
        let p = Pane::parse("/dev/pts/7\t%7\tw:1.1\t/w\tclaude").unwrap();
        assert_eq!(p.title, "");
        assert_eq!(p.tty, "pts/7");
    }

    #[test]
    fn a_pane_with_no_cwd_is_marked_rather_than_left_blank() {
        // blank fields ahead of the title would collapse under bash's `read`
        let mut p = pane("pts/5", "%5", "claude", "t");
        p.cwd = String::new();
        let fgs = vec![fg("pts/5", 5, "claude")];
        assert!(agent_row(&p, &fgs).unwrap().contains("\t?\t"));
    }

    /// `list` sends another host the eight fields every taimux reads, since an
    /// older picker drops a row of any other shape, and the ninth and tenth only
    /// to a picker that asked for them.
    #[test]
    fn the_wire_carries_eight_fields_unless_more_are_asked_for() {
        let rows = "%1\tw:1.1\t/a\tclaude\t2.1\tidle\t-\tsome title\t1700000000000\tbg\n\
                    %2\tw:2.1\t/b\tcodex\t0.9\trun\t-\t\t-\t-\n";
        let plain = wire(rows, wire_fields(false, false, false, false));
        assert_eq!(
            plain,
            "%1\tw:1.1\t/a\tclaude\t2.1\tidle\t-\tsome title\n\
             %2\tw:2.1\t/b\tcodex\t0.9\trun\t-\t\n"
        );
        assert!(plain.lines().all(|l| l.split('\t').count() == 8));
        let since = wire(rows, wire_fields(true, false, false, false));
        assert_eq!(
            since,
            "%1\tw:1.1\t/a\tclaude\t2.1\tidle\t-\tsome title\t1700000000000\n\
             %2\tw:2.1\t/b\tcodex\t0.9\trun\t-\t\t-\n"
        );
        assert_eq!(wire(rows, wire_fields(true, true, false, false)), rows);
        // the tenth brings the ninth with it, being read by position
        assert_eq!(wire(rows, wire_fields(false, true, false, false)), rows);
        // rows already in an older shape go through untouched
        assert_eq!(wire(&plain, wire_fields(true, true, true, false)), plain);
        assert_eq!(wire(&since, wire_fields(true, true, true, false)), since);
    }

    /// The twelfth goes only to a picker that asks, and the job before it to
    /// nobody.
    #[test]
    fn the_model_is_sent_when_asked_for_and_the_job_never() {
        let row = "%1\tw:1.1\t/w\tclaude\t2.1\tidle\t-\tt\t5\tbg\td26c9184\tO5.6/xh\n";
        let ten = "%1\tw:1.1\t/w\tclaude\t2.1\tidle\t-\tt\t5\tbg";
        assert_eq!(
            wire(row, wire_fields(true, true, false, false)),
            format!("{ten}\n")
        );
        let asked = wire_fields(true, true, true, false);
        assert_eq!(wire(row, asked), format!("{ten}\t-\tO5.6/xh\n"));
        // a row held by the build before this one, a field short
        assert_eq!(
            wire(&format!("{ten}\td26c9184\n"), asked),
            format!("{ten}\t-\t-\n")
        );
    }

    /// Which conversation a pane is on goes to a picker that asks too, and only
    /// another host's panes are what the past list is told about.
    #[test]
    fn the_session_is_sent_when_asked_for() {
        let row = "%1\tw:1.1\t/w\tclaude\t2.1\tidle\t-\tt\t5\t-\td26c9184\tO5.6/xh\t8a011e50\n";
        let twelve = "%1\tw:1.1\t/w\tclaude\t2.1\tidle\t-\tt\t5\t-\t-\tO5.6/xh";
        assert_eq!(
            wire(row, wire_fields(true, true, true, false)),
            format!("{twelve}\n")
        );
        let asked = wire(row, wire_fields(true, true, true, true));
        assert_eq!(asked, format!("{twelve}\t8a011e50\n"));
        let scan = format!(
            "{asked}ha:{asked}ha:{twelve}\nha:{twelve}\t-\nha:!\tha\t-\t-\t\tunknown\t-\tunreachable\n"
        );
        assert_eq!(open_elsewhere(&scan), ["8a011e50".to_string()].into());
    }

    fn live(p: &Pane) -> Option<String> {
        (p.comm == "claude").then(|| format!("{}\tlive", p.id))
    }

    /// The restart this is for: the pane is running a shell for a second, so a
    /// live read has no row for it, and the held one goes where the pane is.
    #[test]
    fn a_pane_held_through_a_restart_keeps_its_place_with_no_agent_in_it() {
        let panes = [
            pane("pts/1", "%1", "claude", ""),
            pane("pts/2", "%2", "bash", ""),
            pane("pts/3", "%3", "claude", ""),
        ];
        let held = HashMap::from([("%2".to_string(), "%2\theld".to_string())]);
        assert_eq!(
            compose(&panes, &held, live),
            "%1\tlive\n%2\theld\n%3\tlive\n"
        );
        assert_eq!(
            compose(&panes, &HashMap::new(), live),
            "%1\tlive\n%3\tlive\n"
        );
    }

    /// Either side of that second the old session, or the new one, is still in
    /// the pane, and it is still the held row that is listed: the old one is
    /// blanking its title on the way out and the new one has not set it yet.
    #[test]
    fn a_held_row_stands_in_for_whatever_the_pane_is_running() {
        let panes = [pane("pts/1", "%1", "claude", "")];
        let held = HashMap::from([("%1".to_string(), "%1\theld".to_string())]);
        assert_eq!(compose(&panes, &held, live), "%1\theld\n");
    }

    /// A pane marked with no row to hold it at is listed as it is, and a hold for
    /// a pane that has gone altogether lists nothing.
    #[test]
    fn a_hold_with_no_row_or_no_pane_changes_nothing() {
        let panes = [pane("pts/1", "%1", "claude", "")];
        let held = HashMap::from([
            ("%1".to_string(), String::new()),
            ("%9".to_string(), "%9\theld".to_string()),
        ]);
        assert_eq!(compose(&panes, &held, live), "%1\tlive\n");
    }

    fn listed(id: &str, comm: &str, window: &str, title: &str) -> Listed {
        Listed::parse(&format!(
            "{id}\t/dev/pts/1\tw:1.1\t/w\t{comm}\tbox.example.com\t{window}\t{title}"
        ))
        .expect("a well-formed line")
    }

    #[test]
    fn a_listing_line_reads_into_its_fields() {
        let p = listed("%7", "bash", "tf", "deploy");
        assert_eq!(
            (
                p.id.as_str(),
                p.tty.as_str(),
                p.target.as_str(),
                p.cwd.as_str()
            ),
            ("%7", "/dev/pts/1", "w:1.1", "/w")
        );
        assert_eq!(
            (
                p.comm.as_str(),
                p.host.as_str(),
                p.window.as_str(),
                p.title.as_str()
            ),
            ("bash", "box.example.com", "tf", "deploy")
        );
        // tmux may leave an unset title off the end altogether
        let bare = Listed::parse("%7\t/dev/pts/1\tw:1.1\t/w\tbash\tbox\ttf").unwrap();
        assert_eq!(bare.title, "");
        // and anything that is not a pane line is not one
        assert_eq!(Listed::parse("no tabs here"), None);
        assert_eq!(Listed::parse("x\t\t\t\t\t\t"), None);
    }

    /// A tab inside a title would otherwise end the title early and push every
    /// field after it out of place for whatever reads the row by position.
    #[test]
    fn a_tab_in_a_title_stays_inside_the_title() {
        let p = listed("%7", "bash", "tf", "one\ttwo");
        assert_eq!(p.title, "one two");
        assert_eq!(p.row().split('\t').count(), 10);
    }

    /// tmux titles a pane with the host name until something sets one, so a
    /// shell at its prompt is named for its window instead, and a real title
    /// is kept.
    #[test]
    fn a_pane_with_no_title_of_its_own_is_named_for_its_window() {
        assert_eq!(listed("%7", "bash", "tf", "").summary(), "tf");
        assert_eq!(listed("%7", "bash", "tf", "box").summary(), "tf");
        assert_eq!(
            listed("%7", "bash", "tf", "box.example.com").summary(),
            "tf"
        );
        assert_eq!(listed("%7", "bash", "tf", "_").summary(), "tf");
        assert_eq!(
            listed("%7", "ssh", "lt", "ha ❐ main").summary(),
            "ha ❐ main"
        );
    }

    #[test]
    fn a_plain_pane_row_has_the_ten_fields_and_the_pane_state() {
        let r = listed("%7", "tail", "logs", "").row();
        let f: Vec<&str> = r.split('\t').collect();
        assert_eq!(
            f,
            ["%7", "w:1.1", "/w", "tail", "", PANE, "-", "logs", "-", "-"]
        );
    }

    /// The list reads the way the server is laid out: an agent row in its
    /// pane's place, every other pane around it, and an agent row whose pane
    /// the listing missed kept at the end rather than lost.
    #[test]
    fn every_pane_is_listed_in_tmux_order_with_its_agent_row_where_it_has_one() {
        let panes = [
            listed("%1", "bash", "a", ""),
            listed("%2", "claude", "b", ""),
            listed("%3", "ssh", "c", ""),
        ];
        let rows = "%2\tw:2.1\t/w\tclaude\t2.1.9\tidle\t-\tagent\t-\t-\n\
                    %9\tw:9.1\t/w\tcodex\t\trun\t-\tlate\t-\t-\n";
        let out = with_panes(rows, &panes);
        let ids: Vec<&str> = out.lines().map(|l| l.split('\t').next().unwrap()).collect();
        assert_eq!(ids, ["%1", "%2", "%3", "%9"]);
        let states: Vec<&str> = out.lines().map(|l| l.split('\t').nth(5).unwrap()).collect();
        assert_eq!(states, [PANE, "idle", PANE, "run"]);
        assert!(out.contains("\tagent\t"), "the agent row is kept whole");
    }

    /// An attach pane writes no hook line, so it used to go out with no date and
    /// ctrl-s sank it under sessions idle for days. Live example: `claranet:13.6`
    /// on pdecatlttd, attached to a background session that had finished a turn
    /// minutes before, listed after every dated row.
    #[test]
    fn a_pane_showing_a_background_session_is_dated_by_that_session() {
        use crate::status::{Own, Via};
        let _guard = crate::env::ENV_LOCK.lock().unwrap();
        let root = std::env::temp_dir().join(format!("jmlast{}", std::process::id()));
        let proj = root.join("projects/-w");
        std::fs::create_dir_all(&proj).unwrap();
        std::env::set_var("CLAUDE_CONFIG_DIR", &root);
        std::fs::write(
            proj.join("858ab0b3.jsonl"),
            concat!(
                r#"{"type":"system","subtype":"turn_duration","timestamp":"2026-12-14T09:00:00.000Z"}"#,
                "\n",
                r#"{"type":"last-prompt","lastPrompt":"x"}"#,
                "\n",
            ),
        )
        .unwrap();
        let turn = crate::turn::epoch_ms("2026-12-14T09:00:00.000Z").unwrap();
        let own = |via| Own {
            status: "idle".into(),
            waiting_for: String::new(),
            session_id: "858ab0b3".into(),
            cwd: "/w".into(),
            at: 0,
            pid: 1,
            name: String::new(),
            job: String::new(),
            via,
        };
        let frozen = crate::hook::Entry {
            state: "idle".into(),
            mode: "-".into(),
            at: 1_000,
            last: 1_000,
        };

        // No hook line at all: the session it shows says when.
        assert_eq!(last_said(Some(&own(Via::Attached)), None), Some(turn));
        // A hook line frozen at the move is the old conversation's, not this one.
        assert_eq!(
            last_said(Some(&own(Via::MovedTo)), Some(&frozen)),
            Some(turn)
        );
        // A pane running its own session is dated by its hook line, as before.
        assert_eq!(
            last_said(Some(&own(Via::OwnFile)), Some(&frozen)),
            Some(1_000)
        );
        assert_eq!(last_said(None, Some(&frozen)), Some(1_000));
        // Nothing to go on is still no date, not zero.
        assert_eq!(last_said(None, None), None);

        // Stopped part way through its turn to ask: dated by the question,
        // whichever process runs it, and with no other date to go on too.
        let asking = |via, what: &str, at| Own {
            status: "waiting".into(),
            waiting_for: what.into(),
            at,
            ..own(via)
        };
        for what in ["input needed", "permission prompt"] {
            let o = asking(Via::OwnFile, what, 5_000);
            assert_eq!(last_said(Some(&o), Some(&frozen)), Some(5_000), "{what}");
            assert_eq!(last_said(Some(&o), None), Some(5_000), "{what}");
        }
        let o = asking(Via::Shown, "input needed", turn + 60_000);
        assert_eq!(last_said(Some(&o), None), Some(turn + 60_000));
        // A menu opened over it says nothing, and neither does being busy.
        let o = asking(Via::OwnFile, "dialog open", 5_000);
        assert_eq!(last_said(Some(&o), Some(&frozen)), Some(1_000));
        let o = Own {
            status: "busy".into(),
            ..asking(Via::OwnFile, "", 5_000)
        };
        assert_eq!(last_said(Some(&o), Some(&frozen)), Some(1_000));

        std::env::remove_var("CLAUDE_CONFIG_DIR");
        let _ = std::fs::remove_dir_all(&root);
    }
}
