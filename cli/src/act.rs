//! The keys that act rather than navigate: ctrl-x on a row, f8 and ctrl-e on the
//! list, and ctrl-o, which hands a conversation over.
//!
//! Each owns the whole screen for as long as it is up, because the picker has
//! just handed it over, and the first three END in a detached restart: a restart waits up to
//! twelve seconds for a session to exit and then polls for it to come back, so
//! run inline it would freeze the popup for half a minute.
//!
//! The shape of each is the same and it is deliberate: **say what will happen,
//! ask, and never offer something that would be refused anyway.** A restart that
//! declines is not a failure to explain away, it is the guard working.

use std::io::{Read, Write};

use crate::menu::{digit, Answer as Asked, Line, Menu};
use crate::{remote, restart};
use taimux_core::model::{self, Spec};

/// Own the screen the picker just handed over.
fn clear(out: &mut impl Write) {
    let _ = write!(out, "\x1b[H\x1b[2J");
}

/// What the terminal answered when a key was asked for.
///
/// The two cases used to be one `None`, and conflating them is why a screen
/// could vanish before it was read. A key that cannot be waited for is not a
/// key that was pressed: with no readable `/dev/tty` the read returns at once,
/// `any_key` returns at once, and the caller's `resume()` wipes the screen in
/// the same breath. Nothing anywhere said the pause had not happened.
pub(crate) enum Pressed {
    Key(char),
    /// A function key, by its number. Separate from `Key`, since it arrives as
    /// an escape sequence whose first byte is ESC, which every prompt here
    /// reads as "cancel".
    F(u8),
    /// No `/dev/tty` to open, or it answered EOF or an error. **Nothing waited.**
    Unreadable,
}

/// Wait for any single key, on the terminal rather than on stdin: the picker's
/// stdout is where the answer goes, and a popup has no stdin worth reading.
fn any_key() {
    print!("  Press any key…");
    let _ = std::io::stdout().flush();
    if let Pressed::Unreadable = read_one_key() {
        // Say so rather than racing past. This screen is about to be wiped by
        // whoever handed the terminal over, so an unread message is the same as
        // no message, and "it flashed and went" is exactly how this was
        // reported.
        println!("\r\n  (no readable terminal to wait on, so this was not held)");
        let _ = std::io::stdout().flush();
    }
}

fn read_one_key() -> Pressed {
    let Ok(mut tty) = std::fs::File::open("/dev/tty") else {
        return Pressed::Unreadable;
    };
    // Raw mode, or the read waits for a newline and "any key" becomes "Enter".
    let raw = crossterm::terminal::enable_raw_mode().is_ok();
    // The whole key, not its first byte. A key that is a sequence (an arrow, a
    // function key) is written to the terminal in one go, so one read takes
    // all of it. Reading one byte took the ESC and left the rest for the
    // picker, which typed it into the query: an F-key at a [Y/n] cancelled,
    // then put `[19~` in the search box.
    let mut b = [0u8; 64];
    let got = match tty.read(&mut b) {
        Ok(n) if n > 0 => decode_key(&b[..n]),
        // 0 is EOF and an Err is a terminal we cannot read; neither is a press.
        _ => Pressed::Unreadable,
    };
    if raw {
        let _ = crossterm::terminal::disable_raw_mode();
    }
    got
}

/// What one read of the terminal pressed: a function key if it is one, else
/// its first byte, as it always was. A sequence that is not a function key
/// (an arrow) therefore still reads as ESC, which every prompt here treats as
/// "cancel".
pub(crate) fn decode_key(bytes: &[u8]) -> Pressed {
    match function_key(bytes) {
        Some(n) => Pressed::F(n),
        None => Pressed::Key(bytes[0] as char),
    }
}

