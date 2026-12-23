//! Putting a claude session back on the version that is installed now.
//!
//! The part where a mistake costs a turn of work rather than a redraw.
//! Everything here is built around one rule: **a pane it
//! cannot be sure about is skipped, with a reason.** Guessing which conversation
//! a pane is on and then interrupting it is worse than doing nothing.
//!
//! The guards, in the order they are applied, and what each is for:
//!
//! 1. **Not this pane.** Restarting the pane taimux is running in would kill
//!    taimux mid-restart.
//! 2. **Only a stale version**, unless `--include-current`. A pane already on
//!    the installed version has nothing to gain from being interrupted, as far as
//!    the version goes. The flag is for a restart wanted for another reason, a
//!    changed environment or setting that only a new process picks up, and it
//!    lifts this guard alone: every other one below still applies.
//! 3. **Idle**, unless `--include-busy`. A turn in flight is work in progress.
//! 4. **A conversation that could be identified**, from the ladder in `conv`.
//! 5. **No dialog on screen**, ever, even with `--include-busy`: a half-answered
//!    permission prompt is the one state where a Ctrl-C means something else.
//! 6. **No unsent draft, and a settled transcript**, unless `--include-busy`.
//! 7. **No transcript claimed twice.** Resuming one conversation into two panes
//!    is the same mistake on a restart as on a restore.
//!
//! The resume command is typed into the shell claude leaves behind. A pane with
//! **no shell under claude**, whose own process IS claude (a window opened as
//! `tmux new-window 'claude ...'`, which is how taimux itself opens one) or a
//! `sh -c` that exits with it, has nothing to type into and closes the moment
//! claude goes. Such a pane is kept open as a dead pane instead, with
//! `remain-on-exit` set on it for the length of the restart, and `tmux
//! respawn-pane` runs the resume command in it: the pane comes back the way it
//! was opened, with the new claude as its own process. See `Kept`.
//!
//! **Moving sessions to another model** (`taimux model FROM TO`) is this same
//! restart, with `--model` and `--effort` on the resume: see `model` for why it
//! is not a `/model` typed into the pane. It asks one more question of a pane,
//! which model its session is on, and it lifts the version guard, since the
//! model is the reason for it.
//!
//! A pane showing a **background session** goes through the same guards, read
//! off the session it shows, with its worker's version standing in for the
//! pane's and its job id for the conversation, and is put back differently:
//! see `respawn` and `reattach`. Retyping such a pane would resume the
//! transcript it started on, branching a conversation that carries on in the
//! worker.

use std::collections::HashMap;

use taimux_core::model::{self, Running, Switch, Verdict};
use taimux_core::proc::command_shell;
use taimux_core::{conv, state, tmux};

/// Is this transcript quiet enough to interrupt?
///
/// Two refusals: an unanswered `tool_use` as the very last record (a tool call is
/// still in flight), and any activity in the last 45 seconds. The second is
/// insurance for the first, because the screen reading is the most fragile thing
/// in this tool and a recently-touched transcript is worth leaving alone whatever
/// the screen said.
///
/// The `tool_use` test is a text match on the final line rather than a parse of
/// `.message.content[]`, which is the one approximation: an assistant turn whose
/// own prose quotes that key reads as busy. It fails toward "leave it alone", and
/// the recency guard covers the same ground, so the cost is a pane skipped rather
/// than a turn lost.
pub fn transcript_is_settled(text: &str, now: i64) -> Result<(), String> {
    let Some(last) = text.lines().rfind(|l| !l.trim().is_empty()) else {
        return Ok(()); // unknown shape: do not block on a guess
    };
    if taimux_core::json::field(last, "type") == "assistant"
        && (last.contains("\"type\":\"tool_use\"") || last.contains("\"type\": \"tool_use\""))
    {
        return Err("a tool call is still running".into());
    }
    let ts = taimux_core::json::field(last, "timestamp");
    if ts.is_empty() {
        return Ok(());
    }
    let Some(then) = parse_iso8601(&ts) else {
        return Ok(()); // unparseable: not evidence of anything
    };
    if now - then < 45 {
        return Err("active in the last 45s".into());
    }
    Ok(())
}

/// An ISO 8601 UTC timestamp to epoch seconds, which is all claude writes:
/// `2026-09-02T01:23:45.678Z`. The parse is `turn::epoch_ms`, which the state
/// reading needs to the millisecond; this only wants the second.
fn parse_iso8601(s: &str) -> Option<i64> {
    taimux_core::turn::epoch_ms(s).map(|ms| ms.div_euclid(1000))
}

/// Is the screen free of anything a Ctrl-C would mean something else to?
///
/// Applied even with `--include-busy`, because this is the one state where the
/// keystroke that starts a restart is also an answer to a question.
pub fn screen_has_no_dialog(screen: &str) -> Result<(), String> {
    if state::awaits_input(screen) {
        return Err("a dialog is waiting for an answer".into());
    }
    let tail: Vec<&str> = screen
        .lines()
        .filter(|l| !l.trim().is_empty())
        .rev()
        .take(4)
        .collect();
    if tail
        .iter()
        .any(|l| l.contains("Press Ctrl-C again to exit"))
    {
        return Err("a Ctrl-C is already half-pressed".into());
    }
    Ok(())
}

/// Is the prompt box empty?
///
/// Unsent text in it is work nobody has committed yet, and a restart would throw
/// it away. The non-breaking space claude pads the box with is stripped before
/// the check, or every box would look occupied.
pub fn screen_has_no_draft(screen: &str) -> Result<(), String> {
    let txt: Vec<&str> = screen.lines().filter(|l| !l.trim().is_empty()).collect();
    if txt.is_empty() {
        return Ok(());
    }
    let Some(box_line) = txt.iter().rev().find(|l| l.contains('❯')) else {
        return Err("no prompt box on screen".into());
    };
    let after = box_line.split_once('❯').map(|(_, r)| r).unwrap_or("");
    let rest: String = after
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{a0}')
        .collect();
    if rest.is_empty() {
        Ok(())
    } else {
        Err("unsent text in the prompt box".into())
    }
}

/// The rows claude needs before it draws its prompt box at all.
///
/// Measured against 2.1.278 in a tmux server of its own, a row at a time: at six
/// the `❯` is on screen and whatever has been typed into it with it, at five the
/// last row is the box's own top rule and neither the glyph nor the draft is
/// anywhere on the pane, and by three nothing of the box survives. Width does not
/// move it, 46, 54, 63, 80 and 213 columns all break in the same place.
///
/// A pane under it is not a pane in a strange state, it is a pane that cannot be
/// READ: the box, an unsent draft inside it and a dialog over it go off the
/// bottom together, so `screen_has_no_draft` refuses it and would go on refusing
/// it for as long as the pane stays that size. Nine of the fourteen outdated
/// panes on this machine were exactly that, which is how a sweep meant to clear
/// the outdated list offered to clear four of them.
const BOX_ROWS: usize = 6;

/// One tmux command line, as the arguments it is made of.
type Cmd = Vec<String>;

/// Getting a pane to a readable size, and putting the window back after.
type ZoomSteps = (Vec<Cmd>, Vec<Cmd>);

/// What it takes to read a pane at a size claude will draw on, and what it takes
/// to put the window back afterwards.
///
/// Split out from the running of it so the ORDER can be tested without a tmux to
/// run it against, the order being the whole of the difficulty. `None` when there
/// is nothing to gain: a pane already tall enough, or a window no taller than the
/// pane it holds, where zooming would hand it the rows it already has.
///
/// **Zoom rather than `resize-pane -y`**, and only a crowded window shows why:
/// seven panes in seventeen rows share eleven rows of content, six of which are
/// already spoken for by the others, so the tallest any one of them can be made
/// is five, one short of what the box needs. Zoom is the only growth that does
/// not have to come out of a sibling. It also leaves the LAYOUT untouched, so
/// putting the window back is a matter of the zoom flag and the active pane
/// rather than of replaying a layout string and hoping it lands.
fn zoom_steps(
    pane: &str,
    zoomed: bool,
    pane_rows: usize,
    window_rows: usize,
    active: &str,
    last: &str,
) -> Option<ZoomSteps> {
    if pane_rows >= BOX_ROWS || window_rows < BOX_ROWS || window_rows <= pane_rows {
        return None;
    }
    let cmd = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Cmd>();

    let mut go = Vec::new();
    // `-Z` toggles the WINDOW's zoom whatever pane it is pointed at, so on a
    // window that arrives zoomed the first one only ever switches the OTHER pane
    // off, and a second is what zooms this one. Two identical command lines in a
    // row is not a duplicated push.
    if zoomed {
        go.push(cmd(&["resize-pane", "-Z", "-t", pane]));
    }
    go.push(cmd(&["resize-pane", "-Z", "-t", pane]));

    let mut back = vec![cmd(&["resize-pane", "-Z", "-t", pane])];
    // Zooming made this pane the active one and pushed whatever was active into
    // the window's "last pane", so both have to go back, and in that order:
    // selecting the old last pane first leaves the old active one current with
    // the right pane behind it. `prefix + ;` is the user's binding, not taimux's
    // to spend. A pane that was active already has neither to restore.
    if active != pane {
        if !last.is_empty() && last != pane {
            back.push(cmd(&["select-pane", "-t", last]));
        }
        if !active.is_empty() {
            back.push(cmd(&["select-pane", "-t", active]));
        }
    }
    // A window that arrives zoomed is zoomed on its active pane by definition,
    // which is why that pane is never this one: it would have the window's full
    // height and be refused above.
    if zoomed && !active.is_empty() {
        back.push(cmd(&["resize-pane", "-Z", "-t", active]));
    }
    Some((go, back))
}

/// The commands that put the window back, run when this goes out of scope.
///
/// A guard rather than a line at the end of the function because the read
/// between the two can panic, and a window left zoomed on a pane nobody chose is
/// a worse outcome than a pane left unread.
struct Restoring(Vec<Cmd>);

impl Drop for Restoring {
    fn drop(&mut self) {
        for c in &self.0 {
            tmux::run(&c.iter().map(String::as_str).collect::<Vec<_>>());
        }
    }
}

