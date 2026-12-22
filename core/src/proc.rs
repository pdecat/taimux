//! The pane scan, without forking.
//!
//! The bash version pays `ps -eo tty=,pid=,pgid=,tpgid=,args=` plus an awk pass
//! for every list build, and a list build happens on a timer for every open
//! picker. Reading `/proc` directly costs no process at all, which is most of
//! the point of having a daemon.

use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

/// One process that owns its terminal: it is in the foreground process group of
/// some tty, which is what makes it "the thing in front" of a tmux pane.
#[derive(Debug, Clone, PartialEq)]
pub struct Foreground {
    pub tty: String,
    pub pid: i32,
    pub argv: String,
}

/// `pts/N` for a tty, or None for anything that is not a pseudo-terminal.
///
/// `tty_nr` in `/proc/<pid>/stat` is the kernel's `new_encode_dev`, not a device
/// number you can print: the minor is SPLIT, its low byte at bits 0-7 and the
/// rest at bits 20+, with the major wedged between them at bits 8-19. Reading it
/// as a plain number, or assuming the minor is contiguous, gives the wrong tty
/// for any pts above 255, which is a machine with a lot of panes open. Only major
/// 136 (UNIX98 pts) matters here, since a tmux pane is always a pts, and 0 means
/// the process has no controlling terminal at all.
pub fn tty_name(tty_nr: i64) -> Option<String> {
    if tty_nr == 0 {
        return None;
    }
    let major = (tty_nr >> 8) & 0xfff;
    let minor = (tty_nr & 0xff) | ((tty_nr >> 12) & 0xfff00);
    if major == 136 {
        Some(format!("pts/{}", minor))
    } else {
        None
    }
}

/// The fields of `/proc/<pid>/stat` this needs: (pgrp, tty_nr, tpgid).
///
/// Field 2 is the executable name in parentheses and it may contain both spaces
/// and parentheses, so the only safe split is at the LAST `)`. Splitting on
/// whitespace from the left is the classic way to misparse this file.
pub fn parse_stat(stat: &str) -> Option<(i64, i64, i64)> {
    let close = stat.rfind(')')?;
    let rest = stat.get(close + 1..)?;
    let f: Vec<&str> = rest.split_whitespace().collect();
    // After the comm field `rest` starts at field 3 (state), so the fields wanted
    // (pgrp 5, tty_nr 7, tpgid 8) sit at offsets 2, 4 and 5.
    let pgrp = f.get(2)?.parse().ok()?;
    let tty_nr = f.get(4)?.parse().ok()?;
    let tpgid = f.get(5)?.parse().ok()?;
    Some((pgrp, tty_nr, tpgid))
}

/// The shells a pane is opened on, by the name argv[0] gives them.
const SHELLS: [&str; 6] = ["sh", "bash", "dash", "zsh", "ksh", "fish"];

fn shell_name(argv: &[String]) -> Option<&str> {
    let arg0 = argv.first()?;
    let base = arg0
        .rsplit('/')
        .next()
        .unwrap_or(arg0)
        .trim_start_matches('-');
    SHELLS.contains(&base).then_some(base)
}

/// The shell's name when this argv is a shell running a command string (`-c`,
/// alone or in a cluster such as `-lc`), which exits when the command does.
/// A login or interactive shell (`-bash`, `bash`, `zsh -l`) is not one.
///
/// Here rather than in `restart`, its first user, because resuming a past
/// conversation into the pane it ran in asks the same question the other way
/// round: whether the shell there is one that stays.
pub fn command_shell(argv: &[String]) -> Option<String> {
    let base = shell_name(argv)?;
    argv[1..]
        .iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('c'))
        .then(|| base.to_string())
}

/// Whether this argv is a shell that stays: a login or interactive one, which
/// takes typed commands, as opposed to one started to run a command string or
/// a script.
///
/// A script matters as much as `-c`: `bash ./watch.sh` runs it without job
/// control, so the script holds the terminal's foreground group exactly as an
/// idle prompt would, and only the argv tells the two apart. So every argument
/// has to be an option, bar the file `--rcfile` and `--init-file` name.
pub fn shell_that_stays(argv: &[String]) -> bool {
    if shell_name(argv).is_none() || command_shell(argv).is_some() {
        return false;
    }
    let mut args = argv[1..].iter();
    while let Some(a) = args.next() {
        if a == "--rcfile" || a == "--init-file" {
            args.next();
        } else if !a.starts_with('-') && !a.starts_with('+') {
            return false;
        }
    }
    true
}