/// The number of the function key `bytes` starts with, unmodified.
///
/// F1 to F4 come as SS3 (`ESC O P` to `ESC O S`), which is what tmux sends a
/// popup and xterm sends a shell. F5 up, and F1 to F4 on rxvt, come as
/// `ESC [ <n> ~` with the gaps the VT220 left in the numbering. A function key
/// held with a modifier (`ESC [ 15 ; 2 ~`) is not matched: nothing here asks
/// for one, and reading shift-F5 as F5 would turn a modifier the user meant
/// into a choice they did not.
fn function_key(bytes: &[u8]) -> Option<u8> {
    match bytes {
        [0x1b, b'O', c @ b'P'..=b'S', ..] => Some(c - b'P' + 1),
        [0x1b, b'[', rest @ ..] => {
            let end = rest.iter().position(|&c| c == b'~')?;
            let n: u8 = std::str::from_utf8(&rest[..end]).ok()?.parse().ok()?;
            match n {
                11..=15 => Some(n - 10),
                17..=21 => Some(n - 11),
                23 | 24 => Some(n - 12),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Report a child that could not be started, and hold the screen while it is
/// read.
///
/// The caller has already left the alternate screen, so this lands where the
/// child would have drawn, and the pause is what stops `resume()` wiping it.
/// Without this the whole failure was invisible: the picker suspended, the
/// child never ran, the picker resumed, and the only evidence was a flicker.
///
/// **Written to `/dev/tty`, never to stdout.** Everything else in this file is
/// printed by a CHILD, whose stdout `act_child` has already pointed at the
/// terminal. This one runs in the PICKER, whose stdout carries exactly one
/// thing, the chosen pane id. Printing it cost the first attempt at this fix:
/// the report went down the pipe to whoever called the picker, the screen
/// stayed blank, and the test caught it.
pub fn report_failed_child(what: &str, e: &std::io::Error) {
    let Ok(mut tty) = std::fs::OpenOptions::new().write(true).open("/dev/tty") else {
        return;
    };
    // \r\n throughout: the picker may still have the terminal in raw mode when
    // this runs, where a bare \n moves down without returning to column 0 and
    // the message walks off to the right.
    let _ = write!(
        tty,
        "\x1b[H\x1b[2J\x1b[1mtaimux: could not run {}\x1b[0m\r\n\r\n  {}\r\n\r\n\
         \x20 The picker re-runs its OWN binary for this, so the usual cause is\r\n\
         \x20 that binary moving or being rebuilt underneath a running picker.\r\n\
         \x20 Closing and reopening the picker picks up the new one.\r\n\r\n\
         \x20 Press any key…",
        what, e
    );
    let _ = tty.flush();
    let _ = read_one_key();
}

/// The pane lines of a plan, and the line of each background session no pane
/// shows, without their detail lines or the skip list.
///
/// The detail lines are indented further and the skip list sits past the
/// `skipped (` heading, so this is a state machine over two headings rather than
/// a guess at indentation.
fn plan_panes(plan: &str) -> Vec<&str> {
    let mut on = false;
    let mut out = Vec::new();
    for l in plan.lines() {
        if l.starts_with("to restart (") {
            on = true;
            continue;
        }
        if l.starts_with("skipped (") {
            on = false;
        }
        // a pane's line, or a background session's that no pane shows
        if on && l.starts_with("  ") && !l.starts_with("   ") {
            out.push(l);
        }
    }
    out
}

/// The plan's skipped lines, each a session and the exact reason it was left
/// alone, as the plan prints them.
fn plan_skipped(plan: &str) -> Vec<&str> {
    let mut on = false;
    let mut out = Vec::new();
    for l in plan.lines() {
        if l.starts_with("skipped (") {
            on = true;
            continue;
        }
        if on {
            if !l.starts_with("  ") {
                break; // the end of the list: a blank line, then a note
            }
            out.push(l);
        }
    }
    out
}

fn count_in(plan: &str, heading: &str) -> Option<usize> {
    plan.lines()
        .find(|l| l.starts_with(heading))
        .and_then(|l| l.split(['(', ')']).nth(1))
        .and_then(|n| n.parse().ok())
}

/// The one line of a plan that is about this pane.
fn why_for(plan: &str, pane: &str) -> Option<String> {
    let needle = format!("  {} ", pane);
    plan.lines()
        .find(|l| l.contains(&needle))
        .map(|l| l.trim_start().to_string())
}

/// What a plan with no line about the pane printed, for the screen to quote:
/// every line it has, since whatever went wrong is in there and a summary
/// would be one more guess, and a line saying so when it printed nothing.
fn unexplained(plan: &str) -> Vec<&str> {
    let lines: Vec<&str> = plan.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        vec!["(nothing at all)"]
    } else {
        lines
    }
}

/// Fire a restart and return AT ONCE, appending to the log beside everything
/// else this keeps in the runtime directory.
///
/// Detached, so closing the popup (or picking a pane and leaving) cannot SIGHUP a
/// restart mid-flight and leave a pane with a dead session and nothing typed
/// into it. Nothing is printed: the picker owns the screen, and a detached job
/// has nowhere to print anyway.
pub fn note(line: &str) {
    let log = taimux_core::paths::runtime_dir().join("restart.log");
    if let Some(d) = log.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
    {
        let _ = writeln!(f, "--- {} {}", taimux_core::log::stamp(), line);
    }
}

/// The stdio a DETACHED job must have, and the reason it is a function.
///
/// stdout and stderr go to the log, which was always so. stdin is the one that
/// was missing, and Rust inherits it: `Command::spawn` defaults every stream to
/// the parent's, so a restart fired from the picker kept the POPUP'S pty open
/// on fd 0 long after the picker had exited. tmux then had a popup whose
/// command was gone but whose terminal still had a holder, which is a popup
/// that sits there blank, echoing whatever is typed at it, until the restart
/// finally ends and lets go. Reported exactly that way: blank after F8,
/// confirm, then Enter, and gone the moment every agent had come back.
///
/// It is also the definition of detaching. A job that outlives the thing that
/// started it must not hold that thing's terminal.
fn detached(
    cmd: &mut std::process::Command,
    out: std::fs::File,
    err: std::fs::File,
) -> &mut std::process::Command {
    cmd.stdin(std::process::Stdio::null())
        .stdout(out)
        .stderr(err)
}

/// The `restart` a detached job runs: one pane, or the whole plan when `pane`
/// is empty, with `restart`'s own `flags` passed through as they are,
/// `--include-busy` for a forced ctrl-x and `--include-current` for a sweep of
/// every session.
fn restart_args(pane: &str, flags: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = vec!["restart".into(), "-y".into()];
    if pane.starts_with('%') {
        args.push("--pane".into());
        args.push(pane.into());
    }
    args.extend(flags.iter().map(|f| f.to_string()));
    args
}

/// Whether a restart run is going on, which the next one waits for.
fn behind_another() -> bool {
    taimux_core::lock::Lock::held(&taimux_core::restarting::run_lock())
}

/// What a sweep says once it is fired.
fn fired(queued: bool) -> &'static str {
    if queued {
        "Queued: it starts when the restart run going on now is done."
    } else {
        "Started, detached."
    }
}

pub fn restart_detached(exe: &str, pane: &str, flags: &[&str]) {
    note(match pane {
        "" if flags.contains(&"--include-current") => "all panes",
        "" => "all outdated panes",
        p => p,
    });
    run_detached(exe, &restart_args(pane, flags));
}

/// Run ourselves with these arguments, out of the popup's life and writing to
/// the restart log.
fn run_detached(exe: &str, args: &[String]) {
    let log = taimux_core::paths::runtime_dir().join("restart.log");
    let Ok(out) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
    else {
        return;
    };
    let Ok(err) = out.try_clone() else { return };
    let Ok(out2) = out.try_clone() else { return };
    // setsid so it survives the popup closing. `Command` cannot setsid without
    // libc, so this goes through the program, and falls back to a plain spawn
    // where there is none: a restart that dies with the popup is still better
    // than no restart, and the log says which happened.
    let spawned = detached(
        std::process::Command::new("setsid").arg(exe).args(args),
        out2,
        err,
    )
    .spawn();
    if spawned.is_err() {
        let Ok(out3) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
        else {
            return;
        };
        let Ok(err2) = out3.try_clone() else { return };
        let _ = detached(std::process::Command::new(exe).args(args), out3, err2).spawn();
    }
}

/// ctrl-x: restart the highlighted session.
pub fn restart_one(exe: &str, pane: &str) {
    let mut out = std::io::stdout();

    // An ended conversation has nothing to restart: there is no process behind
    // it and no pane to type into. Enter is the key that acts on those rows, and
    // saying so beats a keypress that looks like it did nothing.
    if pane.starts_with("dead:") {
        clear(&mut out);
        println!("\x1b[1mtaimux: that session has already ended\x1b[0m\n");
        println!("  There is nothing running to restart. Press Enter on it instead:");
        println!("  it opens again in a new window, in its own directory.\n");
        any_key();
        return;
    }

    // A background session no pane shows has no pane to type into, and its
    // restart is a respawn, which a whole plan does with the guards that go
    // with it. Said here, before the host check, which would read `bg` as a
    // host name.
    if let Some(job) = taimux_core::detached::split_id(pane) {
        clear(&mut out);
        println!(
            "\x1b[1mtaimux: {} is a background session no pane shows\x1b[0m\n",
            job
        );
        println!("  Enter attaches it in a new window. Its restart is a respawn: F8");
        println!("  respawns every outdated one after showing the plan, or run:\n");
        println!("    claude respawn {}\n", job);
        any_key();
        return;
    }

    // Another host's session. A restart reads /proc, resolves a transcript under
    // ~/.claude and sends keys to a tmux pane, all of which have to happen where
    // the session is, and that host's own taimux does all three. Rather than
    // half a feature, the key says so and hands over the line that would do it.
    if let Some(host) = remote::pane_host(pane) {
        clear(&mut out);
        println!(
            "\x1b[1mtaimux: {} is on {}\x1b[0m\n",
            remote::pane_local(pane),
            host
        );
        println!("  Restarting is local-only. From that host, or from here:\n");
        println!(
            "    ssh {} taimux restart --pane {}\n",
            host,
            remote::pane_local(pane)
        );
        any_key();
        return;
    }
    if !pane.starts_with('%') {
        return; // not a pane id: nothing to act on
    }

    // A pane with no session in it, which the every-pane list puts one Tab
    // away from every session. Said at once rather than after the plan, which
    // takes its time to arrive at "nothing to do" and then cannot say why. A
    // pane with a restart in flight runs a shell for a moment too, and is still
    // the restart's to report on.
    let agent = taimux_core::panes::agent_rows()
        .lines()
        .any(|l| l.split('\t').next() == Some(pane));
    if !agent && !taimux_core::restarting::held().contains_key(pane) {
        clear(&mut out);
        println!("\x1b[1mtaimux: {} is not running an agent\x1b[0m\n", pane);
        println!("  There is no session in it to restart.\n");
        any_key();
        return;
    }

    // `--include-current`: a session picked by hand is restarted because it was
    // picked, whatever its version. Being behind is F8's reason for a restart,
    // not this key's, which is mostly pressed for a changed environment or
    // setting that only a new process reads, and refusing a current session
    // made the key look broken.
    let plan = plan_of(exe, &["-n", "--pane", pane, "--include-current"]);
    if plan.contains("\nto restart (") || plan.starts_with("to restart (") {
        let queued = behind_another();
        restart_detached(exe, pane, &["--include-current"]);
        // Otherwise the row's ↻ is the answer, and this one's can be minutes away.
        if queued {
            clear(&mut out);
            println!("\x1b[1mtaimux: {} is restarted next\x1b[0m\n", pane);
            println!("  Another restart run is going on. This one starts when it is done.");
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        return;
    }

    clear(&mut out);
    println!("\x1b[1mtaimux: {} will not restart cleanly\x1b[0m\n", pane);
    // The plan names every pane `--pane` asks about, so a missing line means
    // the plan itself did not come out (no installed version to read, a
    // `restart` that failed to run). Its own words beat a guess at the reason.
    let Some(why) = why_for(&plan, pane) else {
        println!(
            "  The restart plan says nothing about {}. It printed:\n",
            pane
        );
        for l in unexplained(&plan) {
            println!("    {}", l);
        }
        println!();
        any_key();
        return;
    };
    println!("  {}", why);

    // Never offer a force that would be refused anyway: an unresolved
    // conversation, this very pane, and a transcript already claimed by another
    // pane are all untouched by --include-busy.
    let forced = plan_of(
        exe,
        &["-n", "--pane", pane, "--include-current", "--include-busy"],
    );
    if !(forced.contains("\nto restart (") || forced.starts_with("to restart (")) {
        println!(
            "\n  Forcing would not help:\n  {}",
            why_for(&forced, pane).unwrap_or_else(|| unexplained(&forced).join("\n  "))
        );
        println!();
        any_key();
        return;
    }

    println!("\n  Forcing accepts losing an in-flight turn. A pane holding a");
    println!("  permission dialog is still refused, so nothing gets answered for you.");
    print!("\n\x1b[1mForce the restart?\x1b[0m [Y/n] ");
    let _ = out.flush();
    // An unreadable terminal declines, which is the safe default, but it SAYS
    // so: a silent "no" here is indistinguishable from the user answering n,
    // and the two want very different things done about them.
    let go = match read_one_key() {
        Pressed::Key(c) => restart::confirm_yes(&c.to_string()),
        // Only Enter and y say yes. F8 pressed twice would be a quicker yes to
        // a sweep, and a far too easy one.
        Pressed::F(_) => false,
        Pressed::Unreadable => {
            print!("\r\n  (no readable terminal to answer on, so nothing was restarted)");
            false
        }
    };
    println!();
    if go {
        restart_detached(exe, pane, &["--include-current", "--include-busy"]);
        println!(
            "\n  Forced, detached. Watch for the ↻ on its row, or read\n  {}",
            taimux_core::paths::runtime_dir()
                .join("restart.log")
                .display()
        );
        std::thread::sleep(std::time::Duration::from_millis(1200));
    } else {
        println!("\n  Left alone.");
        std::thread::sleep(std::time::Duration::from_millis(600));
    }
}

/// What a key pressed on the sweep's screen asks for.
#[derive(Debug, PartialEq)]
enum Answer {
    /// Go ahead with the plan on screen.
    Go,
    /// Show the other plan: every session after the outdated ones, and back.
    Flip,
    /// Anything else, an unreadable terminal included.
    No,
}

/// Read a key on the sweep's screen, which has a plan to go ahead with or not.
///
/// Only Enter and y say yes, and only to a plan. **F8 flips, it never says
/// yes**: a second F8 draws the plan for every session and asks again, so the
/// yes is still an Enter on a plan that is on screen. Taking F8 twice as a yes
/// would make a sweep far too easy to start, and every other function key
/// still cancels, as ESC does.
fn sweep_answer(p: &Pressed, has_plan: bool) -> Answer {
    match p {
        Pressed::F(8) => Answer::Flip,
        Pressed::Key(c) if has_plan && restart::confirm_yes(&c.to_string()) => Answer::Go,
        _ => Answer::No,
    }
}

/// f8: restart every outdated session, after showing the plan and asking, and
/// f8 again on that screen: every session, the up-to-date ones too.
///
/// "outdated" throughout, which is the word the picker's own list of those rows
/// uses: the border label, the header hint and this screen are all reached in
/// one keypress of each other, and two words for one thing there read as two
/// different things.
///
/// Every session is `restart --include-current`, which lifts the version guard
/// and nothing else, so the plan for it still leaves busy, waiting and
/// unidentified sessions alone. It is a second press on the same screen rather
/// than a key of its own because it is the same decision made wider, taken
/// after seeing the narrower plan, and because the phone's key bar has no free
/// key that every terminal passes through (F11 is full screen in most).
pub fn sweep(exe: &str) {
    let mut out = std::io::stdout();
    // Timed, and written down when it fires. A sweep is the one press that can
    // leave the picker with real work to do afterwards, and when it was reported
    // as a freeze there was no record of how long any phase took, so every
    // theory about it stayed a theory. The picker writes its own slow refreshes
    // to this same log, which is what lets the two halves be read as one
    // timeline.
    let at = std::time::Instant::now();
    // Which plan is on screen: the outdated sessions, which is what f8 opens on,
    // or every session.
    let mut all = false;
    loop {
        let t = std::time::Instant::now();
        let plan = if all {
            plan_of(exe, &["-n", "--include-current"])
        } else {
            plan_of(exe, &["-n"])
        };
        let planned = t.elapsed();
        let n = count_in(&plan, "to restart (").filter(|n| *n >= 1);
        let skipped = plan_skipped(&plan);

        clear(&mut out);
        println!(
            "\x1b[1mtaimux: {}\x1b[0m\n",
            if all {
                "restart every session"
            } else {
                "restart every outdated session"
            }
        );

        let Some(n) = n else {
            // Each session left alone is named with the plan's own reason for
            // it: a count under a guessed cause ("busy, waiting, or could not
            // be identified") left the one that mattered to be found by hand.
            if !plan.contains("nothing to restart.") {
                // no plan came out at all, and what came out instead says why
                println!("No restart plan. `taimux restart -n` printed:\n");
                for l in unexplained(&plan) {
                    println!("  {}", l);
                }
            } else if skipped.is_empty() {
                println!(
                    "Nothing to restart: {}.",
                    if all {
                        "no pane runs a claude session"
                    } else {
                        "every session is already on the installed version"
                    }
                );
            } else {
                println!("Nothing to restart. Left alone, each for its reason:\n");
                for l in &skipped {
                    println!("{}", l);
                }
            }
            println!();
            if all {
                any_key();
                return;
            }
            // Offered here above all: every session being current is exactly
            // when a restart for some other reason gets asked for.
            print!("  f8: every session, the up-to-date ones too. Any other key goes back.");
            let _ = out.flush();
            let k = read_one_key();
            if let Pressed::Unreadable = k {
                // As `any_key` says it, for the same reason.
                println!("\r\n  (no readable terminal to wait on, so this was not held)");
                let _ = out.flush();
            }
            if sweep_answer(&k, false) == Answer::Flip {
                all = true;
                continue;
            }
            return;
        };

        print_plan(&plan);
        println!(
            "\n  {}",
            if all {
                "f8: only the outdated ones"
            } else {
                "f8: every session, the up-to-date ones too"
            }
        );
        print!("\n\x1b[1mRestart {} session(s)?\x1b[0m [Y/n] ", n);
        let _ = out.flush();
        let k = read_one_key();
        // An unreadable terminal declines, which is the safe default, but it SAYS
        // so: a silent "no" here is indistinguishable from the user answering n,
        // and the two want very different things done about them.
        if let Pressed::Unreadable = k {
            print!("\r\n  (no readable terminal to answer on, so nothing was restarted)");
        }
        println!();
        match sweep_answer(&k, true) {
            Answer::Flip => {
                // Planning takes a moment, and the screen it replaces would
                // otherwise sit there looking like the key did nothing.
                println!(
                    "\n  planning {}…",
                    if all {
                        "the outdated ones"
                    } else {
                        "every session"
                    }
                );
                let _ = out.flush();
                all = !all;
                continue;
            }
            Answer::Go => {
                note(&format!(
                    "sweep{}: {} to restart, plan took {:.1}s, {:.1}s from keypress to firing",
                    if all { " of every session" } else { "" },
                    n,
                    planned.as_secs_f32(),
                    at.elapsed().as_secs_f32()
                ));
                let queued = behind_another();
                restart_detached(exe, "", if all { &["--include-current"] } else { &[] });
                // A session already current keeps its version, so the column
                // says nothing about it: the ↻ its row carries until it is back
                // is what to watch then.
                println!(
                    "\n{} Watch the {}, or read\n{}",
                    fired(queued),
                    if all {
                        "rows marked ↻"
                    } else {
                        "version column"
                    },
                    taimux_core::paths::runtime_dir()
                        .join("restart.log")
                        .display()
                );
                std::thread::sleep(std::time::Duration::from_millis(1200));
            }
            Answer::No => {
                println!("\nNothing restarted.");
                std::thread::sleep(std::time::Duration::from_millis(700));
            }
        }
        return;
    }
}

/// The panes a plan would restart, then what it leaves alone and why.
fn print_plan(plan: &str) {
    for l in plan_panes(plan) {
        println!("{}", l);
    }
    let skipped = plan_skipped(plan);
    if !skipped.is_empty() {
        println!("\n  Left alone, each for its reason:");
        for l in skipped {
            println!("{}", l);
        }
    }
}

/// `taimux restart`'s plan: see `asked`.
fn plan_of(exe: &str, args: &[&str]) -> String {
    asked(exe, "restart", args)
}

/// A plan, as text, by asking ourselves for one.
///
/// A subprocess rather than a direct call, and that is not laziness: the plan has
/// to be the SAME text the reader would get from `taimux restart -n`, and the
/// only way to be sure of that is to run it.
fn asked(exe: &str, command: &str, args: &[&str]) -> String {
    std::process::Command::new(exe)
        .arg(command)
        .args(args)
        .output()
        .map(|o| {
            let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            s
        })
        // Said rather than swallowed: an empty plan reads as "nothing about
        // this pane", and the reason it is empty is the cause to show.
        .unwrap_or_else(|e| format!("could not run `{} {}`: {}", exe, command, e))
}

// ── ctrl-e: move every session on one model to another ──────────────────────

fn sessions(n: usize) -> String {
    format!("{} session{}", n, if n == 1 { "" } else { "s" })
}

/// What there is to move off: each model and effort in use, the most used
/// first, and a model at any effort where its sessions are at several, or at one
/// nothing says, which only naming the model alone can reach.
fn model_froms(all: &[restart::OnModel]) -> Vec<Line> {
    let mut by_key: Vec<(&str, Vec<Option<&str>>)> = Vec::new();
    for r in all.iter().filter(|s| s.movable).flat_map(|s| &s.on) {
        let effort = r.effort.as_deref();
        match by_key.iter_mut().find(|(k, _)| *k == r.key) {
            Some((_, at)) => at.push(effort),
            None => by_key.push((&r.key, vec![effort])),
        }
    }
    by_key.sort_by_key(|(k, at)| (std::cmp::Reverse(at.len()), *k));
    let mut out: Vec<Line> = Vec::new();
    let mut add = |spec: &str, note: &str| {
        let key = digit(out.len());
        out.push(Line::new(key, spec, spec, note));
    };
    for (key, at) in by_key {
        let mut said = 0;
        for e in model::efforts() {
            let n = at.iter().filter(|a| **a == Some(e)).count();
            if n > 0 {
                said += 1;
                add(&format!("{}/{}", key, e), &sessions(n));
            }
        }
        if said != 1 || at.contains(&None) {
            add(key, &format!("{}, at any effort", sessions(at.len())));
        }
    }
    out.truncate(9);
    out
}

/// Where they can go: the other models in use or with settings here, its own
/// family first and newest first, then the same model, for its effort alone.
/// Each offers the efforts: the others start at the one a session is at already,
/// and the same model at the next one up, that being the only way it can change.
fn model_tos(from: &Spec, known: &[String]) -> Vec<Line> {
    let family = |k: &str| k.split('-').next().unwrap_or_default().to_string();
    let mut keys: Vec<&String> = known.iter().filter(|k| **k != from.key).collect();
    keys.sort_by_key(|k| {
        (
            family(k) != family(&from.key),
            std::cmp::Reverse(k.as_str()),
        )
    });
    keys.dedup();
    keys.truncate(8); // nine digits, and the last line is the model they are on
    let at = |key: &str, e: &str| (format!("{}/{}", key, e), e.to_string());
    let mut out = Vec::new();
    for k in keys {
        let mut l = Line::new(digit(out.len()), k, k, "same effort");
        l.offers.extend(model::efforts().map(|e| at(k, e)));
        out.push(l);
    }
    let now = model::efforts().position(|e| from.effort.as_deref() == Some(e));
    let offers: Vec<_> = model::efforts()
        .enumerate()
        .filter(|(i, _)| now != Some(*i))
        .map(|(_, e)| at(&from.key, e))
        .collect();
    out.push(Line {
        key: digit(out.len()),
        name: from.key.clone(),
        at: now.unwrap_or(1).min(offers.len() - 1),
        offers,
    });
    out
}

/// What a menu with nothing to choose within a line says under it.
const PICK_ONE: &str =
    "  ↑ ↓ and Enter pick one, or its number, or its\n  function key. Anything else cancels.";

/// See a menu answered: the value picked, or `None` to go back to the picker,
/// having said so where there was no terminal to ask on.
fn choose(mut m: Menu) -> Option<String> {
    match m.ask() {
        Asked::Picked(v) => Some(v),
        Asked::Cancelled => None,
        Asked::Unreadable => {
            println!("\r\n  (no readable terminal to ask on)");
            None
        }
    }
}

/// A line typed at the terminal, `None` when there is none to read or it is
/// empty.
fn typed_line() -> Option<String> {
    use std::io::BufRead;
    let tty = std::fs::File::open("/dev/tty").ok()?;
    let mut line = String::new();
    std::io::BufReader::new(tty).read_line(&mut line).ok()?;
    Some(line.trim().to_string()).filter(|l| !l.is_empty())
}

/// ctrl-e: move every session on one model to another, asking which, then
/// where to, then showing the plan `taimux model` makes of it, as f8 does.
pub fn switch_models(exe: &str) {
    let mut out = std::io::stdout();
    let env = restart::Live {
        versions_dir: restart::versions_dir(),
    };
    let all = restart::models(&taimux_core::panes::agent_rows(), &env);
    let froms = model_froms(&all);
    clear(&mut out);
    if froms.is_empty() {
        println!("\x1b[1mtaimux: no session to move to another model\x1b[0m\n");
        println!("  No claude session in a pane here says which model it is on. One");
        println!("  does from its first reply.\n");
        any_key();
        return;
    }
    let ask = |title: String, lines: Vec<Line>, footer: &str| {
        choose(Menu {
            title,
            intro: String::new(),
            lines,
            footer: footer.to_string(),
            on: 0,
        })
    };
    let Some(from) = ask(
        "taimux: move every session on which model?".into(),
        froms,
        PICK_ONE,
    ) else {
        return;
    };
    // Every line is one this file spelled, so it parses.
    let Ok(spec) = Spec::parse(&from) else {
        return;
    };

    let mut known = model::models_known();
    known.extend(all.iter().flat_map(|s| &s.on).map(|r| r.key.clone()));
    let mut tos = model_tos(&spec, &known);
    // Its value is empty, which no model's is.
    tos.push(Line::new('t', "type another", "", ""));
    clear(&mut out);
    let Some(mut to) = ask(
        format!("taimux: move {} to which?", from),
        tos,
        "  ↑ ↓ model, ← → effort, Enter picks. So does a\n  number or its function key. Anything else cancels.",
    ) else {
        return;
    };
    if to.is_empty() {
        print!("\n  A model, with an effort or not, as in O5.6/xh: ");
        let _ = out.flush();
        let Some(line) = typed_line() else {
            return;
        };
        to = line;
    }

    // Planning looks at every session, and the menu would otherwise sit there
    // looking like the key did nothing.
    println!("\n  planning…");
    let _ = out.flush();
    let plan = asked(exe, "model", &[&from, &to, "-n"]);
    clear(&mut out);
    println!("\x1b[1mtaimux: move {} to {}\x1b[0m\n", from, to);
    let Some(n) = count_in(&plan, "to restart (").filter(|n| *n >= 1) else {
        if plan.contains("nothing to restart.") {
            println!("Nothing to move.");
            print_plan(&plan);
        } else {
            // No plan came out: a model not understood, for one, and the words
            // that say so are the ones to show.
            for l in unexplained(&plan) {
                println!("  {}", l);
            }
        }
        println!();
        any_key();
        return;
    };
    print_plan(&plan);
    println!("\n  Each one re-reads its whole conversation, uncached, on its next turn.");
    print!("\n\x1b[1mMove {}?\x1b[0m [Y/n] ", sessions(n));
    let _ = out.flush();
    let k = read_one_key();
    if let Pressed::Unreadable = k {
        print!("\r\n  (no readable terminal to answer on, so nothing was moved)");
    }
    println!();
    if !matches!(k, Pressed::Key(c) if restart::confirm_yes(&c.to_string())) {
        println!("\nNothing moved.");
        std::thread::sleep(std::time::Duration::from_millis(700));
        return;
    }
    note(&format!("model {} to {}: {}", from, to, sessions(n)));
    let queued = behind_another();
    run_detached(exe, &["model", &from, &to, "-y"].map(String::from));
    println!(
        "\n{} Watch the rows marked ↻, or read\n{}",
        fired(queued),
        taimux_core::paths::runtime_dir()
            .join("restart.log")
            .display()
    );
    std::thread::sleep(std::time::Duration::from_millis(1200));
}

// ── ctrl-o: carry a conversation into a different agent ─────────────────────

/// Which conversation a row is about, and which tool wrote it.
///
/// Three shapes answer: a **past** row says so in its own id, a **live claude
/// pane** can be resolved to the transcript it is writing (the pane map, then
/// the argv, which is the same ladder `restart` walks), and a **live Codex,
/// OpenCode or Pi pane** to the conversation atuin recorded it writing. Those
/// three agents publish nothing about it themselves, so without atuin capturing
/// them there is nothing to go on, and the key says so.
pub fn conversation_of(pane: &str) -> Result<(String, String), String> {
    if let Some((agent, key)) = taimux_core::index::split_past_id(pane) {
        return Ok((agent.to_string(), key.to_string()));
    }
    if pane == "dead:!" {
        return Err("that row is a note, not a conversation".into());
    }
    // A background session no pane shows: the transcript its job writes.
    if let Some(job) = taimux_core::detached::split_id(pane) {
        let found = taimux_core::detached::find(job)
            .ok_or_else(|| format!("agent view no longer lists background session {}", job))?;
        return found
            .transcript()
            .map(|t| ("claude".to_string(), t.to_string_lossy().into_owned()))
            .ok_or_else(|| "nothing has been said in that session yet".into());
    }
    if remote::pane_host(pane).is_some() {
        return Err(format!(
            "{} is on another host, and a handoff reads its transcript and starts \
             an agent in its directory, both of which have to happen over there",
            remote::pane_local(pane)
        ));
    }
    let rows = taimux_core::panes::agent_rows();
    let row = rows
        .lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .find(|f| f.len() >= 5 && f[0] == pane)
        // Every row in that scan is an agent pane, so a miss is either a pane
        // that has closed or one running an ordinary shell. Neither has a
        // conversation, and saying "gone" about the second would send you
        // looking for a pane that is right there.
        .ok_or_else(|| format!("{} is not running an agent, or is not there any more", pane))?;
    let pid: i32 = row[4].parse().unwrap_or(0);
    let cwd = proc_cwd(pid).unwrap_or_else(|| row[2].to_string());
    if row[3] != "claude" {
        return live_other(row[3], pid, &cwd, &rows);
    }
    match taimux_core::conv::resolve_from_pane(pane, &cwd, pid) {
        Some(r) => Ok(("claude".into(), r.transcript.to_string_lossy().into_owned())),
        None => Err("that pane's conversation could not be identified".into()),
    }
}

fn proc_cwd(pid: i32) -> Option<String> {
    std::fs::read_link(format!("/proc/{}/cwd", pid))
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

/// The conversation a live Codex, OpenCode or Pi pane is on, as atuin recorded
/// it: this disk's own row for it where taimux reads that agent, the atuin
/// thread otherwise (Pi).
///
/// Refused when another pane of the same agent works in the same directory:
/// atuin's record says which conversation was written there, not by which of
/// the two, and a handoff of the wrong one is worse than none.
fn live_other(agent: &str, pid: i32, cwd: &str, rows: &str) -> Result<(String, String), String> {
    if !matches!(agent, "codex" | "opencode" | "pi") {
        return Err(format!(
            "taimux cannot tell which conversation a {} pane is on, so there is \
             nothing to hand over: only Claude Code publishes that, and atuin \
             captures Codex, OpenCode and Pi besides",
            agent
        ));
    }
    let twins = rows
        .lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|f| f.len() >= 5 && f[3] == agent)
        .filter(|f| {
            let p: i32 = f[4].parse().unwrap_or(0);
            proc_cwd(p).as_deref().unwrap_or(f[2]) == cwd
        })
        .count();
    if twins > 1 {
        return Err(format!(
            "{} {} panes work in {}, and atuin's record says which conversation \
             was written there, not from which pane",
            twins, agent, cwd
        ));
    }
    let Some(t) = taimux_core::atuin::live_thread(agent, pid, cwd, true) else {
        return Err(format!(
            "atuin has no {} conversation from this pane: it records one once \
             something has been said in it, and only with thread capture on",
            agent
        ));
    };
    let own = taimux_core::index::sessions().into_iter().find(|e| {
        e.agent == agent
            && taimux_core::atuin::thread_id(&e.agent, &e.key).as_deref() == Some(&t.session)
    });
    Ok(match own {
        Some(e) => (e.agent, e.key),
        None => (taimux_core::atuin::AGENT.to_string(), t.id),
    })
}

/// How a conversation reaches the agent on one line of the ctrl-o menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// atuin resumes it as it is, in the agent that recorded it.
    Resume,
    /// atuin writes it out as a new session of that same agent, with the same
    /// history, and leaves the original alone.
    Fork,
    /// atuin carries the whole conversation into a different agent.
    Whole,
    /// A prompt: the task, the git state and the last few turns.
    Prompt,
}

impl Way {
    fn says(self, own: bool) -> &'static str {
        match self {
            Way::Resume => "resume it, through atuin",
            Way::Fork => "fork: a new session, same history, through atuin",
            Way::Whole => "the whole conversation, through atuin",
            Way::Prompt if own => "a prompt, in a new session",
            Way::Prompt => "a prompt",
        }
    }
}

/// The ctrl-o menu, in order: the agent the conversation came from first, the
/// way atuin's own chooser puts it, then every other agent on `PATH`.
///
/// The original agent used to be left out, on the grounds that continuing in
/// the tool that already has the conversation is Enter. That holds for a row of
/// this machine's, and not for a thread from another one, where nothing on the
/// menu said which tool it had been. Through atuin it gets resume and fork,
/// except on a live pane, which is open already and which atuin would refuse to
/// resume underneath its agent. Without atuin, a fresh session carrying the
/// prompt is the one way taimux has.
fn menu(
    from: &str,
    installed: &[&'static str],
    atuin: bool,
    live: bool,
) -> Vec<(&'static str, Way)> {
    let mut out = Vec::new();
    if let Some(own) = installed.iter().copied().find(|t| *t == from) {
        if atuin {
            if !live {
                out.push((own, Way::Resume));
            }
            out.push((own, Way::Fork));
        } else {
            out.push((own, Way::Prompt));
        }
    }
    for t in installed.iter().copied().filter(|t| *t != from) {
        let whole = atuin && taimux_core::atuin::can_continue_in(t);
        out.push((t, if whole { Way::Whole } else { Way::Prompt }));
    }
    out
}

/// ctrl-o: pick a target agent, then open the conversation in it.
pub fn handoff_one(pane: &str) {
    let mut out = std::io::stdout();
    clear(&mut out);

    let (agent, key) = match conversation_of(pane) {
        Ok(v) => v,
        Err(why) => {
            println!("\x1b[1mtaimux: nothing to hand off here\x1b[0m\n");
            println!("  {}.\n", why);
            any_key();
            return;
        }
    };

    let meta = taimux_core::agents::meta(&agent, &key);
    // Who recorded it. A thread only atuin has carries that agent where a
    // version would be, and its row's agent field says atuin.
    let from = if agent == taimux_core::atuin::AGENT {
        meta.version.clone()
    } else {
        agent.clone()
    };

    // Asked once, before the menu, so the menu can say which way each line
    // goes: atuin carries the whole conversation into the agents it knows, and
    // the rest get the prompt.
    let thread =
        taimux_core::atuin::thread_id(&agent, &key).filter(|_| taimux_core::atuin::enabled());
    let entries = menu(
        &from,
        &taimux_core::handoff::installed(),
        thread.is_some(),
        pane.starts_with('%'),
    );
    if entries.is_empty() {
        println!("\x1b[1mtaimux: no agent is installed to take it\x1b[0m\n");
        println!("  None of the agents taimux can start is on your PATH.\n");
        any_key();
        return;
    }

    let title = if meta.title.is_empty() {
        "(no title)"
    } else {
        &meta.title
    };
    let intro = format!(
        "  \x1b[1;36m{}\x1b[0m\n  \x1b[90m{}\x1b[0m\n\n{}",
        title,
        if meta.cwd.is_empty() { "?" } else { &meta.cwd },
        if entries.iter().any(|(_, w)| *w != Way::Prompt) {
            "  Through atuin, the whole conversation goes over, tool calls and\n  \
             all. A prompt carries the task, the repository's state and the\n  \
             last few turns, and points at the transcript for the rest."
        } else {
            "  The prompt carries the task, the repository's state and the last\n  \
             few turns, and points at the transcript for the rest."
        }
    );
    // Each line's value is its place in `entries`.
    let lines = entries.iter().enumerate().map(|(i, (t, way))| {
        let name = taimux_core::handoff::display_name(t);
        Line::new(digit(i), name, &i.to_string(), way.says(*t == from))
    });
    let picked = choose(Menu {
        title: format!(
            "taimux: continue this {} conversation",
            taimux_core::handoff::display_name(&from)
        ),
        intro,
        lines: lines.collect(),
        footer: PICK_ONE.to_string(),
        on: 0,
    });
    let Some((target, way)) = picked
        .and_then(|i| i.parse::<usize>().ok())
        .and_then(|i| entries.get(i).copied())
    else {
        return;
    };

    if let Some(id) = thread.as_deref().filter(|_| way != Way::Prompt) {
        // atuin writes the new session before it prints the line that opens
        // it, so a failure here has written nothing, and the prompt is still a
        // way over: offered, not taken, since it carries far less.
        let line = match way {
            Way::Resume => taimux_core::atuin::resume_line(id),
            Way::Fork => taimux_core::atuin::fork_line(id),
            _ => taimux_core::atuin::continue_line(id, target),
        };
        match line {
            Ok(line) => {
                if !taimux_core::tmux::open_atuin_line(&meta.cwd, &line) {
                    clear(&mut out);
                    println!("\x1b[1mtaimux: tmux would not open a window\x1b[0m\n");
                    any_key();
                }
                return;
            }
            Err(why) => {
                clear(&mut out);
                println!("\x1b[1mtaimux: atuin could not carry it over\x1b[0m\n");
                for l in why.lines() {
                    println!("  {}", l);
                }
                print!(
                    "\n  \x1b[1mp\x1b[0m hands it over as a prompt instead. Anything else cancels."
                );
                let _ = out.flush();
                if !matches!(read_one_key(), Pressed::Key('p')) {
                    return;
                }
            }
        }
    }

    // Built AFTER the choice, not before: it forks git twice and reads the tail
    // of a transcript, which is work nobody asked for while a menu is on screen.
    let turns = taimux_core::env::var("TAIMUX_HANDOFF_TURNS")
        .and_then(|v| v.parse().ok())
        .unwrap_or(taimux_core::handoff::DEFAULT_TURNS);
    let prompt = taimux_core::handoff::build(&agent, &key, turns);
    let cmd = match taimux_core::handoff::launch(target, &prompt) {
        Ok(c) => c,
        Err(why) => {
            println!("\r\n\r\n  {}.\r\n", why);
            any_key();
            return;
        }
    };
    // The same refusal Enter makes, and for the same reason: an agent started in
    // the wrong directory works on a different project, silently.
    let cwd = if std::path::Path::new(&meta.cwd).is_dir() {
        meta.cwd.clone()
    } else {
        clear(&mut out);
        println!(
            "\x1b[1mtaimux: {} is gone\x1b[0m\n",
            if meta.cwd.is_empty() {
                "its directory"
            } else {
                &meta.cwd
            }
        );
        println!("  A handoff starts an agent in the directory the conversation ran");
        println!("  in, and that one is no longer there.\n");
        any_key();
        return;
    };

    // Named after the window the conversation ran in, or its project, rather
    // than after whatever tmux would call it: `claude`, `codex`.
    let name = taimux_core::place::window_name(&agent, &key, &cwd);
    if taimux_core::tmux::new_window(None, &name, &cwd, &cmd) {
        return; // the new window is the feedback
    }
    clear(&mut out);
    println!("\x1b[1mtaimux: tmux would not open a window\x1b[0m\n");
    any_key();
}

#[cfg(test)]
mod tests {

    /// A function key reads as its number, whichever of the two encodings it
    /// arrives in, and anything else as its first byte, as before.
    #[test]
    fn a_read_decodes_function_keys_and_keeps_the_rest() {
        use super::{decode_key, Pressed};
        let f = |b: &[u8]| match decode_key(b) {
            Pressed::F(n) => Some(n),
            _ => None,
        };
        // tmux hands a popup F1 to F4 as SS3 and the rest as CSI ~, measured
        assert_eq!(f(b"\x1bOP"), Some(1));
        assert_eq!(f(b"\x1bOS"), Some(4));
        assert_eq!(f(b"\x1b[15~"), Some(5));
        assert_eq!(f(b"\x1b[17~"), Some(6));
        assert_eq!(f(b"\x1b[19~"), Some(8));
        assert_eq!(f(b"\x1b[21~"), Some(10));
        assert_eq!(f(b"\x1b[24~"), Some(12));
        // rxvt's F1, and the gaps in the numbering are not keys
        assert_eq!(f(b"\x1b[11~"), Some(1));
        assert_eq!(f(b"\x1b[16~"), None);
        assert_eq!(f(b"\x1b[22~"), None);
        // a modifier is not dropped on the floor
        assert_eq!(f(b"\x1b[15;2~"), None);
        assert_eq!(f(b"\x1b[1;2P"), None);
        // the rest is its first byte: an arrow and Esc still cancel, Enter and
        // y still answer yes, and a pasted line is one key, not a line
        assert!(matches!(decode_key(b"\x1b[A"), Pressed::Key('\x1b')));
        assert!(matches!(decode_key(b"\x1b"), Pressed::Key('\x1b')));
        assert!(matches!(decode_key(b"\r"), Pressed::Key('\r')));
        assert!(matches!(decode_key(b"yes\r"), Pressed::Key('y')));
        assert!(matches!(decode_key(b"3"), Pressed::Key('3')));
    }

    /// On the sweep's screen F8 shows the other plan and never says yes, Enter
    /// and y say yes only to a plan, and every other key cancels.
    #[test]
    fn f8_on_the_sweep_flips_the_plan_and_only_enter_goes() {
        use super::{decode_key, sweep_answer, Answer};
        let a = |b: &[u8], plan: bool| sweep_answer(&decode_key(b), plan);
        // F8 flips, with a plan or without one, so pressing it twice from the
        // picker is a wider plan on screen, not a sweep started
        assert_eq!(a(b"\x1b[19~", true), Answer::Flip);
        assert_eq!(a(b"\x1b[19~", false), Answer::Flip);
        assert_eq!(a(b"\r", true), Answer::Go);
        assert_eq!(a(b"y", true), Answer::Go);
        // nothing to go ahead with: Enter goes back to the picker
        assert_eq!(a(b"\r", false), Answer::No);
        assert_eq!(a(b"y", false), Answer::No);
        // a shifted F8 is not F8, another function key, an arrow, n, Esc
        for k in [
            &b"\x1b[19;2~"[..],
            b"\x1b[18~",
            b"\x1b[20~",
            b"\x1b[A",
            b"n",
            b"\x1b",
        ] {
            assert_eq!(a(k, true), Answer::No, "{k:?}");
        }
        assert_eq!(sweep_answer(&super::Pressed::Unreadable, true), Answer::No);
    }

    /// What each acting key ends up running: ctrl-x one pane, forced or not,
    /// and f8 the whole plan, outdated sessions or every one.
    #[test]
    fn each_restart_runs_with_its_own_flags() {
        use super::restart_args;
        assert_eq!(restart_args("%7", &[]), ["restart", "-y", "--pane", "%7"]);
        assert_eq!(
            restart_args("%7", &["--include-busy"]),
            ["restart", "-y", "--pane", "%7", "--include-busy"]
        );
        assert_eq!(restart_args("", &[]), ["restart", "-y"]);
        assert_eq!(
            restart_args("", &["--include-current"]),
            ["restart", "-y", "--include-current"]
        );
    }

    /// A detached job must not hold the terminal it was detached from.
    ///
    /// This is the F8 blank-popup bug, and it is invisible by inspection:
    /// `Command::spawn` inherits every stream it is not told about, so the
    /// omission looks like nothing at all. Asserted through /proc rather than
    /// by reading the source, because the whole defect was that the source
    /// looked fine.
    #[test]
    fn a_detached_job_does_not_hold_the_terminal() {
        let dir = std::env::temp_dir().join(format!("taimux-detached-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let logp = dir.join("log");
        let out = std::fs::File::create(&logp).unwrap();
        let err = out.try_clone().unwrap();

        let mut cmd = std::process::Command::new("sleep");
        cmd.arg("30");
        // Hand it a terminal FIRST, so `detached` has something hostile to
        // override. Without this the test is vacuous wherever the harness's own
        // stdin is already /dev/null, which is most of CI: inheriting would give
        // /dev/null too and the assertion would pass on the broken code.
        let had_tty = match std::fs::File::open("/dev/tty") {
            Ok(tty) => {
                cmd.stdin(std::process::Stdio::from(tty));
                true
            }
            Err(_) => false,
        };
        let mut child = detached(&mut cmd, out, err).spawn().expect("spawn sleep");

        let fd0 = std::fs::read_link(format!("/proc/{}/fd/0", child.id()));
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);

        // /proc is Linux-only, and so is everything else here that reads it.
        let Ok(fd0) = fd0 else { return };
        if !had_tty {
            // No controlling terminal to be wrongly kept, so there is nothing
            // here to prove. Said out loud rather than passing quietly.
            eprintln!("no /dev/tty in this environment, so this proves nothing");
            return;
        }
        let fd0 = fd0.to_string_lossy().into_owned();
        assert!(
            !fd0.contains("/pts/") && !fd0.contains("/dev/tty"),
            "a detached job kept a terminal on stdin: {fd0}"
        );
        assert!(
            fd0.contains("null"),
            "expected /dev/null on stdin, got {fd0}"
        );
    }

    use super::*;

    const PLAN: &str = "claude: 2.1.258 installed at /l/claude\n\
                        \n\
                        to restart (3):\n\
                        \x20 %19   platform:4.1   a title\n\
                        \x20       2.1.100 -> 2.1.258, pane map, idle\n\
                        \x20       command claude --resume /t.jsonl\n\
                        \x20 %23   platform:4.5   another\n\
                        \x20       2.1.100 -> 2.1.258, pane map, idle\n\
                        \x20       command claude\n\
                        \x20 f3836aef background     a job\n\
                        \x20       2.1.100 -> 2.1.258, no pane, idle\n\
                        \x20       claude respawn f3836aef\n\
                        \n\
                        skipped (3):\n\
                        \x20 %77 main:1.1  2.1.100, run: rerun when idle\n";

    /// The pane lines only, and the line of each background session no pane
    /// shows: the detail lines are indented further and the skip list sits
    /// past its own heading, so a guess at indentation would take either of
    /// them.
    #[test]
    fn only_the_pane_lines_of_the_plan_are_shown() {
        assert_eq!(
            plan_panes(PLAN),
            vec![
                "  %19   platform:4.1   a title",
                "  %23   platform:4.5   another",
                "  f3836aef background     a job"
            ]
        );
    }

    #[test]
    fn the_counts_come_off_the_headings() {
        assert_eq!(count_in(PLAN, "to restart ("), Some(3));
        assert_eq!(count_in(PLAN, "skipped ("), Some(3));
        assert_eq!(count_in("nothing to restart.\n", "to restart ("), None);
    }

    #[test]
    fn a_panes_own_reason_is_picked_out_of_the_skip_list() {
        assert_eq!(
            why_for(PLAN, "%77").as_deref(),
            Some("%77 main:1.1  2.1.100, run: rerun when idle")
        );
        assert_eq!(why_for(PLAN, "%99"), None);
    }

    /// The sweep names every session it leaves alone with its reason, so the
    /// skip list comes out whole, and stops at the note a plan can end on.
    #[test]
    fn the_skip_list_comes_out_whole_and_nothing_after_it() {
        assert_eq!(
            plan_skipped(PLAN),
            vec!["  %77 main:1.1  2.1.100, run: rerun when idle"]
        );
        let unresolved = "claude: 2.1.258 installed at /l\n\nnothing to restart.\n\n\
                          skipped (2):\n\
                          \x20 %3 w:1.1  2.1.100, unresolved: no candidate\n\
                          \x20 pid 42  2.1.100, not a tmux pane: claude -p\n\
                          \n\
                          An unresolved pane means guessing, so it was left alone: restart it by hand\n";
        assert_eq!(
            plan_skipped(unresolved),
            vec![
                "  %3 w:1.1  2.1.100, unresolved: no candidate",
                "  pid 42  2.1.100, not a tmux pane: claude -p"
            ]
        );
        assert!(
            plan_skipped("claude: 2.1.258 installed at /l\n\nnothing to restart.\n").is_empty()
        );
    }

    /// A plan with no line about the pane is quoted rather than explained by a
    /// guess, and one that printed nothing says so.
    #[test]
    fn a_plan_without_the_pane_is_quoted_as_it_is() {
        assert_eq!(
            unexplained("no claude installed under /l\n\n"),
            vec!["no claude installed under /l"]
        );
        assert_eq!(unexplained(""), vec!["(nothing at all)"]);
    }

    /// A plan with nothing in it must not be read as having something: that is
    /// the difference between firing a restart and explaining a refusal.
    #[test]
    fn an_empty_plan_is_not_mistaken_for_a_full_one() {
        let empty = "claude: 2.1.258 installed at /l\n\nnothing to restart.\n";
        assert!(plan_panes(empty).is_empty());
        assert_eq!(count_in(empty, "to restart ("), None);
    }

    const ALL: [&str; 5] = ["claude", "codex", "gemini", "opencode", "agy"];

    /// The agent the conversation came from leads, as resume and fork through
    /// atuin; the others follow, carried whole where atuin knows them.
    #[test]
    fn the_menu_offers_the_original_agent_first() {
        assert_eq!(
            menu("claude", &ALL, true, false),
            [
                ("claude", Way::Resume),
                ("claude", Way::Fork),
                ("codex", Way::Whole),
                ("gemini", Way::Prompt),
                ("opencode", Way::Whole),
                ("agy", Way::Prompt),
            ]
        );
    }

    /// A live pane is open already: resuming it underneath its agent is what
    /// atuin refuses, so only the fork is offered.
    #[test]
    fn a_live_pane_is_forked_not_resumed() {
        assert_eq!(
            menu("claude", &["claude", "codex"], true, true),
            [("claude", Way::Fork), ("codex", Way::Whole)]
        );
    }

    /// Without atuin every line is a prompt, the original agent's included.
    #[test]
    fn without_atuin_every_line_is_a_prompt() {
        assert_eq!(
            menu("gemini", &["claude", "gemini"], false, false),
            [("gemini", Way::Prompt), ("claude", Way::Prompt)]
        );
        assert_eq!(Way::Prompt.says(true), "a prompt, in a new session");
    }

    /// An original agent that is not installed here is not offered.
    #[test]
    fn an_agent_that_is_not_here_is_not_offered() {
        assert_eq!(
            menu("pi", &["claude"], true, false),
            [("claude", Way::Whole)]
        );
        assert!(menu("claude", &[], true, false).is_empty());
    }
}

#[cfg(test)]
mod model_menu_tests {
    use super::*;

    fn on(key: &str, effort: Option<&str>, movable: bool) -> restart::OnModel {
        restart::OnModel {
            id: "%1".into(),
            at: "w:1.1".into(),
            on: Ok(model::Running {
                id: format!("claude-{key}"),
                key: key.into(),
                effort: effort.map(str::to_string),
                configured: None,
                replied: Some(key.into()),
            }),
            title: String::new(),
            movable,
        }
    }

    fn specs(c: &[Line]) -> Vec<&str> {
        c.iter().map(Line::value).collect()
    }

    /// Only what a switch would act on, and every entry one `taimux model`
    /// takes, the sessions at an effort nothing says included.
    #[test]
    fn the_models_to_move_off_are_the_ones_in_use() {
        let mut all = vec![
            on("fable-5-2", Some("high"), true),
            on("opus-5-5", Some("xhigh"), true),
            on("opus-5-5", Some("xhigh"), true),
            on("haiku-5-5", Some("low"), false), // a background session
        ];
        all.push(restart::OnModel {
            on: Err("no reply yet".into()),
            ..on("x", None, true)
        });
        let c = model_froms(&all);
        assert_eq!(specs(&c), ["opus-5-5/xhigh", "fable-5-2/high"]);
        assert_eq!(c[0].offers[0].1, "2 sessions");
        assert_eq!(c[1].offers[0].1, "1 session");
        assert_eq!((c[0].key, c[1].key), ('1', '2'));

        // at two efforts, or at one nothing says: the model alone reaches all
        all.push(on("opus-5-5", Some("max"), true));
        all.push(on("fable-5-2", None, true));
        let c = model_froms(&all);
        assert_eq!(
            specs(&c),
            [
                "opus-5-5/xhigh",
                "opus-5-5/max",
                "opus-5-5",
                "fable-5-2/high",
                "fable-5-2"
            ]
        );
        assert_eq!(c[2].offers[0].1, "3 sessions, at any effort");
        assert!(specs(&c).iter().all(|s| Spec::parse(s).is_ok()));
        assert!(model_froms(&[]).is_empty());
    }

    #[test]
    fn the_models_to_move_to_are_the_others_then_its_own_at_another_effort() {
        let known: Vec<String> = ["fable-5-2", "opus-5", "opus-5-5", "opus-5-6", "opus-5-6"]
            .map(String::from)
            .to_vec();
        let tos = |from: &str| model_tos(&Spec::parse(from).unwrap(), &known);
        let c = tos("opus-5-5/xhigh");
        assert_eq!(
            specs(&c),
            ["opus-5-6", "opus-5", "fable-5-2", "opus-5-5/max"]
        );
        let offers = |l: &Line| -> Vec<String> { l.offers.iter().map(|o| o.0.clone()).collect() };
        assert_eq!(
            offers(&c[0]),
            [
                "opus-5-6",
                "opus-5-6/low",
                "opus-5-6/medium",
                "opus-5-6/high",
                "opus-5-6/xhigh",
                "opus-5-6/max"
            ]
        );
        // the one it is at is no change, so it is not offered
        assert_eq!(
            offers(&c[3]),
            [
                "opus-5-5/low",
                "opus-5-5/medium",
                "opus-5-5/high",
                "opus-5-5/max"
            ]
        );
        // from the top there is only down, and at any effort they all are
        assert_eq!(tos("opus-5-5/max")[3].value(), "opus-5-5/xhigh");
        assert_eq!(tos("opus-5-5/low")[3].value(), "opus-5-5/medium");
        assert_eq!(tos("opus-5-5")[3].offers.len(), 5);
        let all = c.iter().flat_map(|l| &l.offers);
        assert!(all.into_iter().all(|(s, _)| Spec::parse(s).is_ok()));
        // never more than there are digits for
        let many: Vec<String> = (1..12).map(|n| format!("opus-4-{n}")).collect();
        let c = model_tos(&Spec::parse("opus-5-5").unwrap(), &many);
        assert_eq!((c.len(), c[8].key), (9, '9'));
    }
}