/// One pane's screen, read at a size claude will draw its prompt box on.
///
/// `None` when the pane did not need it or the window cannot give it, in which
/// case nothing was touched and the screen already in hand is the best there is.
///
/// The wait is not padding. claude redraws on the SIGWINCH and does it fast,
/// measured at 13 to 16ms across six runs with the draft already in the first
/// readable frame, but a capture taken with no wait at all comes back with no box
/// at all: tmux does not reflow an old frame into the new rows, it hands over
/// what is there and claude fills it a moment later. So the poll is what makes
/// the read real, and its ceiling is thirty times the measurement rather than a
/// guess at it.
pub fn capture_zoomed(pane: &str) -> Option<String> {
    if !taimux_core::env::on("TAIMUX_ZOOM_TO_READ") {
        return None;
    }
    let geom = tmux::ask(&[
        "display-message",
        "-p",
        "-t",
        pane,
        "-F",
        "#{window_zoomed_flag}\t#{pane_height}\t#{window_height}\t#{window_id}",
    ])?;
    let g: Vec<&str> = geom.trim_end().split('\t').collect();
    if g.len() < 4 {
        return None;
    }
    let (zoomed, win) = (g[0] == "1", g[3]);
    let pane_rows: usize = g[1].parse().ok()?;
    let window_rows: usize = g[2].parse().ok()?;

    let mut active = String::new();
    let mut last = String::new();
    for l in tmux::ask(&[
        "list-panes",
        "-t",
        win,
        "-F",
        "#{pane_id}\t#{pane_active}\t#{pane_last}",
    ])?
    .lines()
    {
        let c: Vec<&str> = l.split('\t').collect();
        if c.len() < 3 {
            continue;
        }
        if c[1] == "1" {
            active = c[0].to_string();
        }
        if c[2] == "1" {
            last = c[0].to_string();
        }
    }

    let (go, back) = zoom_steps(pane, zoomed, pane_rows, window_rows, &active, &last)?;
    for c in &go {
        tmux::run(&c.iter().map(String::as_str).collect::<Vec<_>>());
    }
    let _restore = Restoring(back);

    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
    loop {
        let screen = tmux::capture(pane).unwrap_or_default();
        if screen.contains('❯') || std::time::Instant::now() >= deadline {
            return Some(screen);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The version a running process is executing, read from its own `/proc/exe`
/// rather than from the binary on `$PATH`: a long-lived session goes on running
/// the release it started under.
pub fn version_of_pid(pid: i32, versions_dir: &str) -> Option<String> {
    let exe = std::fs::read_link(format!("/proc/{}/exe", pid)).ok()?;
    let exe = exe.to_string_lossy();
    let exe = exe.trim_end_matches(" (deleted)"); // replaced by an update
    let prefix = format!("{}/", versions_dir);
    exe.strip_prefix(&prefix)
        .filter(|rest| !rest.is_empty())
        .map(|rest| rest.split('/').next().unwrap_or(rest).to_string())
}

/// One pane the plan will act on.
pub struct Planned {
    pub pane: String,
    pub target: String,
    /// The pane's own process: the session itself, or for a background session
    /// only agent view's client of it.
    pub pid: i32,
    /// What gets typed into the pane once that process has gone.
    pub cmd: String,
    pub title: String,
    pub via: String,
    /// The background session to respawn before `cmd` attaches the pane to it
    /// again, for a pane that only shows one. Two panes showing the same one
    /// both carry it, and it is respawned once.
    pub respawn: Option<String>,
    /// Where the session runs and which transcript it is on, for the line that
    /// has to say how to resume it by hand when the restart could not.
    pub cwd: String,
    pub transcript: String,
    /// No shell under claude to type `cmd` into: the pane is kept open once
    /// claude exits and `cmd` is respawned in it. See `no_shell_under`.
    pub no_shell: bool,
}

/// A background session no pane shows, which the plan will respawn.
pub struct PlannedBg {
    /// The id `claude respawn` takes.
    pub id: String,
    /// Its worker now.
    pub pid: i32,
    pub name: String,
    pub via: String,
}

pub struct Plan {
    pub newver: String,
    pub launcher: String,
    pub go: Vec<Planned>,
    /// Background sessions no pane shows: see `plan`.
    pub go_bg: Vec<PlannedBg>,
    pub skipped: Vec<String>,
    /// Set when at least one pane was skipped for being unresolvable, which gets
    /// its own paragraph: it is the one skip the reader can act on.
    pub unresolved: bool,
}

pub struct Opts {
    pub include_busy: bool,
    /// Also restart panes already on the installed version (`--include-current`).
    /// Lifts the version guard and nothing else.
    pub include_current: bool,
    pub only_panes: Vec<String>,
    pub force_transcript: Option<String>,
    pub self_pane: String,
    /// Restart the sessions on one model, whatever their version, and bring
    /// them back on another.
    pub switch: Option<Switch>,
}

/// Everything the plan needs from the outside, so it can be built against
/// fixtures as well as against a live machine.
pub trait Env {
    fn capture(&self, pane: &str) -> String;
    /// The same pane read at a size claude will draw its prompt box on, for the
    /// one that is too short to show one at the size it is.
    ///
    /// `None` by default, and for every fixture: a screen handed over by a test
    /// is already the screen that test means, and only the live implementation
    /// has a window to zoom.
    fn capture_zoomed(&self, _pane: &str) -> Option<String> {
        None
    }
    fn hook_state(&self, pane: &str, pid: i32) -> Option<String>;
    /// The permission mode on the session's hook line, the one its last turn
    /// ran in. `None` by default, and for every fixture that predates it.
    fn hook_mode(&self, _pane: &str, _pid: i32) -> Option<String> {
        None
    }
    /// What the session says it is doing, Claude Code's own status
    /// (`status::of`), which outranks the hook line wherever there is one.
    /// `None` by default, and for every fixture that predates it.
    fn own_state(&self, _pane: &str, _pid: i32, _screen: &str) -> Option<state::State> {
        None
    }
    /// The background session this pane shows when another process runs it:
    /// an attach, or a pane whose conversation was moved into the background.
    fn elsewhere(&self, _pane: &str, _pid: i32) -> Option<Elsewhere> {
        None
    }
    /// Every background session running now, whether a pane shows it or not.
    /// None by default, and for every fixture that predates it.
    fn background(&self) -> Vec<BgSession> {
        Vec::new()
    }
    /// The pane's own process, `#{pane_pid}`, and its argv: what is left in the
    /// pane once claude exits. `None` by default, and for every fixture that
    /// predates it, which reads as a shell that outlives claude.
    fn pane_process(&self, _pane: &str) -> Option<(i32, Vec<String>)> {
        None
    }
    fn version_of_pid(&self, pid: i32) -> Option<String>;
    fn cwd_of(&self, pid: i32) -> Option<String>;
    fn argv_of(&self, pid: i32) -> Vec<String>;
    fn resolve(&self, pane: &str, cwd: &str, title: &str, pid: i32) -> Result<String, String>;
    fn read_transcript(&self, path: &str) -> Option<String>;
    /// The model the session running as `pid` on this transcript is on. `None`
    /// by default, and for every fixture that predates it.
    fn running(&self, _transcript: &str, _pid: i32) -> Option<Running> {
        None
    }
    fn now(&self) -> i64;
}

/// A session a pane shows while agent view's supervisor runs it, under
/// another pid: see `status::Via::elsewhere`.
pub struct Elsewhere {
    /// The id `claude attach` takes.
    pub id: String,
    /// The process running it.
    pub pid: i32,
    /// The version that process runs, which is the one the row shows.
    pub version: Option<String>,
    /// The transcript that session writes, for the settled check, or `None`
    /// where it is not where Claude Code puts it.
    pub transcript: Option<String>,
}

/// A background session as Claude Code's own files describe it, for the ones
/// no pane shows: there is no screen to read, so this is all there is.
#[derive(Clone)]
pub struct BgSession {
    /// The id `claude respawn` takes.
    pub id: String,
    /// The worker running it.
    pub pid: i32,
    /// The version that worker runs.
    pub version: Option<String>,
    pub name: String,
    /// What the session says it is doing.
    pub state: Option<state::State>,
    pub transcript: Option<String>,
    /// What the job's own record says it left going, or `None` where that
    /// record says nothing.
    pub in_flight: Option<taimux_core::status::InFlight>,
}

/// An id that can be typed into a shell as it stands. A job id is eight hex
/// digits and a session id a UUID, both read out of Claude Code's own files, so
/// anything else means those files say something this does not understand.
fn typable_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// What a pane shows, and the transcript behind it, judged quiet enough to put
/// back: a dialog refuses even with `--include-busy`, an unsent draft and a
/// transcript still being written to only without it.
fn settled(screen: &str, transcript: Option<&str>, o: &Opts, e: &dyn Env) -> Result<(), String> {
    screen_has_no_dialog(screen)?;
    if o.include_busy {
        return Ok(());
    }
    screen_has_no_draft(screen)?;
    match transcript.and_then(|t| e.read_transcript(t)) {
        Some(text) => transcript_is_settled(&text, e.now()),
        None => Ok(()),
    }
}

/// The transcript a pane's session is on, and how that was found.
fn transcript_of(
    o: &Opts,
    e: &dyn Env,
    pane: &str,
    ccwd: &str,
    title: &str,
    pid: i32,
) -> Result<(String, String), String> {
    if let Some(t) = &o.force_transcript {
        return Ok((t.clone(), "--transcript, given".to_string()));
    }
    // resolve() hands back "<path>\t<why>"
    let t = e.resolve(pane, ccwd, title, pid)?;
    let (path, why) = t.split_once('\t').unwrap_or((t.as_str(), ""));
    Ok((path.to_string(), why.to_string()))
}

/// Decide what to restart, and say why for everything else.
///
/// `agents` is `claude agents --json`, fetched by the caller and only when a
/// stale non-pane process actually needs naming: the CLI costs about three
/// seconds to start.
pub fn plan(
    rows: &str,
    newver: &str,
    launcher: &str,
    o: &Opts,
    e: &dyn Env,
    versions_dir: &str,
    agents: &dyn Fn() -> String,
) -> Plan {
    let mut p = Plan {
        newver: newver.to_string(),
        launcher: launcher.to_string(),
        go: Vec::new(),
        go_bg: Vec::new(),
        skipped: Vec::new(),
        unresolved: false,
    };
    let mut claimed: HashMap<String, String> = HashMap::new();
    // Every pane's agent pid, so the non-pane sweep below can tell a session
    // that has a pane from one that has not.
    let mut matched: Vec<i32> = Vec::new();
    // A pane `--pane` names gets a line whatever happens to it: planned, or
    // skipped with its reason. Silence about the one pane asked for is what
    // left ctrl-x guessing at why ("already on the installed version, or not a
    // claude pane") while the plan knew. A pane only a whole plan looks at
    // stays out of the skipped list when it is merely current or another
    // agent's, which would bury the sweep's real refusals under every pane.
    let named = |id: &str| o.only_panes.iter().any(|w| w == id);
    let mut seen: Vec<&str> = Vec::new();

    for line in rows.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() >= 4 && named(f[0]) {
            seen.push(f[0]);
        }
        if f.len() >= 4 && f[3] != "claude" && named(f[0]) {
            p.skipped.push(format!(
                "{} {}  runs {}: only claude sessions can be restarted",
                f[0], f[1], f[3]
            ));
            continue;
        }
        if f.len() < 7 || f[3] != "claude" {
            continue;
        }
        let (id, tgt, cwd, title) = (f[0], f[1], f[2], f[6]);
        let pid: i32 = f[4].parse().unwrap_or(0);

        let Some(ver) = (pid != 0).then(|| e.version_of_pid(pid)).flatten() else {
            p.skipped.push(format!(
                "{} {}  looks like claude but no session process was found under the pane",
                id, tgt
            ));
            continue;
        };
        matched.push(pid);
        if !o.only_panes.is_empty() && !o.only_panes.iter().any(|w| w == id) {
            continue;
        }

        // A pane showing a session that agent view's supervisor runs, where the
        // version that counts is its worker's, as the row shows it. Retyping the
        // pane cannot reach that worker: it would resume the transcript the pane
        // started on, branching a conversation that carries on elsewhere. The
        // supervisor restarts a worker that has fallen behind only when nothing
        // is attached to it (`respawnIfIdleStale`, 2.1.299), so this asks it to,
        // with `claude respawn`, and attaches the pane again afterwards. Every
        // guard below applies as it does to any pane: the screen is the
        // session's own, and so is the state `own_state` reads.
        let away = e.elsewhere(id, pid);
        if let Some(a) = &away {
            matched.push(a.pid);
        }
        let ver = match &away {
            Some(a) => a.version.clone().unwrap_or_else(|| "?".into()),
            None => ver,
        };

        let ccwd = e.cwd_of(pid).unwrap_or_else(|| cwd.to_string());
        // The model a switch moves this session off, or `None` with no switch.
        // Asked before any guard, so that the sessions left alone for a reason
        // are the ones the switch was about, not every busy pane there is.
        let mut found = None;
        let mut moving = None;
        if let Some(sw) = &o.switch {
            let path = match &away {
                Some(a) => a.transcript.clone().unwrap_or_default(),
                None => match transcript_of(o, e, id, &ccwd, title, pid) {
                    Ok(t) => found.insert(t).0.clone(),
                    Err(why) => {
                        p.skipped
                            .push(format!("{} {}  {}, unresolved: {}", id, tgt, ver, why));
                        p.unresolved = true;
                        continue;
                    }
                },
            };
            let on = e.running(&path, away.as_ref().map_or(pid, |a| a.pid));
            match moves(sw, on.as_ref()) {
                Ok(true) => {}
                Ok(false) => {
                    if let (true, Some(r)) = (named(id), &on) {
                        p.skipped.push(format!(
                            "{} {}  on {}, not {}",
                            id,
                            tgt,
                            r.label(),
                            sw.from.label()
                        ));
                    }
                    continue;
                }
                Err(why) => {
                    p.skipped.push(format!("{} {}  {}", id, tgt, why));
                    continue;
                }
            }
            let label = on.as_ref().map(Running::label).unwrap_or_default();
            if let Some(a) = &away {
                p.skipped.push(format!(
                    "{} {}  on {}, shows background session {}: {}",
                    id, tgt, label, a.id, NO_BG_MODEL
                ));
                continue;
            }
            if id == o.self_pane {
                p.skipped.push(format!(
                    "{} {}  on {}, this pane: type /model in it (killing it would kill taimux)",
                    id, tgt, label
                ));
                continue;
            }
            moving = on;
        }

        if ver == newver && !o.include_current && o.switch.is_none() {
            // nothing to gain from interrupting it, as far as the version goes
            if named(id) {
                p.skipped.push(format!(
                    "{} {}  {}, already the installed version: --include-current restarts it anyway",
                    id, tgt, ver
                ));
            }
            continue;
        }
        if id == o.self_pane {
            p.skipped.push(format!(
                "{} {}  {}, this pane: restart it by hand (killing it would kill taimux)",
                id, tgt, ver
            ));
            continue;
        }
        let no_shell = e
            .pane_process(id)
            .is_some_and(|(ppid, pargv)| no_shell_under(pid, ppid, &pargv));
        // Said on the plan, since it changes what the restart does to the pane.
        let respawned = if no_shell {
            ", no shell under claude: the pane is respawned"
        } else {
            ""
        };

        let mut screen = e.capture(id);
        // A screen with no prompt box on it is either a session doing something
        // unusual or a pane too short to draw one, and those want opposite
        // answers: the first is a refusal, the second is a measurement that has
        // not been taken yet. Taking it costs the window a zoom for the
        // milliseconds claude needs to redraw, and buys a reading of the box, of
        // anything typed into it and of any dialog over it, none of which is on
        // the pane at the size it sits at. It happens here rather than after the
        // state check on purpose: `merge` is reading the same blank screen.
        if !screen.contains('❯') {
            if let Some(bigger) = e.capture_zoomed(id) {
                screen = bigger;
            }
        }
        let hook = e.hook_state(id, pid);
        let st = state::reading(&screen, e.own_state(id, pid, &screen), hook.as_deref());
        if st.as_str() != "idle" && !o.include_busy {
            p.skipped.push(format!(
                "{} {}  {}, {}: rerun when idle, or --include-busy",
                id,
                tgt,
                ver,
                st.as_str()
            ));
            continue;
        }
        // Idle is not the same as nothing to lose. A turn that left a shell or a
        // subagent running is over and its prompt is free, which is why the list
        // shows it idle, but that work runs as the session's children and dies
        // with it. This used to be one question, answered "working" for both, on
        // a pane whose two watchers were due to report hours later.
        if state::background(&screen, hook.as_deref()) && !o.include_busy {
            p.skipped.push(format!(
                "{} {}  {}, work still in flight: rerun once it reports back, or --include-busy",
                id, tgt, ver
            ));
            continue;
        }

        // A background session needs no ladder: its job id is what `claude
        // attach` and `claude respawn` both take, and the worker resumes its own
        // conversation.
        if let Some(a) = &away {
            if o.force_transcript.is_some() {
                p.skipped.push(format!(
                    "{} {}  {}, shows background session {}: --transcript does not apply, its worker is respawned instead",
                    id, tgt, ver, a.id
                ));
                continue;
            }
            if !typable_id(&a.id) {
                p.skipped.push(format!(
                    "{} {}  {}, shows background session {:?}, an id not safe to type",
                    id, tgt, ver, a.id
                ));
                continue;
            }
            if let Err(why) = settled(&screen, a.transcript.as_deref(), o, e) {
                p.skipped
                    .push(format!("{} {}  {}, not settled: {}", id, tgt, ver, why));
                continue;
            }
            p.go.push(Planned {
                pane: id.to_string(),
                target: tgt.to_string(),
                pid,
                cmd: format!("command claude attach {}", a.id),
                title: title.to_string(),
                via: if ver == newver {
                    format!(
                        "{}, already current, background session {}, {}{}",
                        ver,
                        a.id,
                        st.as_str(),
                        respawned
                    )
                } else {
                    format!(
                        "{} -> {}, background session {}, {}{}",
                        ver,
                        newver,
                        a.id,
                        st.as_str(),
                        respawned
                    )
                },
                respawn: Some(a.id.clone()),
                cwd: e.cwd_of(pid).unwrap_or_else(|| cwd.to_string()),
                transcript: a.transcript.clone().unwrap_or_default(),
                no_shell,
            });
            continue;
        }

        let looked = match found {
            Some(t) => Ok(t),
            None => transcript_of(o, e, id, &ccwd, title, pid),
        };
        let (transcript, via) = match looked {
            Ok(t) => t,
            Err(why) => {
                p.skipped
                    .push(format!("{} {}  {}, unresolved: {}", id, tgt, ver, why));
                p.unresolved = true;
                continue;
            }
        };

        if let Err(why) = settled(&screen, Some(&transcript), o, e) {
            p.skipped
                .push(format!("{} {}  {}, not settled: {}", id, tgt, ver, why));
            continue;
        }

        if let Some(first) = claimed.get(&transcript) {
            p.skipped.push(format!(
                "{} {}  {}, resolves to the same transcript as {}",
                id, tgt, ver, first
            ));
            continue;
        }
        claimed.insert(transcript.clone(), id.to_string());

        // The mode it is in now, which a plain resume would not bring back: the
        // footer of the screen read above, else the mode of its last turn.
        let mode = conv::current_mode(&screen, e.hook_mode(id, pid).as_deref());
        let argv = e.argv_of(pid);
        let (argv, versions) = match (&o.switch, &moving) {
            (Some(sw), Some(r)) => (
                sw.argv(&argv, r),
                if ver == newver {
                    format!("{}, {}", sw.label(r), ver)
                } else {
                    format!("{}, {} -> {}", sw.label(r), ver, newver)
                },
            ),
            _ => (
                model::carry(&argv, e.running(&transcript, pid).as_ref()),
                if ver == newver {
                    format!("{}, already current", ver)
                } else {
                    format!("{} -> {}", ver, newver)
                },
            ),
        };
        let Some(cmd) = conv::build_cmd(&argv, &transcript, &ccwd, cwd, mode.as_deref()) else {
            p.skipped
                .push(format!("{} {}  {}, could not read its argv", id, tgt, ver));
            continue;
        };
        p.go.push(Planned {
            pane: id.to_string(),
            target: tgt.to_string(),
            pid,
            cmd,
            title: title.to_string(),
            cwd: ccwd.clone(),
            transcript: transcript.clone(),
            via: format!("{}, {}, {}{}", versions, via, st.as_str(), respawned),
            respawn: None,
            no_shell,
        });
    }

    for w in &o.only_panes {
        if w.is_empty() {
            p.skipped.push("--pane was given no pane id".to_string());
        } else if !seen.contains(&w.as_str()) {
            p.skipped.push(format!(
                "{}  no agent runs in it, or there is no such pane: nothing to restart",
                w
            ));
        }
    }

    // Background sessions no pane shows, which only a whole plan looks for:
    // `--pane` names panes. Nothing to type into and no screen to read, so
    // `claude respawn` is the whole of the restart, and what stands in for the
    // screen is what Claude Code keeps itself: the session's own status, its
    // transcript, and the job's record of work it left running and of replies
    // saved for its next start. A worker some pane shows was dealt with above.
    if o.only_panes.is_empty() {
        for b in e.background() {
            if matched.contains(&b.pid) {
                continue;
            }
            matched.push(b.pid);
            if let Some(sw) = &o.switch {
                let on = e.running(b.transcript.as_deref().unwrap_or_default(), b.pid);
                match (moves(sw, on.as_ref()), &on) {
                    (Ok(true), Some(r)) => p.skipped.push(format!(
                        "{} background  on {}: {}",
                        b.id,
                        r.label(),
                        NO_BG_MODEL
                    )),
                    (Err(why), _) => p.skipped.push(format!("{} background  {}", b.id, why)),
                    _ => {}
                }
                continue;
            }
            let ver = b.version.clone().unwrap_or_else(|| "?".into());
            if ver == newver {
                continue;
            }
            match plan_bg(&b, o, e) {
                Ok(st) => p.go_bg.push(PlannedBg {
                    id: b.id.clone(),
                    pid: b.pid,
                    name: b.name.clone(),
                    via: format!("{} -> {}, no pane, {}", ver, newver, st.as_str()),
                }),
                Err(why) => p
                    .skipped
                    .push(format!("{} background  {}, {}", b.id, ver, why)),
            }
        }
    }

    // Which version a process with no pane runs is no part of a switch.
    if o.switch.is_some() {
        return p;
    }

    // Stale claude processes that are not a pane's foreground job. Reported,
    // never touched: a restart types into a PANE, and these have none, so the
    // only useful thing to do about a stale one is name it. The naming costs a
    // `claude agents --json`, so it is fetched lazily and once.
    let mut agents_json: Option<String> = None;
    for np in nonpane_pids(&matched, versions_dir) {
        let Some(ver) = e.version_of_pid(np) else {
            continue;
        };
        if ver == newver {
            continue;
        }
        let j = agents_json.get_or_insert_with(agents);
        p.skipped.push(format!(
            "pid {}  {}, not a tmux pane: {}",
            np,
            ver,
            describe_nonpane(&e.argv_of(np), j)
        ));
    }
    p
}

/// Why a background session is not moved to another model: `claude respawn`
/// (2.1.355) takes an id and nothing else.
const NO_BG_MODEL: &str = "claude respawn takes no model, claude attach it and type /model";

/// Whether a switch moves a session, or why that cannot be told.
fn moves(sw: &Switch, on: Option<&Running>) -> Result<bool, String> {
    let Some(r) = on else {
        return Err("nothing says which model it is on before its next reply".into());
    };
    match sw.judge(r) {
        Verdict::Move => Ok(true),
        Verdict::Leave => Ok(false),
        Verdict::EffortUnknown => Err(format!(
            "on {}, at an effort nothing says before its next reply: name {} alone to take any",
            r.key, sw.from.key
        )),
    }
}

/// A claude session and the model it is on.
pub struct OnModel {
    /// Its pane, or the job of a background session no pane shows.
    pub id: String,
    pub at: String,
    /// What it is on, or why nothing says.
    pub on: Result<Running, String>,
    pub title: String,
    /// Not a background session, which a switch cannot move.
    pub movable: bool,
}

/// Every claude session here and the model it is on.
pub fn models(rows: &str, e: &dyn Env) -> Vec<OnModel> {
    let running = |path: Option<&str>, pid: i32| {
        e.running(path.unwrap_or_default(), pid)
            .ok_or_else(|| "no reply yet".to_string())
    };
    let mut out = Vec::new();
    let mut shown = Vec::new();
    for f in rows.lines().map(|l| l.split('\t').collect::<Vec<_>>()) {
        if f.len() < 7 || f[3] != "claude" {
            continue;
        }
        let pid: i32 = f[4].parse().unwrap_or(0);
        let away = (pid != 0).then(|| e.elsewhere(f[0], pid)).flatten();
        let on = if pid == 0 {
            Err("no session process found".to_string())
        } else if let Some(a) = &away {
            shown.push(a.pid);
            running(a.transcript.as_deref(), a.pid)
        } else {
            let ccwd = e.cwd_of(pid).unwrap_or_else(|| f[2].to_string());
            e.resolve(f[0], &ccwd, f[6], pid).and_then(|t| {
                let path = t.split_once('\t').map_or(t.as_str(), |(p, _)| p);
                running(Some(path), pid)
            })
        };
        out.push(OnModel {
            id: f[0].to_string(),
            at: f[1].to_string(),
            on,
            title: f[6].to_string(),
            movable: away.is_none(),
        });
    }
    for b in e.background() {
        if !shown.contains(&b.pid) {
            out.push(OnModel {
                on: running(b.transcript.as_deref(), b.pid),
                id: b.id,
                at: "background".to_string(),
                title: b.name,
                movable: false,
            });
        }
    }
    out
}

/// `models`, as `taimux model` with nothing to switch prints it: which is also
/// what to type to switch it.
pub fn render_models(sessions: &[OnModel]) -> String {
    sessions
        .iter()
        .map(|s| {
            let on = match &s.on {
                Ok(r) => r.label(),
                Err(why) => format!("? ({})", why),
            };
            format!("{:<5} {:<14} {:<18} {}\n", s.id, s.at, on, s.title)
        })
        .collect()
}

/// Whether a background session no pane shows can be respawned, with the
/// state it is in when it can.
///
/// The guards a pane gets, from what there is to read in place of a screen. A
/// session waiting on an answer is refused whatever `--include-busy` says, as a
/// dialog on screen is, and so is one holding a reply saved for its next start:
/// a respawn sends that reply, which starts a turn nobody asked for now. A
/// record that says nothing of work in flight is not taken to mean none.
fn plan_bg(b: &BgSession, o: &Opts, e: &dyn Env) -> Result<state::State, String> {
    if !typable_id(&b.id) {
        return Err(format!("an id not safe to pass on: {:?}", b.id));
    }
    let st = match b.state {
        Some(st @ state::State::Idle) => st,
        Some(state::State::Input) => {
            return Err(format!(
                "waiting for an answer: claude attach {} to give it",
                b.id
            ))
        }
        Some(st @ state::State::Run) if o.include_busy => st,
        Some(st) => {
            return Err(format!(
                "{}: rerun when idle, or --include-busy",
                st.as_str()
            ))
        }
        None => return Err("says nothing of what it is doing".into()),
    };
    match b.in_flight {
        Some(f) if f.queued > 0 => {
            return Err(format!(
                "a reply is saved for its next start, which a respawn would send: claude attach {} to see it",
                b.id
            ))
        }
        _ if o.include_busy => {}
        Some(f) if f.tasks > 0 => {
            return Err(
                "work still in flight: rerun once it reports back, or --include-busy".into(),
            )
        }
        Some(_) => {}
        None => {
            return Err(
                "its job record says nothing of work in flight: --include-busy to respawn it anyway"
                    .into(),
            )
        }
    }
    if !o.include_busy {
        if let Some(text) = b.transcript.as_deref().and_then(|t| e.read_transcript(t)) {
            transcript_is_settled(&text, e.now()).map_err(|why| format!("not settled: {}", why))?;
        }
    }
    Ok(st)
}

/// The pane a skipped line is about and the reason it gives, for a line that is
/// about a pane: `%3 w:1.1  2.1.100, unresolved: no candidate`, or `%9  no agent
/// runs in it` for a pane the plan never found. None for anything else, a
/// process with no pane or a background session no pane shows.
pub fn skipped_pane(line: &str) -> Option<(&str, &str)> {
    let (who, why) = line.split_once("  ")?;
    let pane = who.split(' ').next()?;
    (pane.len() > 1 && pane.starts_with('%') && pane[1..].bytes().all(|b| b.is_ascii_digit()))
        .then(|| (pane, why.trim()))
}

/// Take out of a plan the sessions `since` says were started since the run was
/// asked for, by the run it waited behind, and what to print for them. Not
/// among the skipped, whose reasons are put on their rows as a restart that fell
/// short: these got the restart they were asked for.
pub fn leave_out(p: &mut Plan, since: &dyn Fn(i32) -> bool) -> Vec<String> {
    let mut said = Vec::new();
    let mut gone = |pid: i32, who: String| {
        let done = since(pid);
        if done {
            said.push(format!("{}  already restarted by the run before", who));
        }
        !done
    };
    p.go.retain(|g| gone(g.pid, format!("{} {}", g.pane, g.target)));
    p.go_bg
        .retain(|b| gone(b.pid, format!("{} background", b.id)));
    said
}

/// The plan, as the reader sees it. Byte-for-byte what bash printed, because the
/// only way to know a port of this is right is to compare it.
pub fn render(p: &Plan) -> String {
    let mut s = format!("claude: {} installed at {}\n\n", p.newver, p.launcher);
    if p.go.is_empty() && p.go_bg.is_empty() {
        s.push_str("nothing to restart.\n");
    } else {
        s.push_str(&format!("to restart ({}):\n", p.go.len() + p.go_bg.len()));
        for g in &p.go {
            s.push_str(&format!("  {:<5} {:<14} {}\n", g.pane, g.target, g.title));
            s.push_str(&format!("        {}\n", g.via));
            match &g.respawn {
                Some(job) => {
                    s.push_str(&format!("        claude respawn {}, then {}\n", job, g.cmd))
                }
                None => s.push_str(&format!("        {}\n", g.cmd)),
            }
        }
        for b in &p.go_bg {
            s.push_str(&format!("  {:<5} {:<14} {}\n", b.id, "background", b.name));
            s.push_str(&format!("        {}\n", b.via));
            s.push_str(&format!("        claude respawn {}\n", b.id));
        }
    }
    if !p.skipped.is_empty() {
        s.push_str(&format!("\nskipped ({}):\n", p.skipped.len()));
        for k in &p.skipped {
            s.push_str(&format!("  {}\n", k));
        }
    }
    if p.unresolved {
        s.push_str(
            "\nAn unresolved pane means guessing, so it was left alone: restart it by hand\n\
             with `claude -c` in that pane, or from its /resume picker. Each session records\n\
             its pane at the next SessionStart, so a pane resolves cleanly once restarted.\n",
        );
    }
    s
}

/// Is there no shell under claude for the resume command to be typed into? A
/// restart types it into the shell claude leaves behind, so a pane with no such
/// shell closes the moment claude exits (or sits dead, under `remain-on-exit`),
/// and the session with it unless the pane is kept and respawned, which is what
/// a restart does with one. Found the hard way, before it did: three sessions
/// were lost to a run that then reported them `did not exit, left alone`.
///
/// Two shapes: claude IS the pane's process (`tmux new-window 'claude ...'`, or
/// a `bash -c` that exec'd its one command), and a shell started to run a
/// command, `sh -c ...`, which exits as soon as that command does.
pub fn no_shell_under(claude_pid: i32, pane_pid: i32, pane_argv: &[String]) -> bool {
    pane_pid == claude_pid || command_shell(pane_argv).is_some()
}

/// What became of one pane a restart acted on.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The old session exited and its replacement was started: typed into the
    /// shell it left, or respawned in a pane that had none.
    Typed,
    /// The old session never exited, so nothing was typed and it runs on.
    StillRunning,
    /// The old session exited and its pane went with it (`dead` when
    /// `remain-on-exit` keeps it as a dead pane): nothing could be typed, so the
    /// session is NOT resumed.
    PaneGone { dead: bool },
    /// The old session exited and the pane is there, but typing failed.
    TypeFailed,
    /// A pane with no shell under claude could not be kept open for the
    /// restart, so it was not touched and its session runs on.
    NotKept,
    /// A pane with no shell under claude was kept open, dead, but tmux would
    /// not respawn it: the session is not resumed, and the pane is still there
    /// to respawn by hand.
    RespawnFailed,
    /// A pane with no shell under claude went on running something else once
    /// claude exited, so there was neither a shell to type into nor a dead pane
    /// to respawn.
    PaneRunsOn,
    /// The session planned for was gone before anything was done, so what is in
    /// the pane now is somebody else's, and was not touched.
    Replaced,
}

/// The few things a restart does to the outside world, so the sequence can be
/// driven against a fake as well as against tmux.
pub trait Driver {
    fn send_keys(&self, pane: &str, keys: &[&str]) -> bool;
    fn alive(&self, pid: i32) -> bool;
    /// Whether that pid is still a claude, which a pid handed out again is not.
    fn is_claude(&self, pid: i32) -> bool;
    /// `None` when the pane no longer exists, else whether it is a dead pane.
    fn pane_dead(&self, pane: &str) -> Option<bool>;
    fn sleep_ms(&self, ms: u64);
    /// The pane's own `remain-on-exit`, `""` when only the window's or the
    /// global one applies; `None` when tmux would not say.
    fn remain_on_exit(&self, pane: &str) -> Option<String>;
    /// Set the pane's own `remain-on-exit`, or unset it with `None`.
    fn set_remain_on_exit(&self, pane: &str, value: Option<&str>) -> bool;
    /// Start `cmd` in a dead pane, in `cwd`.
    fn respawn_pane(&self, pane: &str, cwd: &str, cmd: &str) -> bool;
    /// End a background session's client still running a claude binary.
    fn terminate(&self, pid: i32);
}

/// tmux and `/proc`, for real.
pub struct LiveDriver;

impl Driver for LiveDriver {
    fn send_keys(&self, pane: &str, keys: &[&str]) -> bool {
        let mut args = vec!["send-keys", "-t", pane];
        args.extend_from_slice(keys);
        tmux::run(&args)
    }
    fn alive(&self, pid: i32) -> bool {
        alive(pid)
    }
    fn is_claude(&self, pid: i32) -> bool {
        version_of_pid(pid, &versions_dir()).is_some()
    }
    fn pane_dead(&self, pane: &str) -> Option<bool> {
        pane_dead_of(
            pane,
            &tmux::ask(&[
                "display-message",
                "-p",
                "-t",
                pane,
                "#{pane_id} #{pane_dead}",
            ])?,
        )
    }
    fn sleep_ms(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    fn remain_on_exit(&self, pane: &str) -> Option<String> {
        tmux::ask(&[
            "show-options",
            "-p",
            "-q",
            "-v",
            "-t",
            pane,
            "remain-on-exit",
        ])
    }
    fn set_remain_on_exit(&self, pane: &str, value: Option<&str>) -> bool {
        match value {
            Some(v) => tmux::run(&["set-option", "-p", "-t", pane, "remain-on-exit", v]),
            None => tmux::run(&["set-option", "-p", "-u", "-t", pane, "remain-on-exit"]),
        }
    }
    fn respawn_pane(&self, pane: &str, cwd: &str, cmd: &str) -> bool {
        // One string, so tmux hands it to the default shell the way `new-window`
        // did when taimux opened the pane: `cmd` is quoted for a shell.
        tmux::run(&["respawn-pane", "-t", pane, "-c", cwd, cmd])
    }
    fn terminate(&self, pid: i32) {
        // Only a process still running a claude binary is signalled: a pid that
        // has gone and been handed out again is somebody else's.
        if version_of_pid(pid, &versions_dir()).is_none() {
            return;
        }
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// Whether a pane is dead, from `#{pane_id} #{pane_dead}` as tmux expanded it,
/// and `None` when it is not the pane asked about. tmux 3.7 answers a
/// `display-message -t` naming a pane that has gone with an empty expansion and
/// a success, measured on 3.7b, so a gone pane read `#{pane_dead}` as `""`, which
/// is to say alive, and a session that went with its pane was reported as a
/// failed typing rather than as lost. The id has to come back for the answer to
/// count.
fn pane_dead_of(pane: &str, got: &str) -> Option<bool> {
    let (id, dead) = got.trim().split_once(' ')?;
    (id == pane).then(|| dead == "1")
}

/// A pane with no shell under claude, kept open through the restart: the
/// pane's own `remain-on-exit` turned on, so the pane stays as a dead one when
/// claude exits rather than closing and taking the session with it, and put
/// back as it was when this goes out of scope, whichever way the restart ended.
///
/// Put back after a respawn as well as on the way out of a failure: unsetting
/// the option leaves a pane that is already dead where it is (measured on tmux
/// 3.7b), so a pane the respawn failed on stays there to be respawned by hand.
/// Only the pane's own value is touched: the window's and the global one stay
/// whatever the user made them.
pub struct Kept<'a> {
    d: &'a dyn Driver,
    pane: String,
    /// The pane's own value before, `""` when it had none.
    was: String,
}

impl<'a> Kept<'a> {
    pub fn begin(d: &'a dyn Driver, pane: &str) -> Option<Kept<'a>> {
        let was = d.remain_on_exit(pane)?;
        if !d.set_remain_on_exit(pane, Some("on")) {
            return None;
        }
        Some(Kept {
            d,
            pane: pane.to_string(),
            was,
        })
    }
}

impl Drop for Kept<'_> {
    fn drop(&mut self) {
        let was = (!self.was.is_empty()).then_some(self.was.as_str());
        self.d.set_remain_on_exit(&self.pane, was);
    }
}

/// Interrupt a session, wait for it to go, and start its replacement.
///
/// Two Ctrl-Cs, because the first one arms claude's "press again to exit" and the
/// second takes it. `/exit` after six waits is for a session that ignores both,
/// and thirty waits (twelve seconds) is where it gives up rather than typing a
/// command into a pane that still has a session in it.
pub fn restart_pane(g: &Planned) -> Outcome {
    restart_pane_with(&LiveDriver, g)
}

/// `restart_pane` against any driver.
pub fn restart_pane_with(d: &dyn Driver, g: &Planned) -> Outcome {
    // A plan is minutes old by its last pane. A session that ended meanwhile, or
    // was restarted by hand, leaves the wait below nothing to wait for, and the
    // resume command would go straight to whatever has the pane now.
    if !d.is_claude(g.pid) {
        return Outcome::Replaced;
    }
    // Before claude is touched, so a pane that cannot be kept is not touched
    // at all.
    let _kept = match g.no_shell {
        true => match Kept::begin(d, &g.pane) {
            Some(k) => Some(k),
            None => return Outcome::NotKept,
        },
        false => None,
    };
    d.send_keys(&g.pane, &["C-c"]);
    d.sleep_ms(300);
    d.send_keys(&g.pane, &["C-c"]);

    let mut waited = 0;
    let mut sent_exit = false;
    while d.alive(g.pid) {
        d.sleep_ms(400);
        waited += 1;
        if waited >= 6 && !sent_exit {
            d.send_keys(&g.pane, &["/exit", "Enter"]);
            sent_exit = true;
        }
        if waited >= 30 {
            return Outcome::StillRunning;
        }
    }
    put_back(d, g)
}

/// Start a pane's replacement session once the old one has gone.
///
/// The pane is looked at BEFORE anything is typed: a pane that closed with its
/// session, or died with it, is reported as such rather than as a session left
/// running, which is what a failed `send-keys` used to be read as. A pane with
/// no shell under claude is expected to be dead, kept by `Kept`, and is
/// respawned with the command instead; its `sh -c` can take a moment longer
/// than claude to exit, hence the wait.
fn put_back(d: &dyn Driver, g: &Planned) -> Outcome {
    if g.no_shell {
        for _ in 0..15 {
            match d.pane_dead(&g.pane) {
                None => return Outcome::PaneGone { dead: false },
                Some(true) => {
                    return if d.respawn_pane(&g.pane, &g.cwd, &g.cmd) {
                        Outcome::Typed
                    } else {
                        Outcome::RespawnFailed
                    };
                }
                Some(false) => d.sleep_ms(200),
            }
        }
        return Outcome::PaneRunsOn;
    }
    d.sleep_ms(500);
    match d.pane_dead(&g.pane) {
        None => return Outcome::PaneGone { dead: false },
        Some(true) => return Outcome::PaneGone { dead: true },
        Some(false) => {}
    }
    d.send_keys(&g.pane, &["C-c"]);
    d.sleep_ms(200);
    if d.send_keys(&g.pane, &[&g.cmd, "Enter"]) {
        return Outcome::Typed;
    }
    // The pane can still go between the look and the keys.
    match d.pane_dead(&g.pane) {
        None => Outcome::PaneGone { dead: false },
        Some(true) => Outcome::PaneGone { dead: true },
        Some(false) => Outcome::TypeFailed,
    }
}

/// The session id a transcript path names, its file stem.
fn session_of(transcript: &str) -> String {
    std::path::Path::new(transcript)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| transcript.to_string())
}

/// What the run prints for a pane that went with its session, which has to say
/// plainly that the session was NOT resumed and how to resume it by hand.
pub fn lost_line(g: &Planned, dead: bool) -> String {
    let how = if dead {
        format!(
            "pane {} died when claude exited (remain-on-exit keeps it dead)",
            g.pane
        )
    } else {
        format!("pane {} closed when claude exited", g.pane)
    };
    format!(
        "{}, session {} NOT resumed: resume it with `{}` in {}",
        how,
        session_of(&g.transcript),
        g.cmd,
        g.cwd
    )
}

/// The last line of a run. Lost sessions get a count of their own, so the
/// summary can never fold a session that is gone into the ones left running.
pub fn summary(ok: usize, bad: usize, lost: usize) -> String {
    if lost == 0 {
        format!("{} restarted, {} needing a look", ok, bad)
    } else {
        format!(
            "{} restarted, {} needing a look, {} LOST (pane closed, session not resumed, see above)",
            ok, bad, lost
        )
    }
}

/// Ask agent view's supervisor to put a background session on the version it
/// runs now, by the route Claude Code documents.
///
/// `claude respawn <id>` (2.1.333) stops the worker and resumes the same
/// conversation, under the same id and in the same permission mode, in a new
/// one, in about half a second. Measured with a client attached, which the
/// supervisor's own sweep of stale workers refuses. The new worker runs the
/// supervisor's version, which is the installed one once the supervisor has
/// taken an update. Run by path rather than by name, so no alias or function in
/// anybody's shell gets between `claude` and its subcommand.
pub fn respawn(launcher: &str, job: &str) -> Result<(), String> {
    let o = std::process::Command::new(launcher)
        .args(["respawn", job])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("could not run {}: {}", launcher, e))?;
    if o.status.success() {
        return Ok(());
    }
    let said = format!(
        "{}\n{}",
        String::from_utf8_lossy(&o.stderr),
        String::from_utf8_lossy(&o.stdout)
    );
    Err(said
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("claude respawn {}: {}", job, o.status)))
}