/// A process's foreground process group on its terminal, off `/proc`.
pub fn tpgid_of(pid: i32) -> Option<i64> {
    let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid)).ok()?;
    parse_stat(&stat).map(|(_, _, tpgid)| tpgid)
}

/// When the process started, in clock ticks since boot: field 22 of its stat,
/// as written there. A pid is reused, a start time on top of it is not, which is
/// what lets a file named after a pid be checked against the process now
/// holding it.
pub fn start_time(stat: &str) -> Option<&str> {
    let rest = stat.get(stat.rfind(')')? + 1..)?;
    // field 3 is the first after the comm, so field 22 is offset 19
    rest.split_whitespace().nth(19)
}

/// When a process started, in epoch seconds: its start time over the kernel's
/// clock rate, plus the boot time `/proc/stat` gives as `btime`. The rate is
/// taken as 100 Hz, which `USER_HZ` is on every Linux taimux runs on; a second
/// either way is well inside what the callers compare it against.
pub fn started_epoch(pid: i32) -> Option<i64> {
    let stat = fs::read_to_string(format!("/proc/{}/stat", pid)).ok()?;
    let ticks: i64 = start_time(&stat)?.parse().ok()?;
    let btime: i64 = fs::read_to_string("/proc/stat")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()?;
    Some(btime + ticks / 100)
}

/// What a child just started prints, given `input` to read, or None when it
/// fails or is not done within `limit`, at which it is killed. Its output is
/// read as it comes, or one bigger than a pipe would never finish.
pub fn said(mut child: Child, input: &str, limit: Duration) -> Option<String> {
    if let Some(mut to) = child.stdin.take() {
        let _ = to.write_all(input.as_bytes());
        // and closed, which is what tells it there is no more
    }
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let deadline = Instant::now() + limit;
    let ok = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let text = reader.join().ok()?;
    ok.then_some(text)
}

/// argv as one space-joined line, tabs flattened so it survives a TSV row.
pub fn read_argv(pid: i32) -> Option<String> {
    let raw = fs::read(format!("/proc/{}/cmdline", pid)).ok()?;
    if raw.is_empty() {
        return None;
    }
    let joined: Vec<String> = raw
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).replace('\t', " "))
        .collect();
    if joined.is_empty() {
        None
    } else {
        Some(joined.join(" "))
    }
}

