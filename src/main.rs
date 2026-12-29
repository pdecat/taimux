//! The dispatcher: every subcommand taimux answers to.
//!
//! One binary holds the lot: the picker, the pane scan, the screen reading, the
//! transcript index, federation, restart, resurrect and the installer. Nothing
//! at runtime goes through a shell.
//!
//! `serve` is still here and still worth having, because the expensive thing is
//! reading 26 pane screens and a running daemon has them cached. But it is an
//! optimisation, not a dependency: every command computes its own answer when no
//! socket answers, which is the normal case at the far end of an ssh. Getting
//! that backwards broke federation silently once (see `list`).
//!
//! Each subsystem was ported, differentially compared against the bash on live
//! data, and only then deleted. Where deleting would have taken the only
//! definition of a behaviour with it, bash's own output was frozen first:
//! tests/golden/rows.expected is 504 cases of it and cannot be regenerated.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// Rewrite a save file, or say what a rewrite would do.
///
/// Saves run detached with stdout and stderr discarded, so the log beside the
/// save file is the only place this wiring is visible between reboots.
fn resurrect_main(file: &str, dry: bool, verbose: bool) -> i32 {
    let path = std::path::Path::new(file);
    if !path.is_file() {
        return 0;
    }
    if taimux_core::tmux::ask(&["has-session"]).is_none() {
        return 0; // no server, nothing to resolve against
    }
    let log = path
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .join("taimux-resurrect.log");
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let note = |line: &str| {
        use std::io::Write as _;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
        {
            let _ = writeln!(f, "{} {}  {}", taimux_core::log::stamp(), name, line);
        }
    };

    // The save file names a pane by session/window/pane index, print-cmds by pane
    // id, and only tmux joins the two. Both are read while the panes are still
    // live, so the join is of one moment.
    let Some(panes) = taimux_core::tmux::ask_raw(&[
        "list-panes",
        "-a",
        "-F",
        "#{pane_id}\t#{session_name}\t#{window_index}\t#{pane_index}",
    ]) else {
        return 1;
    };
    let look = |id: &str, pid: i32| -> (String, Option<String>) {
        let (state, mode) = taimux_core::panes::look(id, pid);
        (state.as_str().to_string(), mode)
    };
    let records = taimux_core::conv::print_cmds(&taimux_core::panes::agent_rows(), &look);
    let Ok(save) = std::fs::read_to_string(path) else {
        return 1;
    };

    let o = taimux_cli::resurrect::decide(&panes, &records, &save);
    if o.total() == 0 {
        if verbose {
            println!("no claude panes");
        }
        note("no claude panes");
        return 0;
    }

    if dry {
        // A DIFF rather than the whole rewritten file, which is what makes a dry
        // run readable: only field 11 ever changes, so the diff is the change.
        // One fork to `diff` on a debugging path, exactly as bash did it.
        if !o.map.is_empty() {
            let body = taimux_cli::resurrect::rewrite(&o.map, &save);
            let tmp = std::env::temp_dir().join(format!("taimux-rw.{}", std::process::id()));
            if std::fs::write(&tmp, &body).is_ok() {
                let _ = Command::new("diff")
                    .args([
                        "-u",
                        "--label",
                        file,
                        "--label",
                        &format!("{} (rewritten)", file),
                        file,
                        &tmp.to_string_lossy(),
                    ])
                    .status();
                let _ = std::fs::remove_file(&tmp);
            }
        }
        println!("taimux resurrect: {} (dry run)", o.summary());
        for n in &o.notes {
            println!("  {}", n);
        }
        return 0;
    }

    if !o.map.is_empty() {
        // Follow the symlink rather than replacing it: `last` points at the
        // timestamped save, and resurrect reads it through that link.
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let original = std::fs::read_to_string(&target).unwrap_or_default();
        let body = taimux_cli::resurrect::rewrite(&o.map, &original);
        if let Err(why) = taimux_cli::resurrect::commit(&target, &body, &original) {
            note(&why);
            return 1;
        }
    }

    note(&o.summary());
    for n in &o.notes {
        use std::io::Write as _;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
        {
            let _ = writeln!(f, "    {}", n);
        }
    }
    taimux_core::log::trim_log(&log, 600, 400);
    if verbose {
        println!("taimux resurrect: {}", o.summary());
    }
    0
}

/// `taimux handoff`: the picker's ctrl-o without the picker.
///
/// With no `--to` it prints the prompt, which is the only other useful answer
/// and the one a pipeline wants. With `--to <agent>` it opens a window running
/// that agent on it, and `--print` alongside shows the command line instead of
/// running it.
///
/// Where atuin can carry the whole conversation into `--to`, it does, as ctrl-o
/// does, and `--prompt` asks for the prompt anyway. `--fork` is ctrl-o's fork
/// line: a new session of the conversation's own agent, through atuin. atuin
/// writes the new session before it can say how to open it, so on those paths
/// `--print` has already written it: the line it shows is real, not a dry run.
fn handoff_main(a: &[String]) -> i32 {
    let flag = |n: &str| -> Option<String> {
        a.iter()
            .position(|x| x == n)
            .and_then(|i| a.get(i + 1))
            .cloned()
    };
    let Some(id) = a.first().filter(|x| !x.starts_with('-')) else {
        eprintln!("taimux handoff: which conversation? (see `taimux dead-rows`)");
        return 1;
    };
    let (agent, key) = match taimux_cli::act::conversation_of(id) {
        Ok(v) => v,
        Err(why) => {
            eprintln!("taimux handoff: {}", why);
            return 1;
        }
    };
    let turns = flag("--turns")
        .and_then(|v| v.parse().ok())
        .or_else(|| taimux_core::env::var("TAIMUX_HANDOFF_TURNS").and_then(|v| v.parse().ok()))
        .unwrap_or(taimux_core::handoff::DEFAULT_TURNS);
    let print = a.iter().any(|x| x == "--print");

    // An atuin line: printed, or opened where atuin's `cd` will take it.
    let atuin_line = |line: Result<String, String>| -> i32 {
        let line = match line {
            Ok(l) => l,
            Err(why) => {
                eprintln!("taimux handoff: atuin could not do it: {}", why);
                return 1;
            }
        };
        if print {
            println!("{}", line);
            return 0;
        }
        let cwd = taimux_core::agents::meta(&agent, &key).cwd;
        if taimux_core::tmux::open_atuin_line(&cwd, &line) {
            0
        } else {
            eprintln!("taimux handoff: tmux would not open a window");
            1
        }
    };
    let thread =
        || taimux_core::atuin::thread_id(&agent, &key).filter(|_| taimux_core::atuin::enabled());

    if a.iter().any(|x| x == "--fork") {
        let Some(thread) = thread() else {
            eprintln!("taimux handoff: --fork goes through atuin, which has not captured this conversation");
            return 1;
        };
        return atuin_line(taimux_core::atuin::fork_line(&thread));
    }
    let Some(to) = flag("--to") else {
        print!("{}", taimux_core::handoff::build(&agent, &key, turns));
        return 0;
    };
    if !a.iter().any(|x| x == "--prompt") && taimux_core::atuin::can_continue_in(&to) {
        if let Some(thread) = thread() {
            return atuin_line(taimux_core::atuin::continue_line(&thread, &to));
        }
    }

    let prompt = taimux_core::handoff::build(&agent, &key, turns);
    let cmd = match taimux_core::handoff::launch(&to, &prompt) {
        Ok(c) => c,
        Err(why) => {
            eprintln!("taimux handoff: {}", why);
            return 1;
        }
    };
    if print {
        println!("{}", cmd);
        return 0;
    }
    // The same refusal Enter makes, and for the same reason: an agent started in
    // the wrong directory works on a different project, silently.
    let cwd = taimux_core::agents::meta(&agent, &key).cwd;
    if !std::path::Path::new(&cwd).is_dir() {
        eprintln!(
            "taimux handoff: {} is gone, so there is nowhere to start {}",
            if cwd.is_empty() {
                "its directory"
            } else {
                &cwd
            },
            to
        );
        return 1;
    }
    let name = taimux_core::place::window_name(&agent, &key, &cwd);
    if taimux_core::tmux::new_window(None, &name, &cwd, &cmd) {
        0
    } else {
        eprintln!("taimux handoff: tmux would not open a window");
        1
    }
}

/// What `restart` and `model` were asked for: the same run, the same flags.
struct RestartRun {
    o: taimux_cli::restart::Opts,
    /// `-y`: carry the plan out without asking.
    go: bool,
    /// Ask before carrying it out, which `-n` turns off.
    ask: bool,
    /// The arguments that are not flags.
    words: Vec<String>,
}

fn restart_args(a: &[String]) -> Result<RestartRun, String> {
    let mut r = RestartRun {
        o: taimux_cli::restart::Opts {
            include_busy: false,
            include_current: false,
            only_panes: Vec::new(),
            force_transcript: None,
            self_pane: std::env::var("TMUX_PANE").unwrap_or_default(),
            switch: None,
        },
        go: false,
        ask: true,
        words: Vec::new(),
    };
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "-y" | "--yes" => r.go = true,
            "-n" | "--dry-run" => {
                r.go = false;
                r.ask = false;
            }
            "--include-busy" => r.o.include_busy = true,
            "--include-current" => r.o.include_current = true,
            "--pane" => {
                i += 1;
                r.o.only_panes.push(a.get(i).cloned().unwrap_or_default());
            }
            "--transcript" => {
                i += 1;
                r.o.force_transcript = a.get(i).cloned();
            }
            other if other.starts_with('-') => return Err(format!("unknown option {}", other)),
            word => r.words.push(word.to_string()),
        }
        i += 1;
    }
    Ok(r)
}