/// Take a pane's client off the background session just respawned, and attach
/// the pane to it again.
///
/// A `claude attach` client exits by itself when its session restarts
/// ("Session <id> has exited"). Agent view's client, which is what a pane whose
/// conversation was moved into the background runs, goes back to its list
/// ("That session was stopped") and stays. That one is ended with SIGTERM
/// rather than with keys: a key reaches whichever session the client shows, and
/// a client showing some other session would hand two Ctrl-Cs to THAT one's
/// worker. A signal reaches the client alone, which holds no conversation of
/// its own. Measured on 2.1.333: gone in about 600ms.
///
/// A pane with no shell under its client has to be `Kept` by the caller, and
/// from BEFORE `respawn`: the client exits the moment its session does, so
/// keeping the pane here would be too late.
pub fn reattach(g: &Planned) -> Outcome {
    reattach_with(&LiveDriver, g)
}

/// `reattach` against any driver.
pub fn reattach_with(d: &dyn Driver, g: &Planned) -> Outcome {
    let gone = |polls: u32| {
        for _ in 0..polls {
            if !d.alive(g.pid) {
                return true;
            }
            d.sleep_ms(200);
        }
        !d.alive(g.pid)
    };
    if !gone(10) {
        d.terminate(g.pid);
    }
    if !gone(25) {
        return Outcome::StillRunning;
    }
    put_back(d, g)
}