/// Every process in the foreground group of a pts, which is the same set the
/// bash version selects with `$3 == $4` on pgid and tpgid.
///
/// The whole group is kept rather than just its leader: a resident launcher
/// (rses, npx, npm, uv) can lead the group while the agent runs as its child, so
/// keying off the leader alone would miss the agent entirely.
pub fn foreground_map() -> Vec<Foreground> {
    let mut out = Vec::new();
    let dir = match fs::read_dir("/proc") {
        Ok(d) => d,
        Err(_) => return out,
    };
    for entry in dir.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let pid: i32 = match name.parse() {
            Ok(p) => p,
            Err(_) => continue,
        };
        let stat = match fs::read_to_string(Path::new("/proc").join(&*name).join("stat")) {
            Ok(s) => s,
            Err(_) => continue, // it exited between readdir and here, which is normal
        };
        let (pgrp, tty_nr, tpgid) = match parse_stat(&stat) {
            Some(v) => v,
            None => continue,
        };
        if pgrp != tpgid {
            continue; // not the foreground group of its terminal
        }
        let tty = match tty_name(tty_nr) {
            Some(t) => t,
            None => continue,
        };
        if let Some(argv) = read_argv(pid) {
            out.push(Foreground { tty, pid, argv });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kernel's own new_encode_dev, so the tests build what /proc really
    /// prints instead of asserting against my reading of it.
    fn encode(major: i64, minor: i64) -> i64 {
        (minor & 0xff) | (major << 8) | ((minor & !0xff) << 12)
    }

    #[test]
    fn pts_devices_decode_to_their_name() {
        assert_eq!(tty_name(encode(136, 110)), Some("pts/110".into()));
        assert_eq!(tty_name(encode(136, 0)), Some("pts/0".into()));
    }

    #[test]
    fn a_minor_above_255_survives_the_split_encoding() {
        // the case that catches reading tty_nr as a contiguous number
        assert_eq!(tty_name(encode(136, 261)), Some("pts/261".into()));
        assert_eq!(tty_name(encode(136, 4095)), Some("pts/4095".into()));
    }

    #[test]
    fn a_process_with_no_terminal_has_no_tty() {
        assert_eq!(tty_name(0), None);
    }

    #[test]
    fn non_pts_terminals_are_ignored() {
        assert_eq!(tty_name((4 << 8) | 1), None); // tty1, a real console
    }

    #[test]
    fn stat_is_parsed_past_the_comm_field() {
        // pid comm state ppid pgrp session tty_nr tpgid ...
        let s = "1234 (bash) S 1 1234 1234 34816 1234 4194304 0 0";
        assert_eq!(parse_stat(s), Some((1234, 34816, 1234)));
    }

    /// Field 22 off a real line (claude's, 2026-10-03), past a comm that would
    /// shift every field if it were split on whitespace.
    #[test]
    fn the_start_time_is_field_22() {
        let s = "145337 (claude) S 66559 145337 66559 34874 145337 4194560 1271817 0 1 0 \
                 61417 10861 0 0 20 0 21 0 260099474 74880266240 145466";
        assert_eq!(start_time(s), Some("260099474"));
        let odd = s.replace("(claude)", "(a ) b)");
        assert_eq!(start_time(&odd), Some("260099474"));
        assert_eq!(start_time("1 (x) S 1"), None);
    }

    #[test]
    fn a_comm_containing_spaces_and_parens_does_not_break_it() {
        // This is why the split is at the LAST ')' and not on whitespace.
        let s = "77 (weird ) name) S 1 99 99 34816 42 0";
        assert_eq!(parse_stat(s), Some((99, 34816, 42)));
    }

    #[test]
    fn a_truncated_stat_line_is_refused_rather_than_guessed() {
        assert_eq!(parse_stat("1234 (bash) S 1"), None);
        assert_eq!(parse_stat("no parens here"), None);
    }
}

/// The direct children of a pid.
///
/// A `/proc` walk rather than `pgrep -P`, which is what the bash restart paid per
/// poll while waiting for a session to come back: forty polls, half a second
/// apart, per pane.
pub fn children_of(parent: i32) -> Vec<i32> {
    let mut out = Vec::new();
    if parent <= 0 {
        return out;
    }
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let name = e.file_name();
        let Some(pid) = name.to_str().and_then(|s| s.parse::<i32>().ok()) else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{}/stat", pid)) else {
            continue;
        };
        // The comm field can hold spaces and parens, so the fields after it are
        // counted from the LAST ')'. Same rule as parse_stat above, and the same
        // reason it exists.
        let Some(close) = stat.rfind(')') else {
            continue;
        };
        let after: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        // state, ppid, ...
        if after.get(1).and_then(|p| p.parse::<i32>().ok()) == Some(parent) {
            out.push(pid);
        }
    }
    out.sort_unstable();
    out
}

#[cfg(test)]
mod children_tests {
    use super::*;

    /// This process's parent has this process as a child, which is the only
    /// assertion available without spawning something.
    #[test]
    fn a_process_is_its_parents_child() {
        let me = std::process::id() as i32;
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", me)).expect("stat");
        let close = stat.rfind(')').expect("comm");
        let ppid: i32 = stat[close + 1..]
            .split_whitespace()
            .nth(1)
            .and_then(|p| p.parse().ok())
            .expect("ppid");
        assert!(children_of(ppid).contains(&me));
    }

    #[test]
    fn nothing_is_a_child_of_a_nonsense_pid() {
        assert!(children_of(0).is_empty());
        assert!(children_of(-1).is_empty());
    }

    #[test]
    fn a_shell_that_stays_is_told_from_one_running_a_command() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(shell_that_stays(&a(&["-bash"])));
        assert!(shell_that_stays(&a(&["/usr/bin/zsh", "-l"])));
        assert!(shell_that_stays(&a(&["fish"])));
        assert!(!shell_that_stays(&a(&[
            "sh",
            "-c",
            "command claude --resume x"
        ])));
        assert!(!shell_that_stays(&a(&["bash", "-lc", "x"])));
        assert!(!shell_that_stays(&a(&["claude", "--resume", "x"])));
        // a script keeps the foreground group just as a prompt does
        assert!(!shell_that_stays(&a(&["bash", "./watch.sh"])));
        assert!(!shell_that_stays(&a(&["/bin/sh", "-e", "x.sh"])));
        assert!(shell_that_stays(&a(&["bash", "--rcfile", "/tmp/rc", "-i"])));
        assert!(!shell_that_stays(&[]));
    }
}