fn epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// `taimux model`: which model every claude session is on, or, given two,
/// every session on the first restarted onto the second.
fn model_main(a: &[String]) -> i32 {
    use taimux_core::model::{Spec, Switch};
    let mut run = match restart_args(a) {
        Ok(r) => r,
        Err(why) => {
            eprintln!("model: {}", why);
            return 1;
        }
    };
    let (from, to) = match run.words.as_slice() {
        [] if a.is_empty() => {
            let env = taimux_cli::restart::Live {
                versions_dir: taimux_cli::restart::versions_dir(),
            };
            let all = taimux_cli::restart::models(&taimux_core::panes::agent_rows(), &env);
            print!("{}", taimux_cli::restart::render_models(&all));
            return 0;
        }
        [from, to] => (Spec::parse(from), Spec::parse(to)),
        _ => {
            eprintln!(
                "model: from which model to which? as in `taimux model O5.5/xh O5.6/xh`, or none to list them"
            );
            return 1;
        }
    };
    match (from, to) {
        (Ok(from), Ok(to)) => run.o.switch = Some(Switch { from, to }),
        (Err(why), _) | (_, Err(why)) => {
            eprintln!("model: {}", why);
            return 1;
        }
    }
    restart_main(&run)
}

/// Build the plan, print it, and carry it out if asked.
///
/// The confirmation is only offered where there is a terminal to ask on: from
/// cron, a hook or a pipeline nobody is there to answer and blocking would hang
/// the caller, so those stay a dry run.
/// What a restart run prints for a pane it could not bring back, printed as
/// ever and recorded for the pane's row, where the picker shows it: see
/// `restarting::fell_short`.
fn fell_short(pane: &str, line: &str) {
    println!("{}", line);
    taimux_core::restarting::fell_short(pane, line);
}

fn restart_main(run: &RestartRun) -> i32 {
    let RestartRun { o, go, ask, .. } = run;
    let (go, ask) = (*go, *ask);
    let vdir = taimux_cli::restart::versions_dir();
    let launcher = taimux_cli::restart::launcher();
    let newver = match taimux_cli::restart::installed(&launcher, &vdir) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{}", e);
            return 1;
        }
    };
    if let Some(t) = &o.force_transcript {
        if o.only_panes.len() != 1 {
            eprintln!("restart: --transcript needs exactly one --pane");
            return 1;
        }
        if !std::path::Path::new(t).is_file() {
            eprintln!("restart: no such transcript: {}", t);
            return 1;
        }
    }
    let env = taimux_cli::restart::Live {
        versions_dir: vdir.clone(),
    };
    // Bounded, and only asked for when a stale non-pane process needs naming:
    // the CLI takes about three seconds to start.
    let agents = || -> String {
        Command::new("claude")
            .args(["agents", "--json"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_else(|| "[]".to_string())
    };
    // One run at a time, from the plan to the last pane (see
    // `restarting::run_lock`). A run that had to wait plans after the one before
    // it, not from what it saw when it was asked for.
    let asked_at = epoch();
    let my_turn = || {
        taimux_core::lock::Lock::wait(&taimux_core::restarting::run_lock(), &|| {
            println!("another restart run is going on: waiting for it to finish\n");
            let _ = std::io::stdout().flush();
        })
    };
    let planned = |waited: bool| {
        let mut plan = taimux_cli::restart::plan(
            &taimux_core::panes::agent_rows(),
            &newver,
            &launcher,
            o,
            &env,
            &vdir,
            &agents,
        );
        // Moving a session is not done by the restart it just had.
        if waited && o.switch.is_none() {
            let since = &|pid| taimux_core::proc::started_epoch(pid).is_some_and(|t| t >= asked_at);
            for l in taimux_cli::restart::leave_out(&mut plan, since) {
                println!("{}", l);
            }
        }
        plan
    };
    let mut turn = if go { my_turn() } else { None };
    let mut plan = planned(turn.as_ref().is_some_and(|(_, waited)| *waited));
    print!("{}", taimux_cli::restart::render(&plan));
    // A run that leaves a pane alone says why on its row too, not only here: a
    // run fired from the picker is detached, so this output goes to a log
    // nobody is reading when the reason matters. A dry run records nothing.
    if go {
        for (pane, why) in plan
            .skipped
            .iter()
            .filter_map(|l| taimux_cli::restart::skipped_pane(l))
        {
            taimux_core::restarting::fell_short(pane, &format!("left alone: {}", why));
        }
    }
    if plan.go.is_empty() && plan.go_bg.is_empty() {
        return 0;
    }
    if !go {
        if !ask {
            println!("\ndry run. pass -y to restart.");
            return 0;
        }
        // A terminal to ask on, or it stays a dry run.
        let Ok(tty) = std::fs::File::open("/dev/tty") else {
            println!("\ndry run, no terminal to ask on. pass -y to restart.");
            return 0;
        };
        let n = plan.go.len() + plan.go_bg.len();
        print!(
            "\nrestart {} session{}? [Y/n] ",
            n,
            if n == 1 { "" } else { "s" }
        );
        let _ = std::io::stdout().flush();
        let mut ans = String::new();
        if BufReader::new(tty).read_line(&mut ans).is_err()
            || !taimux_cli::restart::confirm_yes(&ans)
        {
            println!("nothing restarted.");
            return 0;
        }
        // Not held while somebody thinks about the answer. What was agreed to is
        // the plan on screen, so one made again can only be shorter.
        turn = my_turn();
        if turn.as_ref().is_some_and(|(_, waited)| *waited) {
            let agreed = std::mem::replace(&mut plan, planned(true));
            plan.go
                .retain(|g| agreed.go.iter().any(|a| a.pane == g.pane));
            plan.go_bg
                .retain(|b| agreed.go_bg.iter().any(|a| a.id == b.id));
            print!("{}", taimux_cli::restart::render(&plan));
        }
    }
    println!();
    let (mut ok, mut bad, mut lost) = (0, 0, 0);
    // Background sessions already respawned by this run, and whether that
    // worked: two panes showing one session both get attached again, but the
    // session is respawned once.
    let mut respawned: HashMap<String, bool> = HashMap::new();
    // A pane with no shell under the `claude attach` client it runs closes the
    // moment that client exits, and the client exits by itself as soon as its
    // session is respawned: possibly while another pane on the same session is
    // the one being handled. So every such pane is kept open from before the
    // first respawn to the end of the run, and a session one of its panes
    // cannot be kept for is not respawned at all.
    let driver = taimux_cli::restart::LiveDriver;
    let mut kept = Vec::new();
    let mut unkept: Vec<String> = Vec::new();
    for g in plan.go.iter().filter(|g| g.no_shell) {
        let Some(job) = &g.respawn else { continue };
        match taimux_cli::restart::Kept::begin(&driver, &g.pane) {
            Some(k) => kept.push(k),
            None => unkept.push(job.clone()),
        }
    }
    for g in &plan.go {
        print!("restarting {} ({}) ... ", g.pane, g.target);
        let _ = std::io::stdout().flush();
        // Until this pass of the loop ends, whichever way it ends, every list
        // shows the pane at the row it has now rather than dropping it while it
        // runs a shell. See `restarting`.
        let _held = taimux_core::restarting::Held::begin(&g.pane);
        // Why the background session this pane shows was not respawned, for a
        // second pane on the same session to say too.
        let mut refusal = String::from("its background session's respawn was refused");
        let outcome = match &g.respawn {
            None => taimux_cli::restart::restart_pane(g),
            Some(job) => {
                if unkept.contains(job) {
                    fell_short(
                        &g.pane,
                        &format!(
                            "a pane on background session {} has no shell under its client and could not be kept open, left alone",
                            job
                        ),
                    );
                    bad += 1;
                    continue;
                }
                // Respawned first and the pane touched after, so a refusal
                // leaves the pane exactly as it was, still showing the session.
                let done = match respawned.get(job) {
                    Some(done) => *done,
                    None => {
                        let r = taimux_cli::restart::respawn(&plan.launcher, job);
                        if let Err(why) = &r {
                            refusal = format!("claude respawn {} refused: {}", job, why);
                        }
                        respawned.insert(job.clone(), r.is_ok());
                        r.is_ok()
                    }
                };
                if !done {
                    fell_short(&g.pane, &format!("{}, left alone", refusal));
                    bad += 1;
                    continue;
                }
                taimux_cli::restart::reattach(g)
            }
        };
        if let Some((line, gone)) = taimux_cli::restart::fell_short(g, &outcome) {
            fell_short(&g.pane, &line);
            if gone {
                lost += 1;
            } else {
                bad += 1;
            }
            continue;
        }
        // Wait for the replacement to come up, and say which version it is: the
        // whole point of the exercise is that it is the installed one.
        let mut newpid = None;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(500));
            let Some(ppid) =
                taimux_core::tmux::ask(&["display-message", "-p", "-t", &g.pane, "#{pane_pid}"])
            else {
                break;
            };
            // The pane's own process first: in a pane with no shell under
            // claude, the respawned claude is the pane's process.
            let ppid: i32 = ppid.trim().parse().unwrap_or(0);
            newpid = std::iter::once(ppid)
                .filter(|p| *p > 0)
                .chain(taimux_core::proc::children_of(ppid))
                .find(|c| {
                    taimux_cli::restart::version_of_pid(*c, &taimux_cli::restart::versions_dir())
                        .is_some()
                });
            if newpid.is_some() {
                break;
            }
        }
        match newpid {
            Some(pid) if g.respawn.is_some() => {
                // What came up in the pane is only the client, on whatever the
                // launcher points at. The version that was the point is the
                // worker's, which is the supervisor's own and can still be
                // behind the installed one, so it is the one reported.
                let mut worker = None;
                for _ in 0..10 {
                    worker =
                        taimux_core::status::of(pid, &|| taimux_core::status::Seen::on(&g.pane))
                            .filter(|o| o.via.elsewhere() && o.pid > 0)
                            .map(|o| o.pid);
                    if worker.is_some() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
                let wver = worker.and_then(|w| {
                    taimux_cli::restart::version_of_pid(w, &taimux_cli::restart::versions_dir())
                });
                match (worker, wver) {
                    (Some(w), Some(v)) if v == plan.newver => {
                        println!(
                            "respawned on {} (worker pid {}), attached (pid {})",
                            v, w, pid
                        );
                        ok += 1;
                    }
                    (Some(w), Some(v)) => {
                        fell_short(
                            &g.pane,
                            &format!(
                                "respawned on {} (worker pid {}), still not {}: the background service has not taken the update yet",
                                v, w, plan.newver
                            ),
                        );
                        bad += 1;
                    }
                    _ => {
                        fell_short(
                            &g.pane,
                            &format!(
                                "attached (pid {}), but its worker could not be found, check the pane",
                                pid
                            ),
                        );
                        bad += 1;
                    }
                }
            }
            Some(pid) => {
                println!(
                    "up on {} (pid {})",
                    taimux_cli::restart::version_of_pid(pid, &taimux_cli::restart::versions_dir())
                        .unwrap_or_default(),
                    pid
                );
                ok += 1;
            }
            None => {
                fell_short(&g.pane, "exited but did not come back, check the pane");
                bad += 1;
            }
        }
    }
    // Their own `remain-on-exit` back as it was, now every one has come back.
    drop(kept);
    // Background sessions no pane shows: the respawn is all there is to do,
    // and the new worker, found by its job id, says which version it came up on.
    for b in &plan.go_bg {
        print!("respawning {} ({}) ... ", b.id, b.name);
        let _ = std::io::stdout().flush();
        if let Err(why) = taimux_cli::restart::respawn(&plan.launcher, &b.id) {
            println!("refused: {}", why);
            bad += 1;
            continue;
        }
        let mut worker = None;
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(500));
            worker = taimux_core::status::background()
                .into_iter()
                .find(|o| o.pid != b.pid && (o.job == b.id || o.session_id.starts_with(&b.id)))
                .map(|o| o.pid);
            if worker.is_some() {
                break;
            }
        }
        let wver = worker.and_then(|w| {
            taimux_cli::restart::version_of_pid(w, &taimux_cli::restart::versions_dir())
        });
        match (worker, wver) {
            (Some(w), Some(v)) if v == plan.newver => {
                println!("respawned on {} (worker pid {})", v, w);
                ok += 1;
            }
            (Some(w), Some(v)) => {
                println!(
                    "respawned on {} (worker pid {}), still not {}: the background service has not taken the update yet",
                    v, w, plan.newver
                );
                bad += 1;
            }
            _ => {
                println!("respawned, but no new worker showed up: claude agents says where it is");
                bad += 1;
            }
        }
    }
    println!("\n{}", taimux_cli::restart::summary(ok, bad, lost));
    if bad == 0 && lost == 0 {
        0
    } else {
        1
    }
}