/// What the run prints for a pane whose restart fell short of a new session,
/// and whether that session is lost (its pane gone with it) rather than only
/// needing a look. `None` for `Typed`, which the run goes on to check.
pub fn fell_short(g: &Planned, o: &Outcome) -> Option<(String, bool)> {
    let line = match o {
        Outcome::Typed => return None,
        Outcome::PaneGone { dead } => return Some((lost_line(g, *dead), true)),
        Outcome::StillRunning if g.respawn.is_some() => {
            "respawned, but its client did not exit: attach it by hand".to_string()
        }
        Outcome::StillRunning => "did not exit, left alone".to_string(),
        Outcome::Replaced => {
            "its session ended or was restarted after the plan was made, left alone".to_string()
        }
        Outcome::TypeFailed => format!(
            "exited, but typing the resume command failed: resume it with `{}` in {}",
            g.cmd, g.cwd
        ),
        Outcome::NotKept => {
            "no shell under claude, and tmux would not keep the pane open for the restart: left alone"
                .to_string()
        }
        Outcome::RespawnFailed => format!(
            "exited, but tmux would not respawn pane {}, which stays dead: \
             `tmux respawn-pane -t {} -c {} {}` resumes it",
            g.pane,
            g.pane,
            tmux::shell_quote(&g.cwd),
            tmux::shell_quote(&g.cmd)
        ),
        Outcome::PaneRunsOn => format!(
            "exited, but pane {} went on running something else, so nothing was started: \
             resume it with `{}` in {}",
            g.pane, g.cmd, g.cwd
        ),
    };
    Some((line, false))
}

/// Is a pid still there? `/proc` rather than `kill -0`, since nothing is being
/// signalled and a directory read cannot be mistaken for one.
fn alive(pid: i32) -> bool {
    std::path::Path::new(&format!("/proc/{}", pid)).exists()
}

/// The default answer is yes, so a bare Enter restarts. The plan has already been
/// printed by then, which is what makes that safe.
pub fn confirm_yes(answer: &str) -> bool {
    matches!(answer.trim(), "" | "y" | "Y" | "yes" | "YES" | "Yes")
}

/// The live implementation of everything `plan` needs.
pub struct Live {
    pub versions_dir: String,
}

impl Env for Live {
    fn capture(&self, pane: &str) -> String {
        tmux::ask_raw(&["capture-pane", "-p", "-t", pane]).unwrap_or_default()
    }
    fn capture_zoomed(&self, pane: &str) -> Option<String> {
        capture_zoomed(pane)
    }
    fn hook_state(&self, pane: &str, pid: i32) -> Option<String> {
        taimux_core::hook::hook_state_of(pane, pid)
    }
    fn hook_mode(&self, pane: &str, pid: i32) -> Option<String> {
        taimux_core::hook::hook_entry(pane, pid).map(|e| e.mode)
    }
    fn own_state(&self, pane: &str, pid: i32, screen: &str) -> Option<state::State> {
        taimux_core::status::of(pid, &|| {
            taimux_core::status::Seen::with(pane, screen.to_string())
        })
        .and_then(|o| o.state())
    }
    fn elsewhere(&self, pane: &str, pid: i32) -> Option<Elsewhere> {
        // the pane is only read when its process is agent view's client
        let o = taimux_core::status::of(pid, &|| {
            taimux_core::status::Seen::with(pane, self.capture(pane))
        })
        .filter(|o| o.via.elsewhere())?;
        let id = if o.job.is_empty() {
            o.session_id.get(..8).unwrap_or(&o.session_id)
        } else {
            &o.job
        };
        Some(Elsewhere {
            id: id.to_string(),
            pid: o.pid,
            version: version_of_pid(o.pid, &self.versions_dir),
            transcript: o.transcript().map(|t| t.display().to_string()),
        })
    }
    fn background(&self) -> Vec<BgSession> {
        taimux_core::status::background()
            .into_iter()
            .map(|o| {
                let id = if o.job.is_empty() {
                    o.session_id.get(..8).unwrap_or(&o.session_id).to_string()
                } else {
                    o.job.clone()
                };
                BgSession {
                    version: version_of_pid(o.pid, &self.versions_dir),
                    state: o.state(),
                    transcript: o.transcript().map(|t| t.display().to_string()),
                    in_flight: taimux_core::status::in_flight(&id),
                    pid: o.pid,
                    name: o.name,
                    id,
                }
            })
            .collect()
    }
    fn pane_process(&self, pane: &str) -> Option<(i32, Vec<String>)> {
        let pid: i32 = tmux::ask(&["display-message", "-p", "-t", pane, "#{pane_pid}"])?
            .trim()
            .parse()
            .ok()?;
        Some((pid, conv::argv_of(pid)))
    }
    fn version_of_pid(&self, pid: i32) -> Option<String> {
        version_of_pid(pid, &self.versions_dir)
    }
    fn cwd_of(&self, pid: i32) -> Option<String> {
        std::fs::read_link(format!("/proc/{}/cwd", pid))
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
    }
    fn argv_of(&self, pid: i32) -> Vec<String> {
        conv::argv_of(pid)
    }
    fn resolve(&self, pane: &str, cwd: &str, title: &str, pid: i32) -> Result<String, String> {
        conv::resolve(pane, cwd, title, pid)
            .map(|r| format!("{}\t{}", r.transcript.display(), r.why))
    }
    fn read_transcript(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }
    fn running(&self, transcript: &str, pid: i32) -> Option<Running> {
        model::of_session(std::path::Path::new(transcript), pid)
    }
    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }
}

/// What a session started right now would run, refusing rather than guessing when
/// the launcher points somewhere unexpected.
pub fn installed(launcher: &str, versions_dir: &str) -> Result<String, String> {
    let target = std::fs::canonicalize(launcher)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let prefix = format!("{}/", versions_dir);
    match target.strip_prefix(&prefix) {
        Some(rest) if !rest.is_empty() => Ok(rest.split('/').next().unwrap_or(rest).to_string()),
        _ => Err(format!(
            "restart: {} does not point into {} (got '{}')",
            launcher,
            versions_dir,
            if target.is_empty() {
                "nothing"
            } else {
                &target
            }
        )),
    }
}

pub fn versions_dir() -> String {
    format!(
        "{}/.local/share/claude/versions",
        std::env::var("HOME").unwrap_or_default()
    )
}

pub fn launcher() -> String {
    format!(
        "{}/.local/bin/claude",
        std::env::var("HOME").unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timestamp_becomes_epoch_seconds() {
        // 2026-09-02T01:23:45Z
        assert_eq!(parse_iso8601("2026-09-02T01:23:45.678Z"), Some(1788312225));
        assert_eq!(parse_iso8601("1970-01-01T00:00:00Z"), Some(0));
        // a leap day, which a hand-rolled calendar is where it goes wrong
        assert_eq!(parse_iso8601("2024-02-29T00:00:00Z"), Some(1709164800));
    }

    /// Anything not of that exact shape reads as "no answer", which the caller
    /// treats as not-evidence rather than as busy: guessing busy would skip a
    /// pane on a malformed line forever.
    #[test]
    fn an_unparseable_timestamp_is_no_answer() {
        assert_eq!(parse_iso8601(""), None);
        assert_eq!(parse_iso8601("yesterday"), None);
        assert_eq!(parse_iso8601("2026-09-02 01:23:45"), None);
        assert_eq!(parse_iso8601("2026-13-02T01:23:45Z"), None);
    }

    #[test]
    fn a_tool_call_still_running_is_not_settled() {
        let t = r#"{"type":"assistant","message":{"content":[{"type":"tool_use"}]},"timestamp":"2020-01-01T00:00:00Z"}"#;
        assert_eq!(
            transcript_is_settled(t, 1788312225),
            Err("a tool call is still running".into())
        );
    }

    /// Insurance for the screen reading, which is the most fragile thing here.
    #[test]
    fn recent_activity_is_not_settled_whatever_the_screen_said() {
        let t = r#"{"type":"user","timestamp":"2026-09-02T01:23:45Z"}"#;
        assert!(transcript_is_settled(t, 1788312225 + 10).is_err());
        assert!(transcript_is_settled(t, 1788312225 + 100).is_ok());
    }

    #[test]
    fn an_empty_or_odd_transcript_does_not_block() {
        assert!(transcript_is_settled("", 0).is_ok());
        assert!(transcript_is_settled("not json at all\n", 0).is_ok());
        // no timestamp: nothing to judge recency by
        assert!(transcript_is_settled(r#"{"type":"user"}"#, 0).is_ok());
    }

    /// A dialog is what `state::awaits_input` recognises, so the fixture has to
    /// be one it would: either the footer in the last few lines, or a numbered
    /// choice on the LOWEST prompt line. A made-up shape asserts nothing.
    #[test]
    fn a_dialog_on_screen_blocks_a_restart() {
        let footer = "some output\n\nDo you want to proceed?\n";
        assert_eq!(
            screen_has_no_dialog(footer),
            Err("a dialog is waiting for an answer".into())
        );
        let choice = "some output\n1. Yes\n2. No\n❯ 1. Yes\n";
        assert_eq!(
            screen_has_no_dialog(choice),
            Err("a dialog is waiting for an answer".into())
        );
        // an ordinary idle screen is not a dialog
        assert!(screen_has_no_dialog("some output\n❯ \n").is_ok());
    }

    /// A half-pressed Ctrl-C is the one state where the keystroke that starts a
    /// restart is also an answer to something else.
    #[test]
    fn a_half_pressed_ctrl_c_blocks_a_restart() {
        let screen = "work\n\nPress Ctrl-C again to exit\n";
        assert_eq!(
            screen_has_no_dialog(screen),
            Err("a Ctrl-C is already half-pressed".into())
        );
    }

    #[test]
    fn an_empty_prompt_box_is_no_draft() {
        assert!(screen_has_no_draft("stuff\n❯ \n").is_ok());
        // the non-breaking space claude pads the box with is not a draft
        assert!(screen_has_no_draft("stuff\n❯ \u{a0}\u{a0}\n").is_ok());
        assert_eq!(
            screen_has_no_draft("stuff\n❯ half a thought\n"),
            Err("unsent text in the prompt box".into())
        );
    }

    /// The four rows a pane has to be given before any of this can be asked of
    /// it, and the two it can be left at.
    #[test]
    fn a_pane_tall_enough_to_read_is_left_alone() {
        // already showing its box: nothing to gain, and nothing touched
        assert!(zoom_steps("%1", false, 6, 40, "%2", "%3").is_none());
        assert!(zoom_steps("%1", false, 40, 40, "%2", "%3").is_none());
        // a window no taller than the pane has no rows to lend it
        assert!(zoom_steps("%1", false, 3, 3, "%2", "%3").is_none());
        assert!(zoom_steps("%1", false, 3, 5, "%2", "%3").is_none());
    }

    /// The common shape: a three-row pane in a window nobody has zoomed. One
    /// zoom out and back, and the pane that was active is active again with the
    /// pane that was behind it still behind it.
    #[test]
    fn a_short_pane_is_zoomed_and_the_selection_put_back() {
        let (go, back) = zoom_steps("%1", false, 3, 17, "%2", "%3").unwrap();
        assert_eq!(go, vec![vec!["resize-pane", "-Z", "-t", "%1"]]);
        assert_eq!(
            back,
            vec![
                vec!["resize-pane", "-Z", "-t", "%1"],
                vec!["select-pane", "-t", "%3"],
                vec!["select-pane", "-t", "%2"],
            ]
        );
    }

    /// A window that arrives zoomed on another pane takes TWO `-Z` to zoom this
    /// one, because the first is spent switching the other one off, and it is
    /// owed a re-zoom at the end.
    #[test]
    fn a_window_zoomed_elsewhere_is_handed_back_zoomed() {
        let (go, back) = zoom_steps("%1", true, 3, 17, "%2", "%3").unwrap();
        assert_eq!(
            go,
            vec![
                vec!["resize-pane", "-Z", "-t", "%1"],
                vec!["resize-pane", "-Z", "-t", "%1"],
            ]
        );
        assert_eq!(
            back,
            vec![
                vec!["resize-pane", "-Z", "-t", "%1"],
                vec!["select-pane", "-t", "%3"],
                vec!["select-pane", "-t", "%2"],
                vec!["resize-pane", "-Z", "-t", "%2"],
            ]
        );
    }

    /// Zooming the pane that is already active changes no selection, so putting
    /// one back would be the only thing that moved it.
    #[test]
    fn an_active_short_pane_has_no_selection_to_restore() {
        let (go, back) = zoom_steps("%1", false, 3, 17, "%1", "%3").unwrap();
        assert_eq!(go.len(), 1);
        assert_eq!(back, vec![vec!["resize-pane", "-Z", "-t", "%1"]]);
    }

    /// No box at all means the screen is not what it is expected to be, and that
    /// is a refusal rather than a shrug.
    #[test]
    fn no_prompt_box_is_a_refusal() {
        assert_eq!(
            screen_has_no_draft("just some text\n"),
            Err("no prompt box on screen".into())
        );
        // …but a genuinely blank screen is not judged at all
        assert!(screen_has_no_draft("").is_ok());
        assert!(screen_has_no_draft("   \n\n").is_ok());
    }

    #[test]
    fn a_bare_enter_confirms() {
        assert!(confirm_yes(""));
        assert!(confirm_yes("y"));
        assert!(confirm_yes("YES"));
        assert!(!confirm_yes("n"));
        assert!(!confirm_yes("no"));
        assert!(!confirm_yes("maybe"));
    }

    #[test]
    fn the_launcher_must_point_into_the_versions_dir() {
        let root = std::env::temp_dir().join(format!("jmrs{}", std::process::id()));
        let vers = root.join("versions");
        std::fs::create_dir_all(&vers).unwrap();
        std::fs::write(vers.join("2.1.258"), "x").unwrap();
        let link = root.join("claude");
        std::os::unix::fs::symlink(vers.join("2.1.258"), &link).unwrap();
        assert_eq!(
            installed(&link.to_string_lossy(), &vers.to_string_lossy()),
            Ok("2.1.258".into())
        );
        // pointing elsewhere is a refusal that names what it found
        std::fs::write(root.join("elsewhere"), "x").unwrap();
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), &link).unwrap();
        let e = installed(&link.to_string_lossy(), &vers.to_string_lossy()).expect_err("refused");
        assert!(e.contains("elsewhere"));
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// A claude process that is not any pane's foreground job: Zed's ACP bridge, a
/// background agent, one of the daemon's spare pty hosts.
///
/// Reported, never touched. A restart types into a PANE, and these have none, so
/// the only useful thing to do about a stale one is name it.
pub fn nonpane_pids(matched: &[i32], versions_dir: &str) -> Vec<i32> {
    let mut out = Vec::new();
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else {
            continue;
        };
        if matched.contains(&pid) {
            continue;
        }
        // Either its comm is "claude" (pgrep -x claude) or it is running out of
        // the versions directory (pgrep -f "^<vdir>/").
        let comm = std::fs::read_to_string(format!("/proc/{}/comm", pid)).unwrap_or_default();
        let argv = conv::argv_of(pid);
        let is_claude = comm.trim() == "claude"
            || argv
                .first()
                .map(|a| a.starts_with(&format!("{}/", versions_dir)))
                .unwrap_or(false);
        if is_claude {
            out.push(pid);
        }
    }
    out.sort_unstable();
    out
}

/// The object in a JSON array whose `key` starts with `prefix`, as raw text.
///
/// A brace matcher rather than a parser, and rather than the `jq` the bash
/// version shelled out to. It only has to find one element of one array, and the
/// depth count is what makes it safe against nested objects: taking everything
/// between the first `{` and the first `}` would truncate any element with a
/// nested field.
fn json_object_with_prefix(text: &str, key: &str, prefix: &str) -> Option<String> {
    let needle = format!("\"{}\":\"{}", key, prefix);
    let at = text.find(&needle).or_else(|| {
        let spaced = format!("\"{}\": \"{}", key, prefix);
        text.find(&spaced)
    })?;
    // back to the opening brace of the object holding it
    let mut depth = 0i32;
    let bytes = text.as_bytes();
    let mut start = None;
    for i in (0..at).rev() {
        match bytes[i] {
            b'}' => depth += 1,
            b'{' => {
                if depth == 0 {
                    start = Some(i);
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    let start = start?;
    // forward to its matching close
    let mut depth = 0i32;
    for i in start..bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(text[start..=i].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// What to say about a claude that has no pane.
///
/// `agents_json` is `claude agents --json`, which costs about three seconds of
/// CLI startup, so it is fetched once by the caller and only when something needs
/// naming. Its own `pid` field points at the pty-host wrapper rather than at the
/// session, so it is read for kind, state and name and nothing else.
pub fn describe_nonpane(argv: &[String], agents_json: &str) -> String {
    if argv.is_empty() {
        return "gone".into();
    }
    let (mut sid, mut res, mut forked) = (String::new(), String::new(), false);
    for i in 1..argv.len() {
        match argv[i].as_str() {
            "--fork-session" => forked = true,
            "--session-id" => sid = argv.get(i + 1).cloned().unwrap_or_default(),
            "-r" | "--resume" => res = argv.get(i + 1).cloned().unwrap_or_default(),
            _ => {}
        }
    }
    let own = base_id(if sid.is_empty() { &res } else { &sid });
    let parent = if forked && !res.is_empty() {
        base_id(&res)
    } else {
        String::new()
    };

    let (mut kind, mut st, mut name) = ("?".to_string(), "?".to_string(), String::new());
    if !own.is_empty() {
        if let Some(obj) = json_object_with_prefix(agents_json, "sessionId", &own) {
            let f = |k: &str| taimux_core::json::field(&obj, k);
            let k = f("kind");
            if !k.is_empty() {
                kind = k;
            }
            let s = {
                let a = f("state");
                if a.is_empty() {
                    f("status")
                } else {
                    a
                }
            };
            if !s.is_empty() {
                st = s;
            }
            name = f("name");
        }
    }
    let mut out = format!("{} {}", kind, st);
    if forked {
        out.push_str(" fork");
    }
    if !name.is_empty() {
        out.push_str(&format!(" \"{}\"", name));
    }
    if !own.is_empty() {
        out.push_str(&format!(" [{}]", own.chars().take(8).collect::<String>()));
    }
    if !parent.is_empty() {
        out.push_str(&format!(
            " of [{}]",
            parent.chars().take(8).collect::<String>()
        ));
    }
    out
}

/// `basename x .jsonl`: a session id, whether it arrived as one or as a path.
fn base_id(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let b = s.rsplit('/').next().unwrap_or(s);
    b.strip_suffix(".jsonl").unwrap_or(b).to_string()
}

#[cfg(test)]
mod nonpane_tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_session_id_is_read_out_of_a_path_or_taken_as_it_stands() {
        assert_eq!(base_id("/a/b/263946b5-9bd7.jsonl"), "263946b5-9bd7");
        assert_eq!(base_id("263946b5"), "263946b5");
        assert_eq!(base_id(""), "");
    }

    /// The depth count is the whole point: taking everything between the first
    /// brace and the first close would truncate any element with a nested field,
    /// and `claude agents --json` has them.
    #[test]
    fn the_right_object_comes_back_whole() {
        let j = r#"[{"sessionId":"aaa111","kind":"task","meta":{"a":1},"name":"first"},
                    {"sessionId":"bbb222","kind":"agent","name":"second"}]"#;
        let o = json_object_with_prefix(j, "sessionId", "bbb222").expect("found");
        assert!(o.contains("second"));
        assert!(!o.contains("first"));
        let o = json_object_with_prefix(j, "sessionId", "aaa").expect("found by prefix");
        assert!(o.contains("first"));
        assert!(
            o.contains("\"meta\":{\"a\":1}"),
            "nested field truncated: {}",
            o
        );
        assert!(json_object_with_prefix(j, "sessionId", "zzz").is_none());
    }

    #[test]
    fn a_process_with_no_argv_is_simply_gone() {
        assert_eq!(describe_nonpane(&[], "[]"), "gone");
    }

    #[test]
    fn an_unnamed_session_still_says_what_it_can() {
        let d = describe_nonpane(&v(&["claude", "--session-id", "263946b5-9bd7"]), "[]");
        assert_eq!(d, "? ? [263946b5]");
    }

    #[test]
    fn a_named_one_says_kind_state_and_name() {
        let j =
            r#"[{"sessionId":"263946b5-9bd7","kind":"task","state":"running","name":"the thing"}]"#;
        let d = describe_nonpane(&v(&["claude", "--session-id", "263946b5-9bd7"]), j);
        assert_eq!(d, "task running \"the thing\" [263946b5]");
    }

    /// `status` is the older field name, and one of the two is what a given
    /// version emits.
    #[test]
    fn status_stands_in_for_state() {
        let j = r#"[{"sessionId":"aaa11111","kind":"agent","status":"idle"}]"#;
        let d = describe_nonpane(&v(&["claude", "--session-id", "aaa11111"]), j);
        assert_eq!(d, "agent idle [aaa11111]");
    }

    /// A fork names both itself and its parent, because that is the pair you need
    /// to work out which one is the stale one.
    #[test]
    fn a_fork_names_its_parent_too() {
        let d = describe_nonpane(
            &v(&[
                "claude",
                "--session-id",
                "child111",
                "--fork-session",
                "--resume",
                "/p/parent22.jsonl",
            ]),
            "[]",
        );
        assert_eq!(d, "? ? fork [child111] of [parent22]");
    }
}

#[cfg(test)]
mod plan_tests {
    use super::*;

    /// A machine with one stale pane, one current one, and whatever else the test
    /// asks for. The `Env` trait exists for this: the live differential can only
    /// reach "nothing to restart" while every session is on the installed
    /// version, so the branch that actually acts needs a fixture.
    struct Fake {
        /// pid -> version
        vers: HashMap<i32, String>,
        /// pane -> screen
        screens: HashMap<String, String>,
        /// pane -> resolved transcript, or the refusal
        resolved: HashMap<String, Result<String, String>>,
        /// pane -> what the same pane shows once it has been zoomed, for a pane
        /// too short to draw a prompt box at the size it sits at
        zoomed: HashMap<String, String>,
        /// how many panes were zoomed to be read, since a zoom is something the
        /// user watching that window sees happen
        zooms: std::cell::Cell<usize>,
        /// pane -> the hook line's state, for the panes that have one
        hooks: HashMap<String, String>,
        /// pane -> the hook line's permission mode
        modes: HashMap<String, String>,
        /// pid -> what the session says it is doing, for the ones that say
        own: HashMap<i32, state::State>,
        /// pid -> the background session it shows: its id, its worker's
        /// version, and the transcript it writes
        away: HashMap<i32, (String, String, Option<String>)>,
        /// every background session running, as the files list them
        bgs: Vec<BgSession>,
        /// pane -> its own process, `#{pane_pid}`, and that process's argv
        pane_procs: HashMap<String, (i32, Vec<String>)>,
        /// pid -> the model its session is on
        models: HashMap<i32, Running>,
        transcript: String,
        now: i64,
    }

    impl Env for Fake {
        fn capture(&self, pane: &str) -> String {
            self.screens.get(pane).cloned().unwrap_or_default()
        }
        fn capture_zoomed(&self, pane: &str) -> Option<String> {
            let bigger = self.zoomed.get(pane).cloned();
            if bigger.is_some() {
                self.zooms.set(self.zooms.get() + 1);
            }
            bigger
        }
        fn hook_state(&self, pane: &str, _pid: i32) -> Option<String> {
            self.hooks.get(pane).cloned()
        }
        fn hook_mode(&self, pane: &str, _pid: i32) -> Option<String> {
            self.modes.get(pane).cloned()
        }
        fn own_state(&self, _pane: &str, pid: i32, _screen: &str) -> Option<state::State> {
            self.own.get(&pid).copied()
        }
        fn elsewhere(&self, _pane: &str, pid: i32) -> Option<Elsewhere> {
            self.away.get(&pid).map(|(id, ver, transcript)| Elsewhere {
                id: id.clone(),
                pid: 1000 + pid,
                version: Some(ver.clone()),
                transcript: transcript.clone(),
            })
        }
        fn background(&self) -> Vec<BgSession> {
            self.bgs.clone()
        }
        fn pane_process(&self, pane: &str) -> Option<(i32, Vec<String>)> {
            self.pane_procs.get(pane).cloned()
        }
        fn version_of_pid(&self, pid: i32) -> Option<String> {
            self.vers.get(&pid).cloned()
        }
        fn cwd_of(&self, _pid: i32) -> Option<String> {
            Some("/w".into())
        }
        fn argv_of(&self, _pid: i32) -> Vec<String> {
            vec!["claude".into()]
        }
        fn resolve(&self, pane: &str, _c: &str, _t: &str, _p: i32) -> Result<String, String> {
            self.resolved
                .get(pane)
                .cloned()
                .unwrap_or_else(|| Err("no candidate".into()))
        }
        fn read_transcript(&self, _path: &str) -> Option<String> {
            Some(self.transcript.clone())
        }
        fn running(&self, _transcript: &str, pid: i32) -> Option<Running> {
            self.models.get(&pid).cloned()
        }
        fn now(&self) -> i64 {
            self.now
        }
    }

    fn fake() -> Fake {
        let mut vers = HashMap::new();
        vers.insert(11, "2.1.100".to_string()); // stale
        vers.insert(22, "2.1.258".to_string()); // current
        let mut screens = HashMap::new();
        // an idle screen with an empty prompt box
        screens.insert("%1".to_string(), "some output\n❯ \n".to_string());
        screens.insert("%2".to_string(), "some output\n❯ \n".to_string());
        let mut resolved = HashMap::new();
        resolved.insert("%1".to_string(), Ok("/t/a.jsonl\tpane map".to_string()));
        Fake {
            vers,
            screens,
            resolved,
            zoomed: HashMap::new(),
            zooms: std::cell::Cell::new(0),
            hooks: HashMap::new(),
            modes: HashMap::new(),
            own: HashMap::new(),
            away: HashMap::new(),
            bgs: Vec::new(),
            pane_procs: HashMap::new(),
            models: HashMap::new(),
            transcript: r#"{"type":"user","timestamp":"2020-01-01T00:00:00Z"}"#.to_string(),
            now: 1788312225,
        }
    }

    fn opts() -> Opts {
        Opts {
            include_busy: false,
            include_current: false,
            only_panes: Vec::new(),
            force_transcript: None,
            self_pane: String::new(),
            switch: None,
        }
    }

    const ROWS: &str = "%1\tw:1.1\t/w\tclaude\t11\tclaude\tproj: the stale one\n\
                        %2\tw:2.1\t/w\tclaude\t22\tclaude\tproj: the current one";

    fn plan_of(e: &Fake, o: &Opts) -> Plan {
        plan(ROWS, "2.1.258", "/l/claude", o, e, "/nowhere", &|| {
            "[]".into()
        })
    }

    #[test]
    fn a_stale_pane_is_planned_and_a_current_one_is_not() {
        let p = plan_of(&fake(), &opts());
        assert_eq!(p.go.len(), 1);
        assert_eq!(p.go[0].pane, "%1");
        assert_eq!(p.go[0].cmd, "command claude --resume /t/a.jsonl");
        assert_eq!(p.go[0].via, "2.1.100 -> 2.1.258, pane map, idle");
        assert!(p.skipped.is_empty());
    }

    fn on(key: &str, effort: Option<&str>) -> Running {
        Running {
            id: format!("claude-{}", key),
            key: key.into(),
            effort: effort.map(str::to_string),
            configured: None,
            replied: Some(key.into()),
        }
    }

    /// An effort set for the session alone, `/effort max`, is not something a
    /// resume brings back, so the restart says it.
    #[test]
    fn a_session_comes_back_at_the_effort_it_is_at() {
        let mut e = fake();
        e.models.insert(11, on("opus-5-6", Some("max")));
        assert_eq!(
            plan_of(&e, &opts()).go[0].cmd,
            "command claude --effort max --resume /t/a.jsonl"
        );
    }

    fn switching(from: &str, to: &str) -> Opts {
        Opts {
            switch: Some(Switch {
                from: model::Spec::parse(from).unwrap(),
                to: model::Spec::parse(to).unwrap(),
            }),
            ..opts()
        }
    }

    /// The model is what picks a session, not its version: the pane already on
    /// the installed one goes, and the outdated one on another model stays.
    #[test]
    fn a_switch_moves_the_sessions_on_its_model() {
        let mut e = fake();
        e.models.insert(11, on("fable-5-2", Some("xhigh")));
        e.models.insert(22, on("opus-5-5", Some("xhigh")));
        e.resolved
            .insert("%2".into(), Ok("/t/b.jsonl\tpane map".into()));
        let p = plan_of(&e, &switching("O5.5/xh", "O5.6/xh"));
        assert_eq!(p.go.len(), 1, "{:?}", p.skipped);
        assert_eq!(p.go[0].pane, "%2");
        assert_eq!(
            p.go[0].cmd,
            "command claude --model claude-opus-5-6 --effort xhigh --resume /t/b.jsonl"
        );
        assert_eq!(
            p.go[0].via,
            "opus-5-5/xhigh -> opus-5-6/xhigh, 2.1.258, pane map, idle"
        );
        assert!(p.skipped.is_empty(), "{:?}", p.skipped);

        // an outdated one comes back on the installed version too, and says so
        let p = plan_of(&e, &switching("F5.2", "O5.6"));
        assert_eq!(
            p.go[0].via,
            "fable-5-2/xhigh -> opus-5-6/xhigh, 2.1.100 -> 2.1.258, pane map, idle"
        );
    }

    /// Everything that keeps a session from being restarted keeps it from being
    /// moved, and only the sessions the switch is about are named.
    #[test]
    fn a_switch_goes_through_the_guards() {
        let mut e = fake();
        e.models.insert(11, on("opus-5-5", Some("xhigh")));
        e.models.insert(22, on("fable-5-2", Some("xhigh")));
        e.resolved
            .insert("%2".into(), Ok("/t/b.jsonl\tpane map".into()));
        e.screens
            .insert("%1".into(), "some output\n❯ half a thought\n".into());
        e.screens
            .insert("%2".into(), "some output\n❯ half a thought\n".into());
        let o = switching("O5.5/xh", "O5.6/xh");
        let p = plan_of(&e, &o);
        assert!(p.go.is_empty());
        assert_eq!(p.skipped.len(), 1, "{:?}", p.skipped);
        assert!(p.skipped[0].contains("unsent text"), "{:?}", p.skipped);

        let mut e = fake();
        e.models.insert(11, on("opus-5-5", Some("xhigh")));
        e.resolved
            .insert("%2".into(), Ok("/t/b.jsonl\tpane map".into()));
        let p = plan_of(
            &e,
            &Opts {
                self_pane: "%1".into(),
                ..o
            },
        );
        assert!(p.go.is_empty());
        assert!(p.skipped[0].contains("this pane"), "{:?}", p.skipped);
        // %2 says nothing of its model, which is a reason and not a guess
        assert!(p.skipped[1].contains("which model"), "{:?}", p.skipped);
    }

    /// The run that waited finds a session the run before it has just restarted,
    /// and is not asked to do it twice.
    #[test]
    fn a_session_restarted_while_the_run_waited_is_left_out() {
        let mut e = fake();
        e.resolved
            .insert("%2".into(), Ok("/t/b.jsonl\tpane map".into()));
        let o = Opts {
            include_current: true,
            ..opts()
        };
        let mut p = plan_of(&e, &o);
        assert_eq!(p.go.len(), 2);
        let said = leave_out(&mut p, &|pid| pid == 22);
        assert_eq!(p.go.len(), 1);
        assert_eq!(p.go[0].pane, "%1");
        assert_eq!(said, ["%2 w:2.1  already restarted by the run before"]);
        assert!(p.skipped.is_empty(), "no failure on its row");
    }

    /// `claude respawn` takes no model, so neither kind of background session
    /// is moved, and each says so rather than being passed over.
    #[test]
    fn a_switch_names_the_background_sessions_it_cannot_move() {
        let mut e = fake();
        e.away.insert(
            11,
            ("aaaa1111".into(), "2.1.258".into(), Some("/t/a".into())),
        );
        e.models.insert(1011, on("opus-5-5", Some("xhigh")));
        e.models.insert(22, on("opus-5-6", Some("xhigh")));
        e.models.insert(77, on("opus-5-5", Some("xhigh")));
        e.resolved
            .insert("%2".into(), Ok("/t/b.jsonl\tpane map".into()));
        e.bgs.push(BgSession {
            id: "bbbb2222".into(),
            pid: 77,
            version: Some("2.1.258".into()),
            name: "in the background".into(),
            state: Some(state::State::Idle),
            transcript: Some("/t/c".into()),
            in_flight: None,
        });
        let p = plan_of(&e, &switching("O5.5/xh", "O5.6/xh"));
        assert!(p.go.is_empty() && p.go_bg.is_empty());
        assert_eq!(p.skipped.len(), 2, "{:?}", p.skipped);
        assert!(p.skipped[0].contains("background session aaaa1111"));
        assert!(p.skipped[1].starts_with("bbbb2222 background"));
        assert!(p.skipped.iter().all(|s| s.contains("takes no model")));

        let all = models(ROWS, &e);
        assert_eq!(
            all.iter().map(|s| s.movable).collect::<Vec<_>>(),
            [false, true, false]
        );
        let list = render_models(&all);
        assert_eq!(list.lines().count(), 3, "{list}");
        assert!(list.contains("%2    w:2.1          opus-5-6/xhigh     proj: the current one"));
        assert!(list.contains("bbbb2222 background"), "{list}");
    }

    /// A session comes back in the mode it is in, not the one it was launched
    /// in: a plain resume starts in the startup default, which put every pane
    /// flipped to auto back in manual. The footer is read first, because a
    /// `shift+tab` at an idle prompt moves nothing else, the hook line included.
    #[test]
    fn a_session_comes_back_in_the_mode_it_is_in() {
        let rule = "────────────────────────────────";
        let mut e = fake();
        e.screens.insert(
            "%1".into(),
            format!("some output\n{rule}\n❯ \n{rule}\n  ⏵⏵ accept edits on (shift+tab to cycle)\n"),
        );
        e.modes.insert("%1".into(), "auto".into()); // its last turn's
        let p = plan_of(&e, &opts());
        assert_eq!(p.go.len(), 1, "{:?}", p.skipped);
        assert_eq!(
            p.go[0].cmd,
            "command claude --permission-mode acceptEdits --resume /t/a.jsonl"
        );

        // a footer that names nothing leaves it to the hook line
        let mut e = fake();
        e.modes.insert("%1".into(), "plan".into());
        let p = plan_of(&e, &opts());
        assert_eq!(
            p.go[0].cmd,
            "command claude --permission-mode plan --resume /t/a.jsonl"
        );

        // and a line that has heard no mode yet leaves the argv as it is
        let mut e = fake();
        e.modes.insert("%1".into(), "-".into());
        assert_eq!(
            plan_of(&e, &opts()).go[0].cmd,
            "command claude --resume /t/a.jsonl"
        );
    }

    /// The rendered plan is the whole user interface of `restart -n`, so its
    /// exact shape is what the bash comparison was made on.
    #[test]
    fn the_rendered_plan_reads_the_way_it_always_did() {
        let out = render(&plan_of(&fake(), &opts()));
        assert_eq!(
            out,
            "claude: 2.1.258 installed at /l/claude\n\n\
             to restart (1):\n\
             \x20 %1    w:1.1          proj: the stale one\n\
             \x20       2.1.100 -> 2.1.258, pane map, idle\n\
             \x20       command claude --resume /t/a.jsonl\n"
        );
    }

    /// Restarting the pane taimux is running in would kill taimux mid-restart.
    #[test]
    fn this_pane_is_never_restarted() {
        let mut o = opts();
        o.self_pane = "%1".into();
        let p = plan_of(&fake(), &o);
        assert!(p.go.is_empty());
        assert!(p.skipped[0].contains("this pane"));
        assert!(p.skipped[0].contains("killing it would kill taimux"));
    }

    #[test]
    fn a_pane_that_is_not_idle_waits_for_include_busy() {
        let mut e = fake();
        // an activity line: mid-turn
        e.screens
            .insert("%1".into(), "Twisting… (35s · ↓ 1.6k tokens)\n❯ \n".into());
        let p = plan_of(&e, &opts());
        assert!(p.go.is_empty());
        assert!(p.skipped[0].contains("rerun when idle, or --include-busy"));

        let mut o = opts();
        o.include_busy = true;
        assert_eq!(plan_of(&e, &o).go.len(), 1);
    }

    /// What the session says outranks a screen and a hook line that both look
    /// idle: a permission granted to a tool that is still running shows neither
    /// a counter nor a fresh line, and restarting it would kill the tool.
    #[test]
    fn a_session_that_says_it_is_busy_is_busy() {
        let mut e = fake();
        e.hooks.insert("%1".into(), "input".into());
        e.own.insert(11, state::State::Run);
        let p = plan_of(&e, &opts());
        assert!(p.go.is_empty());
        assert!(
            p.skipped[0].contains("run: rerun when idle"),
            "{:?}",
            p.skipped
        );
        // and an Esc the hook line never heard of frees it again
        e.hooks.insert("%1".into(), "run".into());
        e.own.insert(11, state::State::Idle);
        assert_eq!(plan_of(&e, &opts()).go.len(), 1);
    }

    /// A pane showing a background session is put back by respawning the
    /// session's worker and attaching the pane to it again. Retyping it would
    /// resume the conversation the pane started on as a second branch, beside
    /// the one agent view goes on running, so the ladder is never asked: the
    /// job id is all either command takes.
    #[test]
    fn a_pane_showing_a_background_session_is_respawned_and_attached_again() {
        let mut e = fake();
        e.own.insert(11, state::State::Idle);
        e.away
            .insert(11, ("2447b564".into(), "2.1.100".into(), None));
        e.resolved.insert("%1".into(), Err("never asked".into()));
        let p = plan_of(&e, &opts());
        assert_eq!(p.go.len(), 1, "{:?}", p.skipped);
        let g = &p.go[0];
        assert_eq!(g.pane, "%1");
        assert_eq!(g.pid, 11, "the pane's own process, the client");
        assert_eq!(g.respawn.as_deref(), Some("2447b564"));
        assert_eq!(g.cmd, "command claude attach 2447b564");
        assert_eq!(
            g.via,
            "2.1.100 -> 2.1.258, background session 2447b564, idle"
        );
        assert!(!p.unresolved);
    }

    /// The version that counts on a pane attached to a background session is
    /// its worker's, either way round: a current client on a stale worker is
    /// behind, and a stale client on a current worker has nothing to gain.
    #[test]
    fn an_attached_pane_is_judged_by_its_workers_version() {
        let mut e = fake();
        e.away
            .insert(22, ("880ae832".into(), "2.1.250".into(), None));
        let p = plan_of(&e, &opts());
        assert_eq!(p.go.len(), 2, "{:?}", p.skipped);
        assert_eq!(
            (p.go[0].pane.as_str(), p.go[0].respawn.as_deref()),
            ("%1", None)
        );
        assert_eq!(
            (p.go[1].pane.as_str(), p.go[1].respawn.as_deref()),
            ("%2", Some("880ae832"))
        );
        assert!(p.go[1].via.starts_with("2.1.250 -> 2.1.258, "));

        let mut e = fake();
        e.away
            .insert(11, ("880ae832".into(), "2.1.258".into(), None));
        let p = plan_of(&e, &opts());
        assert!(p.go.is_empty());
        assert!(
            p.skipped.iter().all(|s| !s.starts_with("%1")),
            "{:?}",
            p.skipped
        );
    }

    /// A respawn ends the worker, so it waits on everything a retype waits on,
    /// read off the session the pane shows: what it says it is doing, the
    /// screen, and its own transcript.
    #[test]
    fn a_background_session_waits_like_any_pane() {
        let bg = |e: &mut Fake| {
            e.away.insert(
                11,
                (
                    "2447b564".into(),
                    "2.1.100".into(),
                    Some("/t/bg.jsonl".into()),
                ),
            );
        };
        let mut busy = opts();
        busy.include_busy = true;

        // a turn in flight in the worker
        let mut e = fake();
        bg(&mut e);
        e.own.insert(11, state::State::Run);
        let p = plan_of(&e, &opts());
        assert!(p.go.is_empty());
        assert!(
            p.skipped[0].contains("2.1.100, run: rerun when idle, or --include-busy"),
            "{:?}",
            p.skipped
        );
        assert_eq!(plan_of(&e, &busy).go.len(), 1);

        // a shell its last turn left running
        let mut e = fake();
        bg(&mut e);
        e.screens.insert(
            "%1".into(),
            "✻ Cogitated for 3s · done 4:55 PM · 1 shell still running\n❯ \n".into(),
        );
        assert!(plan_of(&e, &opts()).skipped[0].contains("work still in flight"));

        // a permission prompt, whatever --include-busy says
        let mut e = fake();
        bg(&mut e);
        e.screens.insert(
            "%1".into(),
            "some output\n\nDo you want to proceed?\n".into(),
        );
        let p = plan_of(&e, &busy);
        assert!(p.go.is_empty());
        assert!(
            p.skipped[0].contains("a dialog is waiting"),
            "{:?}",
            p.skipped
        );

        // a draft in its prompt box, which lives in the worker
        let mut e = fake();
        bg(&mut e);
        e.screens
            .insert("%1".into(), "stuff\n❯ half a thought\n".into());
        assert!(plan_of(&e, &opts()).skipped[0].contains("unsent text in the prompt box"));

        // its transcript written to a moment ago
        let mut e = fake();
        bg(&mut e);
        e.transcript = r#"{"type":"user","timestamp":"2026-09-02T01:23:40Z"}"#.into();
        assert!(plan_of(&e, &opts()).skipped[0].contains("not settled"));
        // …and no transcript to read is no evidence either way
        e.away
            .insert(11, ("2447b564".into(), "2.1.100".into(), None));
        assert_eq!(plan_of(&e, &opts()).go.len(), 1);

        // and never the pane taimux runs in
        let mut e = fake();
        bg(&mut e);
        let mut me = opts();
        me.self_pane = "%1".into();
        assert!(plan_of(&e, &me).skipped[0].contains("this pane"));
    }

    /// Two panes on one background session both go in the plan, carrying the
    /// same session: the respawn takes both clients off it, so both are
    /// attached again, and `restart` respawns it once.
    #[test]
    fn two_panes_on_one_background_session_are_both_attached_again() {
        let mut e = fake();
        e.vers.insert(22, "2.1.100".into());
        e.away
            .insert(11, ("2447b564".into(), "2.1.100".into(), None));
        e.away
            .insert(22, ("2447b564".into(), "2.1.100".into(), None));
        let p = plan_of(&e, &opts());
        assert_eq!(p.go.len(), 2, "{:?}", p.skipped);
        assert!(p
            .go
            .iter()
            .all(|g| g.respawn.as_deref() == Some("2447b564")));
    }

    /// `--transcript` names a conversation to resume in the pane, and the one
    /// thing a respawn never does is resume anything in the pane.
    #[test]
    fn a_given_transcript_does_not_apply_to_a_background_session() {
        let mut e = fake();
        e.away
            .insert(11, ("2447b564".into(), "2.1.100".into(), None));
        let mut o = opts();
        o.only_panes = vec!["%1".into()];
        o.force_transcript = Some("/t/other.jsonl".into());
        let p = plan_of(&e, &o);
        assert!(p.go.is_empty());
        assert!(
            p.skipped[0].contains("--transcript does not apply"),
            "{:?}",
            p.skipped
        );
    }

    /// The id is typed into the pane's shell, so it has to be one that a shell
    /// reads as a single plain word.
    #[test]
    fn an_id_unsafe_to_type_is_refused() {
        let mut e = fake();
        e.away
            .insert(11, ("2447b564; rm -rf ~".into(), "2.1.100".into(), None));
        let p = plan_of(&e, &opts());
        assert!(p.go.is_empty());
        assert!(p.skipped[0].contains("not safe to type"), "{:?}", p.skipped);
        assert!(typable_id("2447b564"));
        assert!(typable_id("58b11e6b-39fd-484a-aa0f-44e86a8eb6d1"));
        assert!(!typable_id(""));
        assert!(!typable_id("a b"));
        assert!(!typable_id("$(x)"));
    }

    /// An idle background session behind the installed version, no pane
    /// showing it, its record clean.
    fn bg_session() -> BgSession {
        BgSession {
            id: "f3836aef".into(),
            pid: 500,
            version: Some("2.1.100".into()),
            name: "jumpmux: stage".into(),
            state: Some(state::State::Idle),
            transcript: Some("/t/bg.jsonl".into()),
            in_flight: Some(taimux_core::status::InFlight {
                tasks: 0,
                queued: 0,
            }),
        }
    }

    /// One no pane shows has nothing to type into, so a respawn is all of it,
    /// and only a whole plan looks for one: `--pane` names panes.
    #[test]
    fn a_background_session_no_pane_shows_is_respawned() {
        let mut e = fake();
        let mut current = bg_session();
        current.id = "aaaaaaaa".into();
        current.pid = 501;
        current.version = Some("2.1.258".into());
        e.bgs = vec![bg_session(), current];
        let p = plan_of(&e, &opts());
        assert_eq!(p.go.len(), 1, "the stale pane, as before");
        assert_eq!(p.go_bg.len(), 1, "{:?}", p.skipped);
        assert_eq!((p.go_bg[0].id.as_str(), p.go_bg[0].pid), ("f3836aef", 500));
        assert_eq!(p.go_bg[0].via, "2.1.100 -> 2.1.258, no pane, idle");
        let out = render(&p);
        assert!(out.contains("to restart (2):\n"), "{out}");
        assert!(
            out.ends_with(
                "\x20 f3836aef background     jumpmux: stage\n\
                 \x20       2.1.100 -> 2.1.258, no pane, idle\n\
                 \x20       claude respawn f3836aef\n"
            ),
            "{out}"
        );

        let mut o = opts();
        o.only_panes = vec!["%1".into()];
        assert!(plan_of(&e, &o).go_bg.is_empty());
    }

    /// A worker some pane shows is that pane's to put back, attach and all.
    #[test]
    fn a_background_session_a_pane_shows_is_left_to_the_pane() {
        let mut e = fake();
        e.away
            .insert(11, ("f3836aef".into(), "2.1.100".into(), None));
        let mut b = bg_session();
        b.pid = 1011; // the Fake's worker for pid 11
        e.bgs = vec![b];
        let p = plan_of(&e, &opts());
        assert!(p.go_bg.is_empty(), "planned twice");
        assert_eq!(p.go[0].respawn.as_deref(), Some("f3836aef"));
    }

    /// The guards a pane gets, read off what there is in place of a screen.
    #[test]
    fn a_background_session_no_pane_shows_waits_like_any_pane() {
        let mut busy = opts();
        busy.include_busy = true;
        let with = |f: &dyn Fn(&mut BgSession)| {
            let mut e = fake();
            let mut b = bg_session();
            f(&mut b);
            e.bgs = vec![b];
            e
        };
        let refused = |e: &Fake, o: &Opts, why: &str| {
            let p = plan_of(e, o);
            assert!(p.go_bg.is_empty(), "planned despite {why}");
            assert!(
                p.skipped
                    .iter()
                    .any(|s| s.starts_with("f3836aef background  2.1.100, ") && s.contains(why)),
                "{why}: {:?}",
                p.skipped
            );
        };

        // waiting on an answer, whatever --include-busy says
        let e = with(&|b| b.state = Some(state::State::Input));
        refused(&e, &busy, "waiting for an answer: claude attach f3836aef");
        // a turn in flight
        let e = with(&|b| b.state = Some(state::State::Run));
        refused(&e, &opts(), "run: rerun when idle, or --include-busy");
        assert_eq!(plan_of(&e, &busy).go_bg.len(), 1);
        // saying nothing at all
        let e = with(&|b| b.state = None);
        refused(&e, &busy, "says nothing of what it is doing");
        // a reply saved for its next start, which the respawn would send
        let e = with(&|b| {
            b.in_flight = Some(taimux_core::status::InFlight {
                tasks: 0,
                queued: 1,
            })
        });
        refused(&e, &busy, "a reply is saved for its next start");
        // a shell its last turn left running
        let e = with(&|b| {
            b.in_flight = Some(taimux_core::status::InFlight {
                tasks: 1,
                queued: 0,
            })
        });
        refused(&e, &opts(), "work still in flight");
        assert_eq!(plan_of(&e, &busy).go_bg.len(), 1);
        // a record that says nothing of it is not taken to mean none
        let e = with(&|b| b.in_flight = None);
        refused(&e, &opts(), "says nothing of work in flight");
        assert_eq!(plan_of(&e, &busy).go_bg.len(), 1);
        // its transcript written to a moment ago
        let mut e = with(&|_| {});
        e.transcript = r#"{"type":"user","timestamp":"2026-09-02T01:23:40Z"}"#.into();
        refused(&e, &opts(), "not settled");
        // an id that is not one
        let e = with(&|b| b.id = "f38; x".into());
        assert!(plan_of(&e, &busy).go_bg.is_empty());
    }

    /// The plan says both halves, since the respawn is the half that never
    /// touches the pane and would otherwise go unmentioned.
    #[test]
    fn the_rendered_plan_names_the_respawn() {
        let mut e = fake();
        e.away
            .insert(11, ("2447b564".into(), "2.1.100".into(), None));
        assert_eq!(
            render(&plan_of(&e, &opts())),
            "claude: 2.1.258 installed at /l/claude\n\n\
             to restart (1):\n\
             \x20 %1    w:1.1          proj: the stale one\n\
             \x20       2.1.100 -> 2.1.258, background session 2447b564, idle\n\
             \x20       claude respawn 2447b564, then command claude attach 2447b564\n"
        );
    }

    /// Idle at its prompt, and still not restartable without asking: the shells
    /// a finished turn left running are the session's children and die with it.
    #[test]
    fn a_pane_with_work_in_flight_waits_for_include_busy() {
        let mut e = fake();
        e.screens.insert(
            "%1".into(),
            "✻ Cogitated for 1m 3s · done 4:55 PM · 2 shells still running\n❯ \n".into(),
        );
        let p = plan_of(&e, &opts());
        assert!(p.go.is_empty());
        assert!(
            p.skipped[0].contains("work still in flight"),
            "{:?}",
            p.skipped
        );

        // The line alone says so as well, on a screen that shows nothing of it.
        let mut e = fake();
        e.hooks.insert("%1".into(), "bg".into());
        let p = plan_of(&e, &opts());
        assert!(p.go.is_empty());
        assert!(
            p.skipped[0].contains("work still in flight"),
            "{:?}",
            p.skipped
        );

        let mut o = opts();
        o.include_busy = true;
        assert_eq!(plan_of(&e, &o).go.len(), 1);
    }

    /// Even with --include-busy: a half-answered permission prompt is the one
    /// state where the Ctrl-C that starts a restart means something else.
    #[test]
    fn a_dialog_blocks_a_restart_even_with_include_busy() {
        let mut e = fake();
        e.screens
            .insert("%1".into(), "output\n\nDo you want to proceed?\n".into());
        let mut o = opts();
        o.include_busy = true;
        let p = plan_of(&e, &o);
        assert!(p.go.is_empty());
        assert!(p.skipped[0].contains("a dialog is waiting for an answer"));
    }

    #[test]
    fn an_unsent_draft_is_left_alone() {
        let mut e = fake();
        e.screens
            .insert("%1".into(), "output\n❯ half a thought\n".into());
        let p = plan_of(&e, &opts());
        assert!(p.skipped[0].contains("unsent text in the prompt box"));
    }

    /// The pane this whole thing is for: three rows, no box on it, and a session
    /// sitting idle behind that. Read at a size it can be read at, it is an
    /// ordinary restart.
    #[test]
    fn a_pane_too_short_for_its_box_is_read_zoomed() {
        let mut e = fake();
        e.screens.insert(
            "%1".into(),
            "  current: 2.1.100 · latest…\n────────\n".into(),
        );
        e.zoomed.insert("%1".into(), "some output\n❯ \n".into());
        let p = plan_of(&e, &opts());
        assert_eq!(e.zooms.get(), 1);
        assert_eq!(p.go.len(), 1);
        assert_eq!(p.go[0].pane, "%1");
        assert!(p.skipped.is_empty());
    }

    /// And the point of reading it rather than assuming: a draft is invisible at
    /// three rows too, so the zoomed read is the only thing that can find one.
    /// Refused here for what is actually in the box, not for the box being
    /// missing.
    #[test]
    fn a_draft_hidden_by_a_short_pane_still_refuses() {
        let mut e = fake();
        e.screens
            .insert("%1".into(), "  current: 2.1.100…\n".into());
        e.zoomed
            .insert("%1".into(), "output\n❯ half a thought\n".into());
        let p = plan_of(&e, &opts());
        assert_eq!(e.zooms.get(), 1);
        assert!(p.go.is_empty());
        assert!(p.skipped[0].contains("unsent text in the prompt box"));
    }

    /// A dialog is off the bottom of a short pane with the box, so the zoomed
    /// read is what finds that too, and a dialog is refused with or without
    /// `--include-busy`.
    #[test]
    fn a_dialog_hidden_by_a_short_pane_is_found_by_the_zoom() {
        let mut e = fake();
        e.screens.insert("%1".into(), "  Bash command\n".into());
        e.zoomed.insert(
            "%1".into(),
            "Do you want to proceed?\n❯ 1. Yes\n  2. No\n".into(),
        );
        let mut o = opts();
        o.include_busy = true;
        let p = plan_of(&e, &o);
        assert!(p.go.is_empty());
        assert!(p.skipped[0].contains("a dialog is waiting for an answer"));
    }

    /// A pane already showing its box is never zoomed: the read is already good,
    /// and a zoom is something the person watching that window sees happen.
    #[test]
    fn a_pane_that_shows_its_box_is_not_zoomed() {
        let e = fake();
        let p = plan_of(&e, &opts());
        assert_eq!(e.zooms.get(), 0);
        assert_eq!(p.go.len(), 1);
    }

    /// A transcript touched in the last 45 seconds is left alone whatever the
    /// screen said, because the screen reading is the fragile half.
    #[test]
    fn a_recently_active_transcript_is_left_alone() {
        let mut e = fake();
        e.transcript = r#"{"type":"user","timestamp":"2026-09-02T01:23:45Z"}"#.into();
        e.now = 1788312225 + 10;
        let p = plan_of(&e, &opts());
        assert!(p.skipped[0].contains("active in the last 45s"));
    }

    #[test]
    fn an_unresolved_pane_says_so_and_earns_the_paragraph() {
        let mut e = fake();
        e.resolved
            .insert("%1".into(), Err("3 transcripts share this title".into()));
        let p = plan_of(&e, &opts());
        assert!(p.go.is_empty());
        assert!(p.unresolved);
        assert!(p.skipped[0].contains("unresolved: 3 transcripts share this title"));
        assert!(render(&p).contains("restart it by hand"));
    }

    /// Two panes on one conversation is the same mistake on a restart as on a
    /// restore: the second one to claim it gets skipped rather than resumed.
    #[test]
    fn one_transcript_is_never_resumed_into_two_panes() {
        let mut e = fake();
        e.vers.insert(22, "2.1.100".into()); // make the second one stale too
        e.resolved
            .insert("%2".into(), Ok("/t/a.jsonl\tpane map".into()));
        let p = plan_of(&e, &opts());
        assert_eq!(p.go.len(), 1);
        assert_eq!(p.go[0].pane, "%1");
        assert!(p.skipped[0].contains("resolves to the same transcript as %1"));
    }

    /// A pane `--pane` names is never passed over in silence: already current,
    /// it is skipped with that as its reason, where a whole plan says nothing
    /// about a current pane. The pane it does not name is not considered at all.
    /// A run records each pane it leaves alone with the reason the plan gave,
    /// so the line has to come apart into the two.
    #[test]
    fn a_skipped_line_names_its_pane_and_its_reason() {
        assert_eq!(
            skipped_pane("%3 w:1.1  2.1.100, unresolved: no candidate"),
            Some(("%3", "2.1.100, unresolved: no candidate"))
        );
        assert_eq!(
            skipped_pane("%9  no agent runs in it, or there is no such pane: nothing to restart"),
            Some((
                "%9",
                "no agent runs in it, or there is no such pane: nothing to restart"
            ))
        );
        assert_eq!(
            skipped_pane("pid 42  2.1.100, not a tmux pane: claude -p"),
            None
        );
        assert_eq!(skipped_pane("f3836aef background  2.1.100, waiting"), None);
        assert_eq!(skipped_pane("--pane was given no pane id"), None);
    }

    #[test]
    fn only_panes_narrows_the_plan_without_changing_the_verdicts() {
        let mut o = opts();
        o.only_panes = vec!["%2".into()];
        let p = plan_of(&fake(), &o);
        assert!(p.go.is_empty());
        assert_eq!(
            p.skipped,
            ["%2 w:2.1  2.1.258, already the installed version: --include-current restarts it anyway"]
        );
    }

    /// Every other way a named pane used to drop out of the plan unexplained
    /// now has its line: another agent's pane, and a pane with no agent in it
    /// or no pane at all. A whole plan still says nothing about another
    /// agent's pane, which is not a refusal of anything asked for.
    #[test]
    fn a_named_pane_the_plan_cannot_take_says_why() {
        let rows = format!("{}\n%5\tw:5.1\t/w\tcodex\t55\tcodex\tproj: codex", ROWS);
        let run = |o: &Opts| {
            plan(
                &rows,
                "2.1.258",
                "/l/claude",
                o,
                &fake(),
                "/nowhere",
                &|| "[]".into(),
            )
        };

        let mut o = opts();
        o.only_panes = vec!["%5".into()];
        assert_eq!(
            run(&o).skipped,
            ["%5 w:5.1  runs codex: only claude sessions can be restarted"]
        );

        o.only_panes = vec!["%9".into()];
        assert_eq!(
            run(&o).skipped,
            ["%9  no agent runs in it, or there is no such pane: nothing to restart"]
        );

        o.only_panes = vec![String::new()];
        assert_eq!(run(&o).skipped, ["--pane was given no pane id"]);

        let p = run(&opts());
        assert_eq!(p.go.len(), 1);
        assert!(p.skipped.is_empty(), "{:?}", p.skipped);
    }

    /// --include-current takes a pane already on the installed version too, for a
    /// restart wanted for some other reason, and says in the plan that it is
    /// current rather than pretending to an upgrade.
    #[test]
    fn include_current_also_plans_a_pane_already_on_the_installed_version() {
        let mut e = fake();
        e.resolved
            .insert("%2".into(), Ok("/t/b.jsonl\tpane map".to_string()));
        assert_eq!(plan_of(&e, &opts()).go.len(), 1);

        let mut o = opts();
        o.include_current = true;
        let p = plan_of(&e, &o);
        assert_eq!(p.go.len(), 2, "{:?}", p.skipped);
        assert_eq!(p.go[0].via, "2.1.100 -> 2.1.258, pane map, idle");
        assert_eq!(p.go[1].pane, "%2");
        assert_eq!(p.go[1].cmd, "command claude --resume /t/b.jsonl");
        assert_eq!(p.go[1].via, "2.1.258, already current, pane map, idle");
        assert!(p.skipped.is_empty());
    }

    /// It lifts the version guard and nothing else: a busy current pane, one
    /// with a dialog up and the pane taimux runs in are all still left alone,
    /// each with its reason, and a pane showing a background session goes the
    /// way it would if it were behind, its worker respawned.
    #[test]
    fn include_current_keeps_every_other_guard() {
        let mut o = opts();
        o.include_current = true;

        let mut e = fake();
        e.resolved
            .insert("%2".into(), Ok("/t/b.jsonl\tpane map".to_string()));
        e.screens
            .insert("%2".into(), "Twisting… (35s · ↓ 1.6k tokens)\n❯ \n".into());
        let p = plan_of(&e, &o);
        assert_eq!(p.go.len(), 1);
        assert!(
            p.skipped
                .iter()
                .any(|s| s.starts_with("%2") && s.contains("rerun when idle, or --include-busy")),
            "{:?}",
            p.skipped
        );

        let mut e = fake();
        e.resolved
            .insert("%2".into(), Ok("/t/b.jsonl\tpane map".to_string()));
        e.screens
            .insert("%2".into(), "output\n\nDo you want to proceed?\n".into());
        let mut ob = opts();
        ob.include_current = true;
        ob.include_busy = true; // the dialog check is never skipped
        let p = plan_of(&e, &ob);
        assert!(p.go.iter().all(|g| g.pane != "%2"), "{:?}", p.skipped);
        assert!(
            p.skipped
                .iter()
                .any(|s| s.starts_with("%2") && s.contains("a dialog is waiting for an answer")),
            "{:?}",
            p.skipped
        );

        let mut e = fake();
        e.resolved
            .insert("%2".into(), Ok("/t/b.jsonl\tpane map".to_string()));
        let mut os = opts();
        os.include_current = true;
        os.self_pane = "%2".into();
        let p = plan_of(&e, &os);
        assert_eq!(p.go.len(), 1);
        assert!(
            p.skipped
                .iter()
                .any(|s| s.starts_with("%2") && s.contains("this pane: restart it by hand")),
            "{:?}",
            p.skipped
        );

        let mut e = fake();
        e.away
            .insert(22, ("880ae832".into(), "2.1.258".into(), None));
        assert!(plan_of(&e, &opts()).go.iter().all(|g| g.pane != "%2"));
        let p = plan_of(&e, &o);
        let g =
            p.go.iter()
                .find(|g| g.pane == "%2")
                .unwrap_or_else(|| panic!("%2 not planned: {:?}", p.skipped));
        assert_eq!(g.respawn.as_deref(), Some("880ae832"));
        assert_eq!(g.cmd, "command claude attach 880ae832");
        assert_eq!(
            g.via,
            "2.1.258, already current, background session 880ae832, idle"
        );
    }

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// A pane whose own process is claude has no shell to type the resume
    /// command into: the pane would close the moment claude exits. It is
    /// planned all the same, every other guard applying, and the plan says the
    /// pane is respawned rather than typed into.
    #[test]
    fn a_pane_whose_own_process_is_claude_is_respawned() {
        let mut e = fake();
        e.pane_procs
            .insert("%1".into(), (11, argv(&["claude", "--resume", "x"])));
        let p = plan_of(&e, &opts());
        assert!(p.skipped.is_empty(), "{:?}", p.skipped);
        assert_eq!(p.go.len(), 1);
        let g = &p.go[0];
        assert!(g.no_shell);
        assert_eq!(g.cmd, "command claude --resume /t/a.jsonl");
        assert_eq!(
            g.via,
            "2.1.100 -> 2.1.258, pane map, idle, no shell under claude: the pane is respawned"
        );
        assert!(render(&p).contains("no shell under claude: the pane is respawned"));

        // Guards still apply: an unsent draft keeps it where it is.
        e.screens
            .insert("%1".into(), "some output\n❯ half a thought\n".into());
        let p = plan_of(&e, &opts());
        assert!(p.go.is_empty());
        assert!(p.skipped[0].contains("not settled"), "{:?}", p.skipped);
    }

    /// The same for a shell that was only started to run claude: `sh -c` exits
    /// with its command and takes the pane along. A login or interactive shell
    /// stays, and its pane is typed into as before.
    #[test]
    fn a_pane_run_by_a_command_shell_is_respawned() {
        let mut e = fake();
        e.pane_procs.insert(
            "%1".into(),
            (
                500,
                argv(&["/bin/bash", "-lc", "cd /w && claude --resume x"]),
            ),
        );
        let p = plan_of(&e, &opts());
        assert_eq!(p.go.len(), 1, "{:?}", p.skipped);
        assert!(p.go[0].no_shell);

        for login in [&["-bash"][..], &["/usr/bin/zsh", "-l"][..], &["fish"][..]] {
            let mut e = fake();
            e.pane_procs.insert("%1".into(), (500, argv(login)));
            let p = plan_of(&e, &opts());
            assert_eq!(p.go.len(), 1, "{:?}: {:?}", login, p.skipped);
            assert!(!p.go[0].no_shell, "{:?}", login);
            assert!(!p.go[0].via.contains("respawned"));
        }
    }

    /// A pane opened as `tmux new-window 'claude attach <id>'` runs the client
    /// as its own process, and is respawned onto the session the same way.
    #[test]
    fn a_background_sessions_client_with_no_shell_under_it_is_respawned() {
        let mut e = fake();
        e.away
            .insert(11, ("2447b564".into(), "2.1.100".into(), None));
        e.pane_procs
            .insert("%1".into(), (11, argv(&["claude", "attach", "2447b564"])));
        let p = plan_of(&e, &opts());
        assert_eq!(p.go.len(), 1, "{:?}", p.skipped);
        let g = &p.go[0];
        assert!(g.no_shell);
        assert_eq!(g.respawn.as_deref(), Some("2447b564"));
        assert_eq!(
            g.via,
            "2.1.100 -> 2.1.258, background session 2447b564, idle, no shell under claude: the pane is respawned"
        );
    }

    #[test]
    fn command_shells_are_told_from_shells_that_stay() {
        assert_eq!(
            command_shell(&argv(&["sh", "-c", "claude"])),
            Some("sh".into())
        );
        assert_eq!(
            command_shell(&argv(&["/bin/bash", "-ic", "x"])),
            Some("bash".into())
        );
        assert_eq!(
            command_shell(&argv(&["-zsh", "-c", "x"])),
            Some("zsh".into())
        );
        assert_eq!(command_shell(&argv(&["-bash"])), None);
        assert_eq!(command_shell(&argv(&["bash", "--rcfile", "x"])), None);
        assert_eq!(command_shell(&argv(&["bash", "--", "-c"])), None);
        assert_eq!(command_shell(&argv(&["python3", "-c", "x"])), None);
        assert_eq!(command_shell(&[]), None);
    }

    /// tmux 3.7b answers `display-message -t` on a pane that has gone with an
    /// empty expansion and a success: only the id coming back says the pane is
    /// still there.
    #[test]
    fn a_pane_is_dead_or_alive_only_when_its_id_comes_back() {
        assert_eq!(pane_dead_of("%1", "%1 0"), Some(false));
        assert_eq!(pane_dead_of("%1", "%1 1\n"), Some(true));
        assert_eq!(pane_dead_of("%1", " "), None);
        assert_eq!(pane_dead_of("%1", ""), None);
        assert_eq!(pane_dead_of("%1", "%12 1"), None);
    }

    /// A tmux and a /proc to drive `restart_pane_with` against: the session dies
    /// after `polls` looks, and the pane is then in `after` (None: gone).
    struct FakeDriver {
        polls: std::cell::Cell<usize>,
        after: Option<bool>,
        typing_works: bool,
        sent: std::cell::RefCell<Vec<String>>,
        /// the pane's own remain-on-exit, `None` when tmux would not say
        remain: std::cell::RefCell<Option<String>>,
        /// every remain-on-exit set or unset, in order
        remains: std::cell::RefCell<Vec<Option<String>>>,
        /// whether setting remain-on-exit works
        keeping_works: bool,
        respawn_works: bool,
        /// every respawn-pane: (cwd, cmd)
        respawned: std::cell::RefCell<Vec<(String, String)>>,
        terminated: std::cell::Cell<bool>,
        /// the pane still has the session the plan was made for
        planned_for: bool,
    }

    impl Driver for FakeDriver {
        fn send_keys(&self, _pane: &str, keys: &[&str]) -> bool {
            self.sent.borrow_mut().push(keys.join(" "));
            self.after == Some(false) && self.typing_works
        }
        fn is_claude(&self, _pid: i32) -> bool {
            self.planned_for
        }
        fn alive(&self, _pid: i32) -> bool {
            let n = self.polls.get();
            if n == 0 {
                return false;
            }
            self.polls.set(n - 1);
            true
        }
        fn pane_dead(&self, _pane: &str) -> Option<bool> {
            self.after
        }
        fn sleep_ms(&self, _ms: u64) {}
        fn remain_on_exit(&self, _pane: &str) -> Option<String> {
            self.remain.borrow().clone()
        }
        fn set_remain_on_exit(&self, _pane: &str, value: Option<&str>) -> bool {
            self.remains.borrow_mut().push(value.map(str::to_string));
            self.keeping_works
        }
        fn respawn_pane(&self, _pane: &str, cwd: &str, cmd: &str) -> bool {
            self.respawned
                .borrow_mut()
                .push((cwd.to_string(), cmd.to_string()));
            self.respawn_works
        }
        fn terminate(&self, _pid: i32) {
            self.terminated.set(true);
            self.polls.set(0);
        }
    }

    fn driver(polls: usize, after: Option<bool>) -> FakeDriver {
        FakeDriver {
            polls: std::cell::Cell::new(polls),
            after,
            typing_works: true,
            sent: std::cell::RefCell::new(Vec::new()),
            remain: std::cell::RefCell::new(Some(String::new())),
            remains: std::cell::RefCell::new(Vec::new()),
            keeping_works: true,
            respawn_works: true,
            planned_for: true,
            respawned: std::cell::RefCell::new(Vec::new()),
            terminated: std::cell::Cell::new(false),
        }
    }

    fn planned(pane: &str, pid: i32, cmd: &str, no_shell: bool) -> Planned {
        Planned {
            pane: pane.into(),
            target: "w:24.1".into(),
            pid,
            cmd: cmd.into(),
            title: "t".into(),
            via: "v".into(),
            respawn: None,
            cwd: "/w/proj".into(),
            transcript: "/t/6ee3107d.jsonl".into(),
            no_shell,
        }
    }

    /// What the pane runs by then is not what the plan was about: not a key goes
    /// to it, and nothing of tmux's is changed for it either.
    #[test]
    fn a_session_gone_since_the_plan_is_not_touched() {
        for no_shell in [false, true] {
            let mut d = driver(0, Some(false));
            d.planned_for = false;
            let g = planned("%1", 11, "command claude --resume /t/a.jsonl", no_shell);
            let o = restart_pane_with(&d, &g);
            assert_eq!(o, Outcome::Replaced);
            assert!(d.sent.borrow().is_empty() && d.remains.borrow().is_empty());
            let (line, lost) = fell_short(&g, &o).unwrap();
            assert!(line.contains("left alone") && !lost);
        }
    }

    #[test]
    fn a_pane_that_stays_gets_the_resume_command() {
        let d = driver(2, Some(false));
        let g = planned("%1", 11, "command claude --resume /t/a.jsonl", false);
        assert_eq!(restart_pane_with(&d, &g), Outcome::Typed);
        assert_eq!(
            d.sent.borrow().last().map(String::as_str),
            Some("command claude --resume /t/a.jsonl Enter")
        );
        assert!(d.remains.borrow().is_empty(), "a shell pane is not kept");
        assert!(d.respawned.borrow().is_empty());
    }

    /// The bug this guards: the pane closed with claude, `send-keys` failed with
    /// `can't find pane`, and the run said `did not exit, left alone` about a
    /// session that was gone. Now the pane is looked at first, nothing is typed,
    /// and the outcome says the session went with its pane.
    #[test]
    fn a_pane_that_closed_with_claude_is_reported_lost_not_left_alone() {
        let d = driver(2, None);
        let g = planned("%152", 22, "command claude --resume /t/b.jsonl", false);
        assert_eq!(restart_pane_with(&d, &g), Outcome::PaneGone { dead: false });
        assert!(d.sent.borrow().iter().all(|k| !k.contains("--resume")));

        let d = driver(2, Some(true));
        assert_eq!(
            restart_pane_with(&d, &planned("%152", 22, "x", false)),
            Outcome::PaneGone { dead: true }
        );
    }

    /// The pane with no shell under claude: kept open before claude is touched,
    /// respawned in claude's directory with the resume command once it is dead,
    /// and its own remain-on-exit put back as it was.
    #[test]
    fn a_pane_with_no_shell_is_kept_respawned_and_put_back() {
        let d = driver(2, Some(true));
        let g = planned("%68", 11, "command claude --resume /t/a.jsonl", true);
        assert_eq!(restart_pane_with(&d, &g), Outcome::Typed);
        assert_eq!(
            *d.respawned.borrow(),
            vec![(
                "/w/proj".to_string(),
                "command claude --resume /t/a.jsonl".to_string()
            )]
        );
        assert_eq!(*d.remains.borrow(), vec![Some("on".to_string()), None]);
        assert!(
            d.sent.borrow().iter().all(|k| !k.contains("--resume")),
            "nothing typed: {:?}",
            d.sent.borrow()
        );

        // A pane that had a remain-on-exit of its own gets that one back.
        let d = driver(0, Some(true));
        *d.remain.borrow_mut() = Some("failed".into());
        restart_pane_with(&d, &g);
        assert_eq!(
            *d.remains.borrow(),
            vec![Some("on".to_string()), Some("failed".to_string())]
        );
    }

    /// A pane that cannot be kept open is not touched at all: no key reaches
    /// claude, so it runs on.
    #[test]
    fn a_pane_with_no_shell_that_cannot_be_kept_is_not_touched() {
        let mut d = driver(2, Some(true));
        d.keeping_works = false;
        let g = planned("%68", 11, "x", true);
        assert_eq!(restart_pane_with(&d, &g), Outcome::NotKept);
        assert!(d.sent.borrow().is_empty());

        let d = driver(2, Some(true));
        *d.remain.borrow_mut() = None;
        assert_eq!(restart_pane_with(&d, &g), Outcome::NotKept);
        assert!(d.sent.borrow().is_empty());
        assert!(d.remains.borrow().is_empty());
    }

    #[test]
    fn a_respawn_tmux_refuses_leaves_the_pane_dead_and_says_how() {
        let mut d = driver(1, Some(true));
        d.respawn_works = false;
        let g = planned("%68", 11, "command claude --resume /t/a b.jsonl", true);
        let o = restart_pane_with(&d, &g);
        assert_eq!(o, Outcome::RespawnFailed);
        assert_eq!(
            d.remains.borrow().last(),
            Some(&None),
            "option still put back"
        );
        assert_eq!(
            fell_short(&g, &o),
            Some((
                "exited, but tmux would not respawn pane %68, which stays dead: \
                 `tmux respawn-pane -t %68 -c /w/proj 'command claude --resume /t/a b.jsonl'` resumes it"
                    .to_string(),
                false
            ))
        );
    }

    /// A `sh -c` that went on to something else once claude exited leaves
    /// neither a shell to type into nor a dead pane to respawn.
    #[test]
    fn a_pane_that_runs_on_after_claude_is_left_with_the_way_back() {
        let d = driver(1, Some(false));
        let g = planned("%68", 11, "x", true);
        let o = restart_pane_with(&d, &g);
        assert_eq!(o, Outcome::PaneRunsOn);
        assert!(d.respawned.borrow().is_empty());
        assert!(d.sent.borrow().iter().all(|k| k.as_str() != "x Enter"));
        assert_eq!(d.remains.borrow().last(), Some(&None));
        assert!(fell_short(&g, &o)
            .unwrap()
            .0
            .contains("went on running something else"));

        let d = driver(1, None);
        assert_eq!(restart_pane_with(&d, &g), Outcome::PaneGone { dead: false });
    }

    /// A background session's client is ended by signal, not keys, and a pane
    /// with no shell under it is respawned onto the session, kept open by the
    /// caller rather than here.
    #[test]
    fn a_background_sessions_client_is_put_back_by_respawn_or_by_typing() {
        let mut g = planned("%68", 11, "command claude attach 2447b564", true);
        g.respawn = Some("2447b564".into());
        let d = driver(1000, Some(true));
        assert_eq!(reattach_with(&d, &g), Outcome::Typed);
        assert!(d.terminated.get());
        assert!(d.remains.borrow().is_empty(), "kept by the caller");
        assert_eq!(d.respawned.borrow().len(), 1);
        assert!(d.sent.borrow().is_empty(), "no key reaches a client");

        g.no_shell = false;
        let d = driver(0, Some(false));
        assert_eq!(reattach_with(&d, &g), Outcome::Typed);
        assert!(!d.terminated.get(), "it exited by itself");
        assert_eq!(
            d.sent.borrow().last().map(String::as_str),
            Some("command claude attach 2447b564 Enter")
        );
    }

    #[test]
    fn a_session_that_never_exits_is_still_running() {
        let d = driver(1000, Some(false));
        let g = planned("%1", 11, "x", false);
        assert_eq!(restart_pane_with(&d, &g), Outcome::StillRunning);
        let sent = d.sent.borrow();
        assert_eq!(
            sent.iter().filter(|k| k.as_str() == "/exit Enter").count(),
            1
        );
        assert!(sent.iter().all(|k| k.as_str() != "x Enter"));
        assert_eq!(
            fell_short(&g, &Outcome::StillRunning),
            Some(("did not exit, left alone".to_string(), false))
        );

        // A pane kept for the restart is put back even when it gave up.
        let d = driver(1000, Some(false));
        let g = planned("%1", 11, "x", true);
        assert_eq!(restart_pane_with(&d, &g), Outcome::StillRunning);
        assert_eq!(*d.remains.borrow(), vec![Some("on".to_string()), None]);
    }

    #[test]
    fn typing_that_fails_in_a_pane_still_there_is_its_own_outcome() {
        let mut d = driver(0, Some(false));
        d.typing_works = false;
        assert_eq!(
            restart_pane_with(&d, &planned("%1", 11, "x", false)),
            Outcome::TypeFailed
        );
    }

    #[test]
    fn a_lost_session_is_named_with_the_way_back_and_counted_apart() {
        let g = planned(
            "%152",
            22,
            "command claude --permission-mode auto --resume /t/6ee3107d.jsonl",
            false,
        );
        assert_eq!(
            lost_line(&g, false),
            "pane %152 closed when claude exited, session 6ee3107d NOT resumed: resume it with \
             `command claude --permission-mode auto --resume /t/6ee3107d.jsonl` in /w/proj"
        );
        assert!(
            lost_line(&g, true).starts_with("pane %152 died when claude exited (remain-on-exit")
        );
        assert_eq!(
            fell_short(&g, &Outcome::PaneGone { dead: false }),
            Some((lost_line(&g, false), true))
        );
        assert_eq!(fell_short(&g, &Outcome::Typed), None);
        assert_eq!(summary(3, 1, 0), "3 restarted, 1 needing a look");
        assert_eq!(
            summary(3, 1, 2),
            "3 restarted, 1 needing a look, 2 LOST (pane closed, session not resumed, see above)"
        );
    }

    #[test]
    fn a_pane_with_no_session_process_is_reported_not_dropped() {
        let rows = "%9\tw:9.9\t/w\tclaude\t0\tclaude\tno pid here";
        let p = plan(rows, "2.1.258", "/l", &opts(), &fake(), "/nowhere", &|| {
            "[]".into()
        });
        assert!(p.go.is_empty());
        assert_eq!(p.skipped.len(), 1);
        assert!(p.skipped[0].contains("no session process was found"));
    }

    #[test]
    fn nothing_to_restart_says_so() {
        let mut e = fake();
        e.vers.insert(11, "2.1.258".into());
        let out = render(&plan_of(&e, &opts()));
        assert!(out.contains("nothing to restart."));
        assert!(!out.contains("to restart ("));
    }

    /// --transcript names the conversation outright, which is the escape hatch
    /// for a pane the ladder refuses.
    #[test]
    fn a_given_transcript_overrides_the_ladder() {
        let mut e = fake();
        e.resolved.insert("%1".into(), Err("no candidate".into()));
        let mut o = opts();
        o.force_transcript = Some("/given.jsonl".into());
        let p = plan_of(&e, &o);
        assert_eq!(p.go.len(), 1);
        assert!(p.go[0].via.contains("--transcript, given"));
        assert!(p.go[0].cmd.contains("--resume /given.jsonl"));
    }
}