/// Move the attached client to a row: a local pane, a past conversation, or a
/// session on another host.
fn switch(id: &str) -> i32 {
    let id = id.to_string();
    if id.is_empty() {
        1 // nothing to switch to, and nothing said: same as bash
    } else if id == "dead:!" {
        0 // the "still building" note row: nothing to switch to
    } else if let Some((agent, key)) = taimux_core::index::split_past_id(&id) {
        let cwd = taimux_core::tmux::past_cwd(agent, key);
        match taimux_core::tmux::resume_dead(agent, key, &cwd) {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("taimux: {}", why);
                1
            }
        }
    } else if let Some(job) = taimux_core::detached::split_id(&id) {
        // Before the host check below, which would read `bg` as a host name.
        match taimux_core::tmux::attach_job(job) {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("taimux: {}", why);
                1
            }
        }
    } else if id.starts_with('%') {
        let zoom = taimux_core::env::on("TAIMUX_ZOOM");
        if taimux_core::tmux::switch_local(&id, zoom) {
            0
        } else {
            1
        }
    } else if let Some(host) = taimux_cli::remote::pane_host(&id) {
        let zoom = taimux_core::env::on("TAIMUX_ZOOM");
        // The pane the host was DISCOVERED through is the way back to
        // it, and it is looked up before anything is moved: its absence
        // means it closed since the list was built, and there is now
        // nowhere to land.
        let local = taimux_cli::remote::ssh_tmux_panes(&taimux_cli::remote::tmux_pane_ttys())
            .into_iter()
            .find(|(h, _)| h == host)
            .map(|(_, p)| p)
            .unwrap_or_default();
        match taimux_cli::remote::switch_remote(
            host,
            taimux_cli::remote::pane_local(&id),
            &local,
            zoom,
        ) {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("taimux: {}", why);
                1
            }
        }
    } else {
        eprintln!("taimux: {} is not a pane id", id);
        2
    }
}

/// Run one of our own subcommands in the background, outliving this process.
///
/// `setsid` so it leaves the picker's process group and its session: a popup
/// closing must not take the child with it. Falling back to a plain spawn where
/// there is no `setsid`, which is worse (the child dies with the group) but is
/// still better than not starting it.
///
/// **All three streams**, stdin included. A spawned child inherits the picker's
/// stdin unless told otherwise, and in a popup that is the terminal: the child
/// then holds the pty open after the picker has gone, and a popup that closes to
/// reopen itself at a new size never comes back. Found exactly that way, by the
/// resize test going red the moment the picker gained a child to start.
fn detach(exe: &str, arg: &str) {
    let quiet = |c: &mut Command| -> std::io::Result<std::process::Child> {
        c.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    };
    let _ = quiet(Command::new("setsid").arg(exe).arg(arg))
        .or_else(|_| quiet(Command::new(exe).arg(arg)));
}

/// The picker: resolve the pane it was opened from, fire the indexer behind it,
/// draw, and act on the answer.
///
/// One child for the whole session, which is the whole of what replaced fzf: no
/// reload per keystroke, no preview per cursor move, and no re-exec of anything
/// inside either of those.
fn pick() -> i32 {
    // The pane the picker was opened from, which is the row marked ●. Anything
    // that is not a pane id is treated as no answer at all and tmux is asked
    // directly: display-popup expands no format in the command it runs, so a
    // binding passing #{pane_id} either loses it to the shell (bare, where its
    // `#` opens a comment, which is why the binding `install` writes works) or
    // hands the picker the format ITSELF (quoted). Asking tmux from inside the
    // popup answers with the pane the client is on, which is the one you came
    // from.
    let arg = std::env::args().nth(2).unwrap_or_default();
    let cur = if arg.starts_with('%') && arg[1..].bytes().all(|b| b.is_ascii_digit()) {
        arg
    } else {
        taimux_core::tmux::ask(&["display-message", "-p", "#{pane_id}"]).unwrap_or_default()
    };
    // …and if that pane is a window onto another host, the row you are on is
    // over there, not the ssh pane you are looking through. Resolved once, here,
    // so the ● marker and the opening cursor position agree.
    let panes = taimux_cli::remote::tmux_pane_ttys();
    // Three things about that pane, in ONE ask: what it is running, which is
    // what decides whether it is a window onto another host, and where it is,
    // which is what places the cursor when it turns out not to be an agent
    // session at all and so has no row of its own. They are asked together
    // because they are one fork, in the opening frame, and the second pair is
    // only ever read when the first answer leads nowhere.
    let about = taimux_core::tmux::ask(&[
        "display-message",
        "-p",
        "-t",
        &cur,
        "#{pane_current_command}\t#{pane_current_path}\t#{session_name}:#{window_index}.#{pane_index}",
    ])
    .unwrap_or_default();
    let mut f = about.split('\t');
    let cmd = f.next().unwrap_or_default().to_string();
    let cur_cwd = f.next().unwrap_or_default().to_string();
    let cur_target = f.next().unwrap_or_default().to_string();
    let cur = taimux_cli::remote::resolve_cur(&cur, &panes, cmd.trim());

    // The indexer, detached, so the picker never waits on it: coverage simply
    // arrives on a later refresh. Safe to fire on every open, because a pass
    // rate-limits itself against the same flock it holds.
    let search = taimux_core::env::on("TAIMUX_SEARCH");
    let sessions = taimux_core::env::on("TAIMUX_SESSIONS");
    if search || sessions {
        detach(&self_exe(), "index");
    }

    let home = std::env::var("HOME").unwrap_or_default();
    let exe = self_exe();
    // Started at most once per picker, however many refreshes it runs: the flag
    // is what stops a picker that cannot start one (no `setsid`, a read-only
    // runtime directory) from trying again every second for as long as it is
    // open.
    let started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let daemon_exe = exe.clone();
    let src = taimux_cli::tui::Source {
        fetch: std::sync::Arc::new(move || {
            // A daemon when one is listening, and the same work in process when
            // none is. Asked on every refresh rather than once, so one started
            // (or stopped, or replaced by a newer build) while the picker is
            // open is picked up at the next tick.
            //
            // Only the LOCAL rows: the other hosts are reached over ssh and
            // cached by `all_panes`, and a daemon here knows nothing about them.
            let local = taimux_daemon::protocol::rows().unwrap_or_else(|| {
                // Nobody worth asking, so start one for the ticks after this,
                // the way atuin's client starts its own daemon rather than
                // asking for a service file. It costs nothing to be wrong: the
                // daemon exits by itself after five idle minutes, and a second
                // one racing this finds the socket bound and stands down.
                //
                // This tick still does the work here. The child cannot be up in
                // time for it, and waiting on one would put the picker's first
                // frame behind a process start.
                if taimux_core::env::on("TAIMUX_DAEMON")
                    && !started.swap(true, std::sync::atomic::Ordering::SeqCst)
                {
                    detach(&daemon_exe, "serve");
                }
                let mut p = taimux_core::version::Prober::new();
                let mut c = HashMap::new();
                taimux_core::panes::list_rows(&mut p, &mut c)
            });
            picker_rows(&local)
        }),
        restarting: std::sync::Arc::new(|| taimux_core::restarting::held().into_keys().collect()),
        failed: std::sync::Arc::new(taimux_core::restarting::failures),
        ended: taimux_cli::tui::ended_source(),
        detached: taimux_cli::tui::detached_source(),
        cur: cur.clone(),
        // The LOCAL pane's, even when `cur` has just been resolved to a pane on
        // another host: it is where the person pressing the key is, and it is
        // the only directory this side knows. It is read at all only when the
        // pane has no row, which over ssh means the host did not answer.
        cur_cwd,
        cur_target,
        newver: taimux_core::version::installed_claude(&home).unwrap_or_default(),
        home,
        script: Some(exe.clone()),
        // Only the binding can say this, with `-e TAIMUX_POPUP=1`.
        popup: taimux_core::env::is("TAIMUX_POPUP", "1"),
        state: restored_state(),
    };
    match taimux_cli::tui::run(src) {
        Ok(taimux_cli::tui::Outcome::Chosen(id)) => {
            // The jump goes here rather than through a caller, which is what
            // makes the picker one process: nothing has to read a pane id back
            // out of stdout and act on it.
            switch(&id)
        }
        Ok(taimux_cli::tui::Outcome::Aborted) => 0, // an ordinary abort
        // The terminal grew past this popup. tmux cannot resize one in place, so
        // the picker leaves and asks for a new one at the size the binding would
        // choose now, carrying what it was doing.
        Ok(taimux_cli::tui::Outcome::Resize(state)) => {
            reopen_popup(&exe, &cur, &state);
            0
        }
        Err(e) => {
            eprintln!("taimux: {}", e);
            1
        }
    }
}

/// The state a previous instance handed over, out of the environment its reopen
/// set. Empty for an ordinary open.
///
/// Through the environment rather than argv because the query is arbitrary text:
/// `display-popup -e VAR=value` takes it as one argument and never lets a shell
/// near it, while the command it runs is a string that would have to be quoted
/// by hand.
fn restored_state() -> taimux_cli::tui::State {
    let get = |k: &str| taimux_core::env::var(k).unwrap_or_default();
    taimux_cli::tui::State {
        query: get("TAIMUX_STATE_QUERY"),
        // Leaked into a &'static str, which is what Mode::key hands back and
        // what makes the struct free to build in the picker. One per process.
        mode: Box::leak(get("TAIMUX_STATE_MODE").into_boxed_str()),
        // Absent means an ordinary open, where every list searches what was
        // said; only a reopen of a picker that had one of them off says `0`.
        search: taimux_core::env::var("TAIMUX_STATE_SEARCH").is_none_or(|v| v == "1"),
        search_past: taimux_core::env::var("TAIMUX_STATE_SEARCH_PAST").is_none_or(|v| v == "1"),
        // Absent means an ordinary open, sorted by date unless TAIMUX_BY_DATE=0.
        // A reopen always says, so a ctrl-s from before the resize holds.
        by_date: taimux_core::env::var("TAIMUX_STATE_BY_DATE")
            .map_or_else(taimux_cli::tui::by_date_default, |v| v == "1"),
        // Absent means an ordinary open, only this machine's sessions on it
        // unless TAIMUX_LOCAL=0. A reopen always says, so a ctrl-f holds as
        // ctrl-s does.
        local: taimux_core::env::var("TAIMUX_STATE_LOCAL")
            .map_or_else(taimux_cli::tui::local_default, |v| v == "1"),
        // Absent means an ordinary open, where the preview is on.
        preview: taimux_core::env::var("TAIMUX_STATE_PREVIEW").is_none_or(|v| v == "1"),
        on: get("TAIMUX_STATE_ON"),
        // Only the picker that is resizing knows this, and it is passed to the
        // reopen directly rather than restored into the new one.
        client: String::new(),
    }
}

/// Ask tmux for a new popup at the geometry this client's width earns now.
///
/// Detached, and it waits a moment first: this process IS the popup, so the old
/// one is only gone once we exit, and tmux allows one popup per client. Retried,
/// because the whole cost of getting it wrong is the picker vanishing on a
/// resize.
fn reopen_popup(exe: &str, cur: &str, state: &taimux_cli::tui::State) {
    // The client the PICKER resolved, which is the one whose popup this is. An
    // untargeted `display-message` answers for whichever client tmux considers
    // current, and with a phone and a desktop both attached that is how a
    // reopened popup landed on the wrong one.
    let client = state.client.clone();
    if client.is_empty() {
        return;
    }
    // The state goes through a FILE, not the command line. `run-shell` takes one
    // shell string, and the query is arbitrary text that would have to be quoted
    // into it; a file keeps every character of it away from a shell.
    let path = taimux_core::paths::runtime_dir().join("resize-state");
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(
        &path,
        format!(
            "mode\t{}\nsearch\t{}\nsearch_past\t{}\nby_date\t{}\nlocal\t{}\npreview\t{}\non\t{}\nquery\t{}\n",
            state.mode,
            state.search as u8,
            state.search_past as u8,
            state.by_date as u8,
            state.local as u8,
            state.preview as u8,
            state.on,
            state.query.replace(['\n', '\r'], " "),
        ),
    );
    // `run-shell -b` and not a detached child of our own: tmux runs it itself,
    // after this popup is gone, which is the difference between a reopen that
    // lands and one tmux accepts and then discards. Measured both ways.
    let _ = taimux_core::tmux::run(&[
        "run-shell",
        "-b",
        &format!(
            "'{}' _repopup '{}' '{}'",
            sh_quote(exe),
            sh_quote(client.trim()),
            sh_quote(cur)
        ),
    ]);
}

/// A string as one single-quoted shell word.
///
/// Only ever used on paths and tmux's own ids here: the picker's query never
/// goes near a shell, it rides in the state file.
fn sh_quote(s: &str) -> String {
    s.replace('\'', "'\\''")
}

/// How many fields `list` was asked for: the ninth with `taimux list --since`,
/// the tenth with `--background`, the twelfth with `--model`, the thirteenth with
/// `--session`. See `panes::wire`.
fn fields_asked() -> usize {
    let asked = |flag: &str| std::env::args().skip(2).any(|a| a == flag);
    taimux_core::panes::wire_fields(
        asked("--since"),
        asked("--background"),
        asked("--model"),
        asked("--session"),
    )
}

/// `list` as asked: the agent rows alone, or with `--panes` every pane on this
/// server, the ones running no agent in state `pane`, which only the every-pane
/// list shows.
///
/// Opt-in for the same reason the ninth and tenth fields are: a picker that
/// predates that list would show those rows in every other list, as sessions in
/// a state it has never heard of. Only one that asks gets them.
fn list_asked(rows: String) -> String {
    let rows = if std::env::args().skip(2).any(|a| a == "--panes") {
        taimux_core::panes::with_panes(&rows, &taimux_core::panes::listing())
    } else {
        rows
    };
    taimux_core::panes::wire(&rows, fields_asked())
}

/// The picker's rows: every pane on this server, agent or not, then every
/// discovered host's.
///
/// One `list-panes` serves both halves. It is the one the host discovery always
/// asked for, now with the fields a plain pane's row needs, so the every-pane
/// list costs the picker no fork it was not already making.
fn picker_rows(local: &str) -> String {
    let listed = taimux_core::panes::listing();
    let ttys: Vec<(String, String)> = listed
        .iter()
        .map(|p| (p.id.clone(), p.tty.clone()))
        .collect();
    taimux_cli::remote::all_panes(&taimux_core::panes::with_panes(local, &listed), &ttys)
}

/// The other half of a resize: open the new popup once the old one is gone.
///
/// Its own entry point because it has to outlive the picker that asked for it,
/// and tmux is what runs it (see `reopen_popup`).
fn repopup(client: &str, cur: &str) -> i32 {
    // Read once and removed: a stale state file would otherwise restore an old
    // query onto the next ordinary open.
    let path = taimux_core::paths::runtime_dir().join("resize-state");
    let saved = std::fs::read_to_string(&path).unwrap_or_default();
    let _ = std::fs::remove_file(&path);
    let field = |k: &str| -> String {
        saved
            .lines()
            .find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('\t')))
            .unwrap_or("")
            .to_string()
    };

    let width: usize =
        taimux_core::tmux::ask(&["display-message", "-c", client, "-p", "#{client_width}"])
            .and_then(|w| w.trim().parse().ok())
            .unwrap_or(0);
    if width == 0 {
        return 1; // the client went away with the resize; nothing to reopen onto
    }
    let (pw, ph) = taimux_cli::install::popup_geometry(width);
    let exe = self_exe();
    // Long enough for the popup we came out of to be gone. tmux allows one per
    // client, and a request that arrives while the old one is still closing is
    // accepted and then dropped, with tmux reporting success either way.
    std::thread::sleep(Duration::from_millis(250));
    for _ in 0..6 {
        let ok = taimux_core::tmux::command()
            .args([
                "display-popup",
                "-c",
                client,
                "-w",
                &format!("{}%", pw),
                "-h",
                &format!("{}%", ph),
                "-E",
                "-e",
                "TAIMUX_POPUP=1",
                "-e",
                &format!("TAIMUX_STATE_QUERY={}", field("query")),
                "-e",
                &format!("TAIMUX_STATE_MODE={}", field("mode")),
                "-e",
                &format!("TAIMUX_STATE_SEARCH={}", field("search")),
                "-e",
                &format!("TAIMUX_STATE_SEARCH_PAST={}", field("search_past")),
                "-e",
                &format!("TAIMUX_STATE_BY_DATE={}", field("by_date")),
                "-e",
                &format!("TAIMUX_STATE_LOCAL={}", field("local")),
                "-e",
                &format!("TAIMUX_STATE_PREVIEW={}", field("preview")),
                "-e",
                &format!("TAIMUX_STATE_ON={}", field("on")),
                &format!("'{}' pick {}", sh_quote(&exe), cur),
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return 0;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    // Never silent: the picker closed itself expecting to come back, and if it
    // did not, this log line is the only place that says why.
    taimux_cli::act::note("resize: could not reopen the picker's popup");
    1
}

/// `taimux state <pane>`: why a pane reads the way it does.
fn state_report(id: &str) -> i32 {
    use taimux_core::{conv, hook, state, turn};
    let rows = taimux_core::panes::agent_rows();
    let Some(row) = rows.lines().find(|l| l.split('\t').next() == Some(id)) else {
        eprintln!("taimux: {} is not an agent pane on this server", id);
        return 1;
    };
    let f: Vec<&str> = row.split('\t').collect();
    let (agent, pid) = (f[3], f[4].parse::<i32>().unwrap_or(0));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let ago = |at: i64| {
        let secs = (now - at) / 1000;
        if secs < 60 {
            format!("{}s ago", secs.max(0))
        } else {
            format!("{} ago", taimux_core::index::age(at / 1000, now / 1000))
        }
    };
    println!("pane        {}, {} pid {}", id, agent, pid);
    // What the row's ✗ is about, in the run's own words.
    if let Some((why, since)) = taimux_core::restarting::failures().get(id) {
        println!(
            "restart     fell short {}: {}",
            ago(now - since.as_millis() as i64),
            why
        );
    }
    let screen = taimux_core::tmux::capture(id).unwrap_or_default();
    // First, since it is the answer wherever there is one: `state::reading`.
    let own = taimux_core::status::of(pid, &|| taimux_core::status::Seen::with(id, screen.clone()));
    match &own {
        Some(o) => println!(
            "claude says {}{}, {}, conversation {}, from {}",
            o.status,
            if o.waiting_for.is_empty() {
                String::new()
            } else {
                format!(" (for {})", o.waiting_for)
            },
            if o.at > 0 {
                format!("since {}", ago(o.at))
            } else {
                "since an unknown time".to_string()
            },
            o.session_id.get(..8).unwrap_or(&o.session_id),
            o.via.describe()
        ),
        None if agent == "claude" => println!(
            "claude says nothing: no status file for this process{}",
            if taimux_core::env::on("TAIMUX_CLAUDE_STATUS") {
                ""
            } else {
                " (TAIMUX_CLAUDE_STATUS=0)"
            }
        ),
        None => {}
    }
    // A session another process runs is on THAT process's version, and so is
    // its row, whatever this pane's own process runs.
    if let Some(o) = own.as_ref().filter(|o| o.via.elsewhere()) {
        let argv = conv::argv_of(o.pid).join(" ");
        let ver = taimux_core::panes::running(o.pid, agent, &argv, &mut Default::default());
        println!(
            "version     {}, of pid {} running background session {}, not this pane's process",
            ver.as_deref().unwrap_or("unknown"),
            o.pid,
            if o.job.is_empty() {
                o.session_id.get(..8).unwrap_or(&o.session_id)
            } else {
                &o.job
            }
        );
    }
    let raw = hook::hook_entry(id, pid);
    match &raw {
        Some(e) => println!(
            "hook line   {} (mode {}), written {}",
            e.state,
            e.mode,
            ago(e.at)
        ),
        None => println!("hook line   none written by this process"),
    }
    let cwd = std::fs::read_link(format!("/proc/{}/cwd", pid))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut ended = None;
    match conv::resolve_from_pane(id, &cwd, pid) {
        Some(r) => match turn::last_event_in(&r.transcript) {
            Some((ev, at)) => {
                ended = (ev == turn::Event::Over).then_some(at);
                println!(
                    "transcript  {:?} {}, {}",
                    ev,
                    ago(at),
                    r.transcript.display()
                );
            }
            None => println!(
                "transcript  no turn opened or closed in its last {} MB, {}",
                turn::REACH / (1024 * 1024),
                r.transcript.display()
            ),
        },
        None => println!("transcript  not found for this pane"),
    }
    let current = hook::current(id, pid);
    if let (Some(r), Some(c)) = (&raw, &current) {
        if r.state != c.state {
            println!(
                "corrected   {} (the transcript is newer than the line)",
                c.state
            );
        }
    }
    // What ctrl-s sorts the live lists on, so an order that looks wrong can be
    // read off here the way a state that looks wrong can.
    match taimux_core::panes::last_said(own.as_ref(), current.as_ref()) {
        // The transcript line above it names a later moment, so say why.
        Some(t) if ended.is_some_and(|e| e > t) => println!(
            "last said   {}, a scheduled run since then not counting",
            ago(t)
        ),
        Some(t) => println!("last said   {}", ago(t)),
        None => println!("last said   not known: no hook line, and no turn in the transcript"),
    }
    let lines: Vec<&str> = screen.lines().collect();
    println!(
        "screen      {}: {}, {}",
        state::classify(&screen).as_str(),
        if state::live_box(&lines).is_some() {
            "prompt box shown"
        } else {
            "no prompt box shown"
        },
        match state::turn_marker(&screen) {
            Some(t) => format!("turn line {:?}", t),
            None => "no turn line".to_string(),
        }
    );
    let hook_state = current.as_ref().map(|e| e.state.as_str());
    // The one reading `restart` adds to the list's state, which a row carries in
    // a field of its own for the background stop: said here so a refusal of a
    // pane the list calls idle is not a mystery.
    if state::background(&screen, hook_state) {
        println!("background  work still in flight, so restart leaves it alone");
    }
    println!(
        "reading     {}",
        state::reading(&screen, own.as_ref().and_then(|o| o.state()), hook_state).as_str()
    );
    0
}

/// This binary's own path, which is what a binding and a symlink both point at.
fn self_exe() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "taimux".into())
}

fn main() {
    // Keep mise off the network for every child this spawns.
    //
    // Reaching a tool through a mise shim drags mise's version RESOLUTION into
    // the popup, and a fuzzy pin it has never resolved blocks on api.github.com:
    // that is what left the picker as an empty popup twice, once on broken DNS
    // and once when GitHub was down. The picker itself is this binary now, so the
    // exposure is smaller than it was, but jq and claude can still be shims.
    // MISE_OFFLINE=0 opts back in.
    if std::env::var_os("MISE_OFFLINE").is_none() {
        std::env::set_var("MISE_OFFLINE", "1");
    }
    let arg = std::env::args().nth(1).unwrap_or_else(|| "help".into());
    let rc = match arg.as_str() {
        "serve" => taimux_daemon::protocol::serve()
            .map(|_| 0)
            .unwrap_or_else(|e| {
                eprintln!("taimux: {}", e);
                1
            }),
        // `quit` rides here with the other two because it IS one of them: a word
        // sent to whatever is listening, printing what it answers. It is how a
        // daemon is stopped without going looking for its pid, and it exits 1
        // where there was nothing to stop.
        "panes" | "ping" | "quit" => taimux_daemon::protocol::query(&arg).map(|_| 0).unwrap_or(1),
        // **The wire format another host answers with over ssh**, so it has to
        // work with nothing else running: a host is not required to have a
        // daemon up, and for most of them none ever will be.
        //
        // A daemon is asked FIRST when there is one, because it has the captures
        // cached and the answer is identical either way. Getting this wrong broke
        // federation silently: `list` meaning "ask a daemon" exits 1 where none
        // is listening, so every remote host answered nothing and simply vanished
        // from the list.
        //
        // `list-local` is the same thing with the daemon never asked, which is
        // what the differentials and the golden replay want.
        //
        // Both print the eight fields every taimux reads, `--since` adds the
        // ninth, when each session last said something, and `--background` the
        // tenth, whether a finished turn left work in flight: another host's
        // picker drops a row of any shape it does not know, so a field is only
        // sent to one that asks for it. See `panes::wire`. `--panes` is asked
        // the same way, and adds a row for every pane running no agent: see
        // `list_asked`.
        "list" => {
            let rows = taimux_daemon::protocol::rows().unwrap_or_else(|| {
                let mut p = taimux_core::version::Prober::new();
                let mut c = HashMap::new();
                taimux_core::panes::list_rows(&mut p, &mut c)
            });
            print!("{}", list_asked(rows));
            0
        }
        "list-local" => {
            let mut p = taimux_core::version::Prober::new();
            let mut c = HashMap::new();
            let rows = taimux_core::panes::list_rows(&mut p, &mut c);
            print!("{}", list_asked(rows));
            0
        }
        // No daemon needed: the same scan, run in-process. This is what makes the
        // crate testable against the live machine without a socket, and what the
        // bash suite can diff against.
        "scan" => {
            print!("{}", taimux_core::panes::agent_rows());
            0
        }
        // The turn-boundary hook a session runs about itself. No socket: see
        // hook.rs. Always exits 0, because a hook that fails must never be
        // visible to the session it is reporting on.
        "hook" => taimux_core::hook::run(taimux_core::paths::runtime_dir()),
        // A transcript's prose, for diffing against the bash extractor. The
        // equivalence bar for stage 4 is the same as every other stage: identical
        // bytes out of the same file.
        "extract" => match std::env::args().nth(2) {
            Some(path) => match std::fs::read_to_string(&path) {
                Ok(text) => {
                    print!("{}", taimux_core::transcript::extract(&text));
                    0
                }
                Err(e) => {
                    eprintln!("taimux: {}: {}", path, e);
                    1
                }
            },
            None => {
                let mut buf = String::new();
                let _ = std::io::stdin().read_to_string(&mut buf);
                print!("{}", taimux_core::transcript::extract(&buf));
                0
            }
        },
        // The newest record in a transcript that opened or closed a turn, and
        // when: what the state reading asks of a transcript, for checking that
        // reading against a jq one over the same files.
        "turn" => match std::env::args().nth(2) {
            Some(path) => match taimux_core::turn::last_event_in(std::path::Path::new(&path)) {
                Some((ev, at)) => {
                    println!("{:?}\t{}", ev, at);
                    0
                }
                None => {
                    println!("none");
                    0
                }
            },
            None => {
                eprintln!("usage: taimux turn <transcript>");
                2
            }
        },
        // Every input to one pane's state, and the answer. For the report that a
        // row reads wrong, which was otherwise answered by re-deriving all of it
        // by hand: the hook line and its age, what the transcript says since,
        // what the screen shows, and what those come to.
        "state" => match std::env::args().nth(2) {
            Some(id) => state_report(&id),
            None => {
                eprintln!("usage: taimux state <pane id>");
                2
            }
        },
        // Classify a screen read on stdin. Exists for differential testing: the
        // only way to tell a porting bug from a session that simply changed
        // between two captures is to feed both implementations the same text.
        "classify" => {
            let mut buf = String::new();
            let _ = std::io::stdin().read_to_string(&mut buf);
            println!("{}", taimux_core::state::classify(&buf).as_str());
            0
        }
        // Step 1 of removing fzf: a native list, drawn here, over real rows. It
        // answers whether the alternate screen, bracketed paste and resize behave
        // inside `tmux display-popup -E`; see tui.rs. Rows come from a running
        // daemon when there is one and are scanned here when there is not, so the
        // spike works either way.
        "tui" => {
            let home = std::env::var("HOME").unwrap_or_default();
            // The script, when the picker was launched from it. It is also the
            // row source: this server's panes are ours to scan, but every
            // DISCOVERED host's are not, and the ssh, the discovery and the
            // caching behind those all live in bash. Asking it for the merged
            // list is one fork per refresh and keeps federation in one place.
            let script = taimux_core::env::var("TAIMUX_SELF").filter(|s| !s.is_empty());
            let via = script.clone();
            let src = taimux_cli::tui::Source {
                // Asked again on every refresh, so a daemon that starts (or dies)
                // while the picker is open is picked up at the next tick rather
                // than at the next launch.
                fetch: std::sync::Arc::new(move || {
                    if let Some(s) = &via {
                        if let Ok(o) = Command::new(s).arg("_panes").output() {
                            if o.status.success() {
                                return String::from_utf8_lossy(&o.stdout).into_owned();
                            }
                        }
                    }
                    // Standalone, or the script refused: this server only.
                    taimux_daemon::protocol::rows().unwrap_or_else(|| {
                        let mut p = taimux_core::version::Prober::new();
                        let mut c = HashMap::new();
                        taimux_core::panes::list_rows(&mut p, &mut c)
                    })
                }),
                restarting: std::sync::Arc::new(|| {
                    taimux_core::restarting::held().into_keys().collect()
                }),
                failed: std::sync::Arc::new(taimux_core::restarting::failures),
                ended: taimux_cli::tui::ended_source(),
                detached: taimux_cli::tui::detached_source(),
                cur: std::env::args().nth(2).unwrap_or_default(),
                // Unset here: placing the cursor by where the current pane IS
                // costs a tmux ask, and this entry point is the spike and what
                // the suite drives, neither of which has a pane worth asking
                // about. The picker then opens at the top, as it always did.
                cur_cwd: String::new(),
                cur_target: String::new(),
                // What a session started right now would run, so a pane a
                // self-update has left behind is painted yellow: that is the row
                // ctrl-x acts on.
                newver: taimux_core::version::installed_claude(&home).unwrap_or_default(),
                home,
                // Unset standalone, and the restart keys are then simply not
                // bound: the header only says what is really there.
                script,
                // This entry point is what the tests drive and what a standalone
                // run uses, neither of which is a popup the binding opened.
                popup: false,
                state: Default::default(),
            };
            match taimux_cli::tui::run(src) {
                Ok(taimux_cli::tui::Outcome::Chosen(id)) => {
                    println!("{}", id);
                    0
                }
                Ok(taimux_cli::tui::Outcome::Resize(_)) | Ok(taimux_cli::tui::Outcome::Aborted) => {
                    130
                } // fzf's abort status, and the picker's
                Err(e) => {
                    eprintln!("taimux: {}", e);
                    1
                }
            }
        }
        // One pane's transcript, indexed. The incremental behaviour is the whole
        // reason this is its own entry point: a grown transcript must be read
        // only from where the last pass stopped, a shrunken one is not the same
        // file at all, and a pane moved onto another conversation must be rebuilt
        // rather than appended to. Those are hard to see from a whole pass and
        // easy to assert one file at a time.
        "index-pane" => {
            let a: Vec<String> = std::env::args().skip(2).collect();
            match (a.first(), a.get(1)) {
                (Some(id), Some(tr)) => {
                    taimux_daemon::indexer::index_pane(id, std::path::Path::new(tr));
                    0
                }
                _ => {
                    eprintln!("taimux: index-pane <pane id> <transcript>");
                    1
                }
            }
        }
        // One conversation's own account of itself: cwd, version, title, and
        // whether that title is real or a last prompt standing in for one. Read
        // BACKWARDS and stopped early, which is what makes hundreds of them
        // affordable, so it is worth being able to assert on one file.
        "session-meta" => match std::env::args().nth(2) {
            Some(path) => {
                // The agent is a flag rather than guessed from the path, and it
                // defaults to claude, which is what this entry point was for
                // before there were four others.
                let a: Vec<String> = std::env::args().skip(2).collect();
                let agent = a
                    .iter()
                    .position(|x| x == "--agent")
                    .and_then(|i| a.get(i + 1))
                    .cloned()
                    .unwrap_or_else(|| "claude".into());
                let m = taimux_core::agents::meta(&agent, &path);
                println!("{}\t{}\t{}\t{}", m.cwd, m.version, m.title, m.src);
                0
            }
            None => {
                eprintln!("taimux: session-meta <transcript>");
                1
            }
        },
        // The sessions cache and the prune, on their own, for the same reason.
        // The live map arrives on stdin as `<pane> \t <transcript>` lines, exactly
        // as it did in bash, and for the same reason: resolving which pane is on
        // which conversation is the expensive part of a pass, so it is done ONCE
        // and handed in rather than recomputed here.
        "index-sessions" => {
            let mut buf = String::new();
            let _ = std::io::stdin().read_to_string(&mut buf);
            let live: Vec<(String, PathBuf)> = buf
                .lines()
                .filter_map(|l| l.split_once('\t'))
                .filter(|(_, p)| !p.is_empty())
                .map(|(pane, p)| (pane.to_string(), PathBuf::from(p)))
                .collect();
            // The test harness's entry point: claude's map only, as handed in.
            taimux_daemon::indexer::sessions_scan(&live, &[]);
            0
        }
        "index-dead" => {
            taimux_daemon::indexer::index_dead();
            0
        }
        "index-prune" => {
            taimux_daemon::indexer::prune();
            0
        }
        // Where each conversation last ran, which Enter on its past row goes
        // back to: one line each, `<agent> <key> <session>:<index> <window name>
        // <seen>`. `backfill [DIR]` seeds the conversations that ended before
        // anything recorded them, out of tmux-resurrect's saves, which every
        // host also does by itself once, on its first indexer pass.
        "places" => {
            let a: Vec<String> = std::env::args().skip(2).collect();
            match a.first().map(String::as_str) {
                None => {
                    let mut all: Vec<taimux_core::place::Place> =
                        std::fs::read_dir(taimux_core::place::dir())
                            .into_iter()
                            .flatten()
                            .flatten()
                            .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                            .filter_map(|t| taimux_core::place::Place::parse(&t))
                            .collect();
                    all.sort_by_key(|p| std::cmp::Reverse(p.at));
                    for p in all {
                        println!(
                            "{}\t{}\t{}:{}\t{}{}\t{}",
                            p.agent,
                            p.key,
                            p.session,
                            p.index,
                            p.name,
                            if p.named { "" } else { " (automatic)" },
                            if p.server.is_empty() {
                                "resurrect save".to_string()
                            } else {
                                format!("live {}", p.window)
                            }
                        );
                    }
                    0
                }
                Some("backfill") => match a
                    .get(1)
                    .map(PathBuf::from)
                    .or_else(taimux_core::place::resurrect_dir)
                {
                    None => {
                        eprintln!("taimux places: no tmux-resurrect directory found, name one");
                        1
                    }
                    Some(d) => {
                        let (saves, wrote) = taimux_core::place::backfill(&d);
                        println!(
                            "{} conversation places seeded from {} saves in {}",
                            wrote,
                            saves,
                            d.display()
                        );
                        0
                    }
                },
                Some(other) => {
                    eprintln!("taimux places: unknown argument {}", other);
                    2
                }
            }
        }
        // Rewrite a tmux-resurrect save so each claude pane comes back on the
        // conversation it was having. `-n` diffs instead of writing.
        "resurrect" => {
            let a: Vec<String> = std::env::args().skip(2).collect();
            let (mut dry, mut verbose, mut file) = (false, false, String::new());
            let mut bad = None;
            for x in &a {
                match x.as_str() {
                    "-n" | "--dry-run" => dry = true,
                    "-v" | "--verbose" => verbose = true,
                    o if o.starts_with('-') => bad = Some(o.to_string()),
                    o => file = o.to_string(),
                }
            }
            if let Some(b) = bad {
                eprintln!("resurrect: unknown option {}", b);
                1
            } else {
                if file.is_empty() {
                    file = format!(
                        "{}/.tmux/resurrect/last",
                        std::env::var("HOME").unwrap_or_default()
                    );
                }
                resurrect_main(&file, dry, verbose)
            }
        }
        // The restart plan, and optionally carrying it out. `-n` prints the plan
        // and stops, which is the shape the equivalence bar is measured on: what
        // it decided, and why, for every pane.
        "restart" => {
            let a: Vec<String> = std::env::args().skip(2).collect();
            let run = restart_args(&a).and_then(|r| match r.words.first() {
                Some(w) => Err(format!("unknown option {}", w)),
                None => Ok(r),
            });
            match run {
                Ok(run) => restart_main(&run),
                Err(why) => {
                    eprintln!("restart: {}", why);
                    1
                }
            }
        }
        // Which model each claude session is on, and the same restart with
        // another one on the resume.
        "model" => model_main(&std::env::args().skip(2).collect::<Vec<_>>()),
        // One record per claude pane: whether its conversation could be
        // identified, why, and the command that would put it back. What
        // `resurrect` rewrites a save file from and what `restart` decides from.
        "print-cmds" => {
            // The state is merged the same way the list merges it, so a record
            // reports the screen-and-hook reading (input / run / idle) rather
            // than the title glyph: one busy taxonomy in the tool instead of two
            // that drift apart, which is what the ccrestart absorption was for.
            let look = |id: &str, pid: i32| -> (String, Option<String>) {
                let (state, mode) = taimux_core::panes::look(id, pid);
                (state.as_str().to_string(), mode)
            };
            print!(
                "{}",
                taimux_core::conv::print_cmds(&taimux_core::panes::agent_rows(), &look)
            );
            0
        }
        // The picker's row source: every pane on this server, agent or not, PLUS
        // every discovered host's. Federation lives here now, and the rule that keeps
        // it safe is unchanged: each host is asked about ITSELF, and `list` stays
        // local-only because it is the wire format those hosts answer with.
        "all-panes" => {
            let mut p = taimux_core::version::Prober::new();
            let mut c = HashMap::new();
            let local = taimux_core::panes::list_rows(&mut p, &mut c);
            print!("{}", picker_rows(&local));
            0
        }
        // The pane the picker was opened from, resolved THROUGH an ssh window: if
        // that pane is a window onto another host, the row you are on is over
        // there, not the ssh pane you are looking through.
        "resolve-cur" => {
            let pane = std::env::args().nth(2).unwrap_or_default();
            let cmd = taimux_core::tmux::ask(&[
                "display-message",
                "-p",
                "-t",
                &pane,
                "#{pane_current_command}",
            ])
            .unwrap_or_default();
            println!(
                "{}",
                taimux_cli::remote::resolve_cur(
                    &pane,
                    &taimux_cli::remote::tmux_pane_ttys(),
                    cmd.trim()
                )
            );
            0
        }
        // This host's index, for another host to read. LOCAL panes only, which is
        // the same rule: a host must never answer with another host's rows.
        "index-dump" => {
            print!("{}", taimux_cli::remote::index_dump());
            0
        }
        // A pane rendered for the preview, in the exact bytes the bash version
        // printed: this is also the wire format another host answers with over
        // ssh, so it is not ours alone to change.
        //
        // A REMOTE id is not handled here. capture-pane only works where the pane
        // is, and the ssh, the host resolution and the bound it runs under all
        // still live in the script.
        "preview" => {
            let id = std::env::args().nth(2).unwrap_or_default();
            let q = std::env::args().nth(3).unwrap_or_default();
            if id.is_empty() {
                0
            } else if id.starts_with("dead:") {
                print!("{}", taimux_core::tmux::preview_dead(&id, &q));
                0
            } else if id.starts_with('%') {
                print!("{}", taimux_core::tmux::preview_live(&id, &q));
                0
            } else if let Some(host) = taimux_cli::remote::pane_host(&id) {
                // Another host renders its own pane: capture-pane only works
                // where the pane is. A host that stops answering between the
                // list and the cursor landing on its row says so here rather
                // than leaving the pane blank.
                println!("\x1b[1;35m{}\x1b[0m", host);
                let lid = taimux_cli::remote::pane_local(&id);
                if lid.starts_with('%') {
                    let (rc, out) = taimux_cli::remote::ssh(
                        host,
                        &format!("{} preview {}", taimux_cli::remote::remote_taimux(), lid),
                        taimux_core::env::var("TAIMUX_SSH_TIMEOUT")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(4),
                    );
                    if rc == 0 {
                        print!("{}", out);
                    } else {
                        println!("\x1b[31mno answer from {}\x1b[0m", host);
                    }
                } else {
                    println!(
                        "\x1b[90mnothing to show: this row is about the host, not a session\x1b[0m"
                    );
                }
                0
            } else {
                0
            }
        }
        // Move the attached client to a pane, or reopen an ended conversation.
        // Same restriction: a remote id belongs to the script.
        "switch" => switch(&std::env::args().nth(2).unwrap_or_default()),
        // The transcript a session id names, or nothing when it is ambiguous. A
        // prefix is all `claude attach` asks you to type, so it can be short
        // enough to name two conversations, and resuming the wrong one is what
        // the whole ladder exists to avoid.
        "transcript-by-id" => match std::env::args()
            .nth(2)
            .and_then(|id| taimux_core::conv::transcript_by_id(&id))
        {
            Some(p) => {
                println!("{}", p.display());
                0
            }
            None => 1,
        },
        // Putting taimux on PATH and binding the key, and the plugin entry
        // point's own `bind`, which writes nothing.
        "install" => taimux_cli::install::install(&self_exe()),
        "bind" => taimux_cli::install::bind(&self_exe()),
        "install-hooks" => taimux_cli::install::install_hooks(&self_exe()),
        // The picker: resolve the pane it was opened from, fire the indexer
        // behind it, draw, and act on the answer. One child for the whole
        // session, which is the whole of what replaced fzf.
        "pick" => {
            if std::env::var("TMUX").map(|v| v.is_empty()).unwrap_or(true) {
                eprintln!("Not inside tmux: run this from a tmux client (or use prefix + a).");
                1
            } else {
                pick()
            }
        }
        // The picker's two acting keys. Both own the screen the picker hands
        // over, and both end in a DETACHED restart: a restart waits up to twelve
        // seconds for a session to exit and then polls for it to come back, so
        // run inline it would freeze the popup for half a minute.
        "_restart" => {
            taimux_cli::act::restart_one(&self_exe(), &std::env::args().nth(2).unwrap_or_default());
            0
        }
        "_sweep" => {
            taimux_cli::act::sweep(&self_exe());
            0
        }
        "_models" => {
            taimux_cli::act::switch_models(&self_exe());
            0
        }
        "_handoff" => {
            taimux_cli::act::handoff_one(&std::env::args().nth(2).unwrap_or_default());
            0
        }
        // The handoff without the picker: what ctrl-o builds, for a script, and
        // for seeing what a target would actually be started with.
        //
        //   taimux handoff <row id> --print
        //   taimux handoff <row id> --to codex
        //
        // A row id is `dead:<agent>:<key>` (what `dead-rows` prints) or a local
        // claude pane id.
        "handoff" => handoff_main(&std::env::args().skip(2).collect::<Vec<_>>()),
        // The second half of a resize, run detached by the picker it replaces.
        "_repopup" => {
            let a: Vec<String> = std::env::args().skip(2).collect();
            match (a.first(), a.get(1)) {
                (Some(client), cur) => repopup(client, cur.map(String::as_str).unwrap_or("")),
                _ => {
                    eprintln!("taimux: _repopup <client tty> [pane]");
                    1
                }
            }
        }
        // Which conversation a pane is on, and which rung of the ladder said so.
        // Exists for the differential: the bash side prints the same two fields
        // from $R_TRANSCRIPT and $R_WHY.
        "resolve" => {
            let a: Vec<String> = std::env::args().skip(2).collect();
            let (pane, cwd) = (
                a.first().cloned().unwrap_or_default(),
                a.get(1).cloned().unwrap_or_default(),
            );
            let pid: i32 = a.get(2).and_then(|p| p.parse().ok()).unwrap_or(0);
            match taimux_core::conv::resolve_from_pane(&pane, &cwd, pid) {
                Some(r) => {
                    println!("{}\t{}", r.transcript.display(), r.why);
                    0
                }
                None => 1,
            }
        }
        // One indexer pass: what each live session has said since the last one,
        // plus the cache of every conversation on disk.
        //
        // Safe to run as often as anything likes, which is the point. The lock is
        // a real flock, so a second pass cannot start inside the first one's tail
        // and the kernel releases it if the holder dies; the same file's mtime is
        // the rate limit, so a pass that has just run is skipped. In bash this was
        // a lock DIRECTORY with a steal-it-if-old rule plus a separate stamp file,
        // and the fork bomb defeated the stamp by giving every generation a fresh
        // runtime directory to keep it in.
        //
        // --force runs regardless of the rate limit (still under the lock).
        "index" => {
            let search = taimux_core::env::on("TAIMUX_SEARCH");
            let sessions = taimux_core::env::on("TAIMUX_SESSIONS");
            if !search && !sessions {
                0
            } else {
                let lockfile = taimux_core::index::index_dir().join(".lock");
                match taimux_core::lock::Lock::take(&lockfile) {
                    None => 0, // somebody else is doing it, which is the answer
                    Some(mut lock) => {
                        let ttl = taimux_core::env::var("TAIMUX_SEARCH_TTL")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(5u64);
                        let forced = std::env::args().any(|a| a == "--force");
                        if !forced && lock.age() < ttl {
                            0
                        } else {
                            lock.stamp();
                            // agent_rows, NOT list_rows: the indexer needs the
                            // agent PID to read a pane's argv, and only the
                            // seven-field scan carries it. The eight-field list
                            // has the version in that column, which parses as pid
                            // 0, and the only pane that then failed to resolve was
                            // the one with no pane map to fall back on.
                            taimux_daemon::indexer::pass(
                                &taimux_core::panes::agent_rows(),
                                search,
                                sessions,
                            );
                            // …and every discovered host's index, on its own
                            // longer TTL: what was said in a session does not go
                            // stale on the timescale a pane's state does.
                            if search {
                                taimux_cli::remote::index_remote(
                                    &taimux_cli::remote::tmux_pane_ttys(),
                                );
                            }
                            0
                        }
                    }
                }
            }
        }
        // What each session SAID that matches a query: `<pane> \t <snippet>`, one
        // per line. Its own entry point because the index is written by bash and
        // read here, so that format is a contract between two implementations and
        // wants a test that crosses it.
        "snips" => {
            let q = std::env::args().skip(2).collect::<Vec<_>>().join(" ");
            let mut out: Vec<(String, String)> = taimux_core::index::snippets(
                &taimux_core::index::Query::new(&q),
                taimux_core::index::Scope::All,
            )
            .into_iter()
            .collect();
            out.sort(); // a directory read is in no particular order
            for (pane, snip) in out {
                println!("{}\t{}", pane, snip);
            }
            0
        }
        // What atuin's own search adds to the past list for a query, in the same
        // two columns, best match first: the picker merges these in on a worker
        // thread, and this is the one way to see them without driving it.
        "atuin-search" => {
            let q = std::env::args().skip(2).collect::<Vec<_>>().join(" ");
            for (row, snip) in taimux_core::atuin::search(&q) {
                println!("{}\t{}", row, snip);
            }
            0
        }
        // The background sessions no pane shows, as the picker's stop for them
        // lists them: agent view's active jobs, less the ones this server's
        // panes show, off a scan of its own.
        "detached-rows" => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let mut p = taimux_core::version::Prober::new();
            let mut c = HashMap::new();
            let scan = taimux_core::panes::list_rows(&mut p, &mut c);
            print!(
                "{}",
                taimux_core::detached::rows(
                    &taimux_core::detached::active(),
                    &taimux_core::detached::shown(&scan),
                    now
                )
            );
            0
        }
        // The ended-sessions list, off the sessions cache, in the same eight
        // fields a pane row has. Its own entry point because it is what the bash
        // suite asserts the format against now that `_dead_rows` is gone.
        "dead-rows" => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            print!(
                "{}",
                taimux_core::index::dead_rows(now, &Default::default(), true)
            );
            0
        }
        // The laid-out picker rows, in the exact bytes the awk prints, read from
        // the same TSV the awk reads. This is the whole equivalence bar for step
        // 2: no scan, no tmux, nothing that can differ between two runs, just the
        // layout fed identical input on both sides.
        "rows" => {
            let a: Vec<String> = std::env::args().skip(2).collect();
            let flag = |name: &str| -> Option<String> {
                a.iter()
                    .position(|x| x == name)
                    .and_then(|i| a.get(i + 1))
                    .cloned()
            };
            let pairs = |var: &str| -> HashMap<String, String> {
                taimux_core::env::var(var)
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|l| l.split_once('\t'))
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect()
            };
            let (cur, home, newver, only) = (
                flag("--cur").unwrap_or_default(),
                flag("--home").unwrap_or_default(),
                flag("--newver").unwrap_or_default(),
                flag("--only").unwrap_or_default(),
            );
            let query = taimux_core::env::var("TAIMUX_Q").unwrap_or_default();
            let mut buf = String::new();
            let _ = std::io::stdin().read_to_string(&mut buf);
            let input = taimux_cli::rows::Input {
                cur: &cur,
                width: flag("--width").and_then(|w| w.parse().ok()).unwrap_or(0),
                home: &home,
                newver: &newver,
                only: &only,
                // What the picker's outdated, background and working stops pass,
                // so this entry point can still express every list the picker
                // can draw.
                outdated: a.iter().any(|x| x == "--outdated"),
                background: a.iter().any(|x| x == "--background"),
                with_background: a.iter().any(|x| x == "--with-background"),
                panes: a.iter().any(|x| x == "--panes"),
                local: a.iter().any(|x| x == "--local"),
                // The age column, only for a caller that says what time it is:
                // the golden file predates it.
                now: flag("--now").and_then(|n| n.parse().ok()).unwrap_or(0),
                query: &query,
                snips: pairs("TAIMUX_SNIPS"),
                ptitles: pairs("TAIMUX_PTITLES"),
                // Always empty here. This entry point lays out a TSV handed to it
                // on stdin, with no picker and no restart in flight, and it is
                // what the golden file is diffed against: a marker that only a
                // live picker can produce has no business changing that baseline.
                restarting: Default::default(),
                failed: Default::default(),
            };
            for row in taimux_cli::rows::build(&buf, &input) {
                println!("{}", row.to_ansi());
            }
            0
        }
        // The full list, in-process, no daemon: what the bash suite diffs against.
        "scan-list" => {
            let mut p = taimux_core::version::Prober::new();
            let mut c = HashMap::new();
            print!("{}", taimux_core::panes::list_rows(&mut p, &mut c));
            0
        }
        // Load-bearing, not decoration: the installer reads it to decide whether
        // the release it just looked up is already the one on disk, so a
        // `chezmoi apply` on a host that is current downloads nothing. It comes
        // from Cargo.toml, which release-please bumps, so the tag, the crate and
        // this string cannot drift apart.
        "version" | "--version" | "-V" => {
            println!("taimux {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "help" | "--help" | "-h" => {
            print!("{}", help());
            0
        }
        _ => {
            eprintln!("taimux: no such command: {}\n", arg);
            eprint!("{}", help());
            1
        }
    };
    std::process::exit(rc);
}

/// What the tool answers `help` with. One place, because the command list is
/// long enough now that two copies would drift.
fn help() -> String {
    format!(
        "taimux {}, a picker for live AI coding-agent sessions\n\
         \n\
         pick            the picker (what prefix+a and F1 run)\n\
         switch <id>     jump to a pane id, local or <host>:<pane>\n\
         list [--panes]  the agent sessions here, tab-separated, or every pane\n\
         preview <id>    what a session's pane, or transcript, is showing\n\
         handoff <id>    carry a conversation into a different agent\n\
         \n\
         print-cmds      which conversation each claude pane is on\n\
         restart [-n]    restart idle claude panes on their own conversation\n\
         \x20               --include-current: also panes already on the installed version\n\
         model           which model and effort each claude session is on\n\
         \x20               FROM TO: move every session on one to the other, as in\n\
         \x20               O5.5/xh O5.6/xh, with restart's plan and flags\n\
         resurrect       rewrite a tmux-resurrect save to resume conversations\n\
         \n\
         index [--force] one indexing pass: transcripts, sessions, past rows\n\
         places          where each conversation last ran, which Enter goes back to\n\
         \x20               backfill [DIR]: seed them from tmux-resurrect's saves\n\
         hook            a session reporting its own turn boundary\n\
         serve           the collection daemon (socket: {})\n\
         \n\
         install         symlink the launcher and bind prefix+a and F1\n\
         bind            bind a running tmux server, by absolute path\n\
         install-hooks   register the self-reporting hook with Claude Code\n\
         version         print the version\n",
        env!("CARGO_PKG_VERSION"),
        taimux_core::paths::socket_path().display()
    )
}
