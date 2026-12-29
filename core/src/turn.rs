//! What a transcript says about the turn a session is on.
//!
//! The hook line is the primary reading, and it has one hole no hook can fill:
//! **an interrupt fires nothing.** `Stop` does not run when the user stopped the
//! turn (the hooks reference says so, and a probe against 2.1.280 confirmed it
//! three ways: Esc part way through a reply, Esc on a permission prompt, and not
//! even an `idle_prompt` notification a minute later), so the line goes on
//! reading `run`, or `input`, until the next prompt is typed. Across twelve
//! transcripts over two days that was about fifty turns, each one a session the
//! list called working after it had been told to stop.
//!
//! The transcript records it at once and in a fixed shape, so the reader asks it
//! one question: which is the newest record that opened or closed a turn, and when
//! was it written? Set against the hook line's own mtime, that says which of the
//! two knows more. `state::correct` makes that call; this only reads.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// A record that opens or closes a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A turn opened by a prompt somebody typed. That also runs
    /// `UserPromptSubmit`, so this only matters when that hook's line is missing.
    Prompt,
    /// The user stopped the turn. Nothing else, anywhere, says so.
    Interrupt,
    /// The turn ran to its end, an API error included: Claude writes the same
    /// duration record either way.
    Over,
}

/// What one transcript line says about the turn, if anything.
///
/// Matched on the exact serialisation Claude writes rather than parsed, the same
/// trade the rest of this crate makes, and each shape was checked against real
/// transcripts before it was trusted:
///
/// - an **interrupt** is a user record whose message OPENS with
///   `[Request interrupted by user` (`]`, or ` for tool use]` when a tool was
///   refused or cancelled). Anchored on the message itself, because a tool
///   result carries a content array of its own, serialised exactly the same way,
///   and a session reading transcripts puts the phrase in one;
/// - a **prompt** is one somebody typed, `"origin":{"kind":"human"}`. Slash
///   commands, their output, a compaction summary and a message queued behind a
///   running tool carry no origin, and none of them opens a turn. Nor, reliably,
///   does a `task-notification`: a background task killed by a restart is
///   reported into the resumed conversation and nothing answers it, which is how
///   a session idle for five hours first read as working here. The ones that do
///   open a turn run `UserPromptSubmit` like a typed prompt, so the line has them
///   already;
/// - the **end** of a turn is the `stop_hook_summary` or `turn_duration` system
///   record, the second written after an API error too.
///
/// A sidechain record belongs to a subagent, not to the turn on screen.
pub fn event_of(line: &str) -> Option<Event> {
    if line.contains("\"isSidechain\":true") {
        return None;
    }
    match crate::json::field(line, "type").as_str() {
        "user" => {
            if line.contains(
                "\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"[Request interrupted by user",
            ) || line.contains("\"message\":{\"role\":\"user\",\"content\":\"[Request interrupted by user")
            {
                Some(Event::Interrupt)
            } else if line.contains("\"origin\":{\"kind\":\"human\"") {
                Some(Event::Prompt)
            } else {
                None
            }
        }
        "system" => match crate::json::field(line, "subtype").as_str() {
            "turn_duration" | "stop_hook_summary" => Some(Event::Over),
            _ => None,
        },
        _ => None,
    }
}

/// The newest turn event in some transcript text, with when it was written, in
/// epoch milliseconds.
///
/// `None` when the text holds none, which a long turn's tail legitimately can:
/// the prompt is then further back than was read. So can a resumed session's,
/// which is why `last_event_in` reads further back when this says `None`.
pub fn last_event(text: &str) -> Option<(Event, i64)> {
    text.lines().rev().find_map(|line| {
        let ev = event_of(line)?;
        let at = epoch_ms(&crate::json::field(line, "timestamp"))?;
        Some((ev, at))
    })
}

/// How much of a transcript's end is read first. The records this looks for are
/// small and sit at the very end when they matter for the state: an interrupt is
/// the last thing a stopped turn writes, and a turn's closing pair is its last
/// two.
pub const TAIL: u64 = 64 * 1024;

/// How far back a transcript is read, at most, when its tail holds no turn
/// event: one more read at 1 MB, then one at this.
///
/// The state reading seldom needs it, since anything further back is older than
/// the tail, but when the session last said something does, and the tail is not
/// always where that is. **Every resume appends a few KB of bookkeeping**
/// (`cost-state`, `last-prompt`, `custom-title`, `mode`, `permission-mode` and
/// the like, none with a timestamp), so a session
/// restarted a few dozen times has its last 64 KB filled with nothing else, and
/// a turn that ran long and then never closed (a session killed mid-turn) has
/// its prompt further back than that too. With no turn found, the time fell
/// back to the hook line's mtime, which the resume had just rewritten, and
/// every such row jumped to the top of the by-date list on each restart: three
/// of twelve on one morning's restart (2.1.340). Across 832 transcripts on that
/// host, the deepest last turn event sat 2.5 MB back and the median of those past
/// 64 KB at 340 KB, so 1 MB settles most and this settles all of them. Only a
/// transcript with no turn in it at all, a headless `-p` session's, pays for
/// the whole reach, and no pane shows one.
pub const REACH: u64 = 8 * 1024 * 1024;

/// The last `max` bytes of a file, from the first whole line in them.
pub fn read_tail(path: &Path, max: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf).ok()?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    // A window that starts mid-file starts mid-line, and possibly mid-character.
    // Both are confined to the partial first line, which goes.
    if start > 0 {
        match text.find('\n') {
            Some(i) => {
                text.drain(..=i);
            }
            None => return Some(String::new()),
        }
    }
    Some(text)
}

/// The newest turn event in the transcript at `path`: its last 64 KB, and
/// further back, up to `REACH`, only when those hold none.
///
/// Each step reads its whole window again rather than only what lies before the
/// last one. The windows are page cache, and the second step is rare: a
/// transcript whose tail has a turn in it, nearly every one, costs exactly what
/// it did.
pub fn last_event_in(path: &Path) -> Option<(Event, i64)> {
    newest_in(path, last_event)
}

/// When the conversation in the transcript at `path` last said something, in
/// epoch milliseconds: what a PAST conversation, or a background one, is dated by.
///
/// Not the file's own mtime, which every resume moves by appending its
/// bookkeeping (see `REACH`) with nothing said: of 829 conversations on one host,
/// 450 were dated over an hour late by it and 238 over a day, one that ended in
/// September reading as yesterday's.
///
/// That is `last_turn_in` with the replies counted too, because a past
/// conversation can have ended without closing its turn (killed part way, or run
/// headless, which records no turn at all), and its last reply is then the last
/// thing it said. No other record will do: a resume does write some with a date
/// on them, the report of a background task it killed and the placeholder reply
/// `replied_at` skips.
pub fn last_said_in(path: &Path) -> Option<i64> {
    dated_in(path, true)
}

/// When a turn of the conversation at `path` last opened or closed, or somebody
/// last spoke in one, in epoch milliseconds: what a LIVE session is dated by.
///
/// **A turn a schedule opened does not count.** A session keeping a daily watch
/// (`CronCreate`, `/loop`) wakes itself, looks, and goes back to its prompt, and
/// dated by that it sorted second of fifteen every morning, six days after
/// anyone had last spoken to it. What it asks while it is at it does count, being
/// `Own::asked_at`'s to say, and so does whatever it is answered: the turn is
/// somebody's from there on.
pub fn last_turn_in(path: &Path) -> Option<i64> {
    dated_in(path, false)
}

/// What one line says about whose turn it is and when, for `dated`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// Somebody spoke: a prompt, a message queued behind a running tool, an
    /// answer to a question, an interrupt, or another session's message. The
    /// turn is theirs from here on.
    Spoken(i64),
    /// Somebody typed a slash command. A turn it opens is theirs, but most open
    /// none (`/model`, `/compact`, `/exit`) and say nothing, so it has no date to
    /// give: a session is left where it was by one.
    Command,
    /// A schedule opened a turn.
    Scheduled(i64),
    /// A turn ended or, where replies count, the model replied in one.
    Ended(i64),
}

/// The mark on one line, if any.
///
/// A background task reporting back, and Claude Code carrying a turn on by
/// itself, open turns too and are no mark at all: they go on with whatever was
/// running, so the turn stays whoever's that was.
fn mark_of(line: &str, replies: bool) -> Option<Mark> {
    if line.contains("\"isSidechain\":true") {
        return None;
    }
    let at = || epoch_ms(&crate::json::field(line, "timestamp"));
    match event_of(line) {
        Some(Event::Over) => return at().map(Mark::Ended),
        Some(Event::Prompt | Event::Interrupt) => return at().map(Mark::Spoken),
        None => {}
    }
    if replies {
        if let Some(t) = replied_at(line) {
            return Some(Mark::Ended(t));
        }
    }
    if line.contains("\"type\":\"user\"") {
        // First, since a schedule can run a slash command.
        if line.contains("\"turnOrigin\":\"scheduled\"") {
            return at().map(Mark::Scheduled);
        }
        let spoken = ["human", "peer", "sdk"]
            .iter()
            .any(|who| line.contains(&format!("\"turnOrigin\":\"{}\"", who)))
            || line.contains("\"origin\":{\"kind\":\"peer\"")
            || (line.contains("\"toolUseResult\":{") && line.contains("\"answers\":{"));
        if spoken {
            return at().map(Mark::Spoken);
        }
        return line
            .contains("\"content\":\"<command-")
            .then_some(Mark::Command);
    }
    let queued = line.contains("\"type\":\"queued_command\"")
        && (line.contains("\"origin\":{\"kind\":\"human\"")
            || line.contains("\"origin\":{\"kind\":\"peer\""));
    if queued {
        at().map(Mark::Spoken)
    } else {
        None
    }
}

/// When some transcript text last said something, read from its end: `Ok` once
/// the turn that said it is known to be somebody's, `Err` with the best guess
/// where the text starts before saying whose it was.
///
/// The guess is the end of the oldest turn in it, which nothing says was a
/// schedule's, or failing that when the oldest scheduled one opened: nobody has
/// spoken since then at least.
fn dated(text: &str, replies: bool) -> Result<i64, Option<i64>> {
    let (mut end, mut oldest) = (None, None);
    for line in text.lines().rev() {
        match mark_of(line, replies) {
            Some(Mark::Spoken(at)) => return Ok(end.unwrap_or(at)),
            Some(Mark::Command) => {
                if let Some(at) = end {
                    return Ok(at);
                }
            }
            Some(Mark::Ended(at)) => end = end.or(Some(at)),
            Some(Mark::Scheduled(at)) => (end, oldest) = (None, Some(at)),
            None => {}
        }
    }
    Err(end.or(oldest))
}

fn dated_in(path: &Path, replies: bool) -> Option<i64> {
    let guess = std::cell::Cell::new(None);
    newest_in(path, |text| match dated(text, replies) {
        Ok(at) => Some(at),
        Err(at) => {
            guess.set(at);
            None
        }
    })
    .or(guess.get())
}

/// When this line was written, if it is a reply of the model's in the
/// conversation itself, in epoch milliseconds.
///
/// `<synthetic>` is the model Claude Code names on a reply it wrote itself, `No
/// response requested.` above all, which a resume appends to a turn that was
/// cut off. The date is the LAST one on the line: the record's own comes after
/// its message, and a tool call in that can carry a `timestamp` of its own.
fn replied_at(line: &str) -> Option<i64> {
    if !line.contains("\"type\":\"assistant\"")
        || line.contains("\"isSidechain\":true")
        || line.contains("\"model\":\"<synthetic>\"")
    {
        return None;
    }
    let (_, at) = line.rsplit_once("\"timestamp\":\"")?;
    epoch_ms(at.split('"').next()?)
}

/// What `find` makes of the end of the file at `path`: its last 64 KB, and
/// further back, up to `REACH`, only when it finds nothing in those.
fn newest_in<T>(path: &Path, find: impl Fn(&str) -> Option<T>) -> Option<T> {
    let len = std::fs::metadata(path).ok()?.len();
    for max in [TAIL, 1024 * 1024, REACH] {
        if let Some(found) = find(&read_tail(path, max)?) {
            return Some(found);
        }
        if max >= len {
            break; // that read was the whole file
        }
    }
    None
}

/// An ISO 8601 UTC timestamp to epoch milliseconds, which is all claude writes:
/// `2026-09-02T01:23:45.678Z`.
///
/// Hand-rolled rather than shelling to `date -d`, which is what bash did per
/// pane. Only the shape claude actually emits is accepted, with or without the
/// fraction; anything else reads as "no answer", and every caller treats that as
/// not-evidence rather than as busy.
pub fn epoch_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let n = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (h, mi, sec) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    // The fraction, to the millisecond: `.678Z` is 678, `.6Z` is 600.
    let mut ms = 0;
    if b.get(19) == Some(&b'.') {
        let digits: String = s[20..].chars().take_while(|c| c.is_ascii_digit()).collect();
        let three: String = digits.chars().chain("000".chars()).take(3).collect();
        ms = three.parse::<i64>().ok()?;
    }
    Some((days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + sec) * 1000 + ms)
}

/// Days since 1970-01-01 for a civil date. Howard Hinnant's algorithm, which is
/// exact for every date and has no calendar table to get wrong.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real records, trimmed of the fields nothing here reads. The shapes, and the
    // ORDER of their keys, are what 2.1.280 writes.
    const TYPED: &str = r#"{"parentUuid":null,"isSidechain":false,"promptId":"p1","type":"user","message":{"role":"user","content":"Write a story. No tools."},"uuid":"u1","timestamp":"2026-09-22T21:30:34.222Z","permissionMode":"default","origin":{"kind":"human"},"promptSource":"typed","turnOrigin":"human"}"#;
    const NOTIFIED: &str = r#"{"isSidechain":false,"type":"user","message":{"role":"user","content":"<task-notification>\n<task-id>b1</task-id>"},"timestamp":"2026-09-22T16:53:07.499Z","origin":{"kind":"task-notification"},"promptSource":"system"}"#;
    const SCHEDULED: &str = r#"{"isSidechain":false,"type":"user","message":{"role":"user","content":"Watch task wakeup"},"isMeta":true,"timestamp":"2026-09-22T10:00:00.000Z","promptSource":"system","turnOrigin":"scheduled"}"#;
    const STOPPED: &str = r#"{"parentUuid":"a","isSidechain":false,"promptId":"p1","type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]},"uuid":"u2","timestamp":"2026-09-22T21:30:37.289Z","interruptedMessageId":"msg_1"}"#;
    const REFUSED: &str = r#"{"isSidechain":false,"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]},"timestamp":"2026-09-22T21:35:10.000Z"}"#;
    const SUMMARY: &str = r#"{"parentUuid":"b","isSidechain":false,"type":"system","subtype":"stop_hook_summary","hookCount":1,"timestamp":"2026-09-22T21:31:20.975Z"}"#;
    const DURATION: &str = r#"{"parentUuid":"c","isSidechain":false,"type":"system","subtype":"turn_duration","durationMs":16582,"timestamp":"2026-09-22T21:31:20.977Z"}"#;

    #[test]
    fn each_turn_record_is_recognised() {
        assert_eq!(event_of(TYPED), Some(Event::Prompt));
        assert_eq!(event_of(STOPPED), Some(Event::Interrupt));
        assert_eq!(event_of(REFUSED), Some(Event::Interrupt));
        assert_eq!(event_of(SUMMARY), Some(Event::Over));
        assert_eq!(event_of(DURATION), Some(Event::Over));
    }

    #[test]
    fn a_notification_or_a_wakeup_is_not_taken_for_a_prompt() {
        // Written into a resumed conversation for a background task the restart
        // killed, and never answered: taking it for a prompt made a session five
        // hours idle read as working. The ones that do open a turn fire
        // `UserPromptSubmit` of their own.
        assert_eq!(event_of(NOTIFIED), None);
        assert_eq!(event_of(SCHEDULED), None);
    }

    #[test]
    fn records_that_open_no_turn_are_not_prompts() {
        // A tool result, a slash command, a compaction summary, and a message
        // queued behind a running tool (delivered with the result, mid-turn).
        for l in [
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t1","type":"tool_result","content":"ok"}]},"timestamp":"2026-09-22T21:00:00.000Z"}"#,
            r#"{"type":"user","message":{"role":"user","content":"<command-name>/model</command-name>"},"timestamp":"2026-09-22T21:00:00.000Z"}"#,
            r#"{"type":"user","message":{"role":"user","content":"This session is being continued from a previous conversation"},"isCompactSummary":true,"timestamp":"2026-09-22T21:00:00.000Z"}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t2","type":"tool_result","content":"x"},{"type":"text","text":"and draft a reply"}]},"timestamp":"2026-09-22T21:00:00.000Z"}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"done"}],"stop_reason":"end_turn"},"timestamp":"2026-09-22T21:00:00.000Z"}"#,
            r#"{"type":"system","subtype":"away_summary","timestamp":"2026-09-22T21:00:00.000Z"}"#,
        ] {
            assert_eq!(event_of(l), None, "{l}");
        }
    }

    #[test]
    fn quoting_the_interrupt_phrase_is_not_an_interrupt() {
        // A session grepping transcripts prints the phrase in a tool result. Its
        // content opens with the result, so the anchor does not reach it.
        let l = r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t3","type":"tool_result","content":[{"type":"text","text":"[Request interrupted by user]"}]}]},"timestamp":"2026-09-22T21:00:00.000Z"}"#;
        assert_eq!(event_of(l), None);
    }

    #[test]
    fn a_subagents_records_say_nothing_about_the_turn_on_screen() {
        let l = TYPED.replace("\"isSidechain\":false", "\"isSidechain\":true");
        assert_eq!(event_of(&l), None);
    }

    #[test]
    fn the_newest_event_wins_and_carries_its_time() {
        let t = [
            TYPED,
            SUMMARY,
            DURATION,
            TYPED,
            STOPPED,
            r#"{"type":"last-prompt"}"#,
        ]
        .join("\n");
        assert_eq!(
            last_event(&t),
            Some((
                Event::Interrupt,
                epoch_ms("2026-09-22T21:30:37.289Z").unwrap()
            ))
        );
        assert_eq!(last_event(TYPED).map(|(e, _)| e), Some(Event::Prompt));
        assert_eq!(last_event("{}\n{\"type\":\"assistant\"}"), None);
    }

    #[test]
    fn a_tail_starts_at_its_first_whole_line() {
        let dir = std::env::temp_dir().join(format!("taimux-turn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("t.jsonl");
        std::fs::write(&f, "first line\nsecond line\nthird\n").unwrap();
        assert_eq!(
            read_tail(&f, 1000).as_deref(),
            Some("first line\nsecond line\nthird\n")
        );
        // 15 bytes back lands inside "second line": that line goes, whole
        assert_eq!(read_tail(&f, 15).as_deref(), Some("third\n"));
        assert_eq!(read_tail(&dir.join("absent"), 10), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// When a past conversation last said something: its last reply, where no turn
    /// was closed after it, and nothing a resume writes on its own.
    #[test]
    fn a_conversation_is_dated_by_its_last_reply_or_turn_event() {
        let dir = std::env::temp_dir().join(format!("taimux-said-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("t.jsonl");
        let said = |lines: &[&str]| {
            std::fs::write(&f, lines.join("\n")).unwrap();
            last_said_in(&f)
        };
        let at = |t: &str| epoch_ms(t);
        // a reply, whose tool call carries a date of its own before the record's
        let reply = r#"{"isSidechain":false,"message":{"model":"claude-opus-5-6","role":"assistant","content":[{"type":"tool_use","input":{"timestamp":"2020-01-01T00:00:00.000Z"}}]},"type":"assistant","timestamp":"2026-09-22T21:40:00.000Z"}"#;
        let resumed = r#"{"isSidechain":false,"message":{"model":"<synthetic>","role":"assistant","content":[{"type":"text","text":"No response requested."}]},"type":"assistant","timestamp":"2026-12-22T09:00:00.000Z"}"#;
        let killed = NOTIFIED.replace("2026-09-22T16:53:07.499Z", "2026-12-22T09:00:00.000Z");
        let aside = reply
            .replace("\"isSidechain\":false", "\"isSidechain\":true")
            .replace("21:40", "23:59");
        // killed part way: the reply is later than the prompt that opened the turn
        assert_eq!(
            said(&[TYPED, reply, r#"{"type":"cost-state"}"#]),
            at("2026-09-22T21:40:00.000Z")
        );
        // …and resumed since, which says nothing
        assert_eq!(
            said(&[TYPED, reply, &aside, resumed, &killed]),
            at("2026-09-22T21:40:00.000Z")
        );
        // closed properly, the end of the turn
        assert_eq!(said(&[TYPED, DURATION]), at("2026-09-22T21:31:20.977Z"));
        // nothing said at all: the caller falls back to the file's own date
        assert_eq!(said(&[r#"{"type":"mode"}"#, &killed]), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A turn a schedule opened moves nothing, however many of them there have
    /// been, and neither does the background task it started reporting back.
    /// Whatever somebody says to it makes the turn theirs.
    #[test]
    fn a_scheduled_run_does_not_date_the_session() {
        let on = |l: &str, day: u32| {
            let i = l.rfind("\"timestamp\":\"").unwrap() + 13;
            format!("{}2026-10-{:02}{}", &l[..i], day, &l[i + 10..])
        };
        let day = |d: u32, t: &str| Ok(epoch_ms(&format!("2026-10-{d:02}T{t}Z")).unwrap());
        let of = |lines: &[String]| dated(&lines.join("\n"), false);
        // 2.1.358: what a cron wakes a session with, and a question answered
        let woken = r#"{"parentUuid":"a","isSidechain":false,"promptId":"p","type":"user","message":{"role":"user","content":"Daily watcher"},"isMeta":true,"uuid":"u","timestamp":"2026-09-22T09:47:00.572Z","permissionMode":"auto","promptSource":"system","turnOrigin":"scheduled"}"#;
        let answer = r#"{"isSidechain":false,"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"ok","tool_use_id":"t"}]},"uuid":"u","timestamp":"2026-09-22T09:50:00.000Z","toolUseResult":{"questions":[],"answers":{"Which?":"this"}}}"#;
        let queued = r#"{"isSidechain":false,"attachment":{"type":"queued_command","prompt":"and this","origin":{"kind":"human"}},"type":"attachment","uuid":"u","timestamp":"2026-09-22T09:50:00.000Z"}"#;
        let command = r#"{"isSidechain":false,"type":"user","message":{"role":"user","content":"<command-name>/simplify</command-name>"},"uuid":"u","timestamp":"2026-09-22T09:50:00.000Z"}"#;
        let peer = r#"{"isSidechain":false,"type":"user","message":{"role":"user","content":"Another Claude session sent a message"},"isMeta":true,"uuid":"u","timestamp":"2026-09-22T09:50:00.000Z","origin":{"kind":"peer"},"turnOrigin":"peer"}"#;
        let (asked, over) = (on(TYPED, 1), on(DURATION, 1));
        let spoken = day(1, "21:31:20.977");

        assert_eq!(of(&[asked.clone(), over.clone()]), spoken);
        // three mornings of it, the last one waking again for its own task
        let mut t = vec![asked.clone(), over.clone()];
        for d in 2..5 {
            t.extend([on(woken, d), on(SUMMARY, d), on(DURATION, d)]);
        }
        t.extend([on(NOTIFIED, 4), on(DURATION, 4)]);
        assert_eq!(of(&t), spoken);
        // …and while the next one is still running
        t.push(on(woken, 5));
        assert_eq!(of(&t), spoken);
        // spoken to during it, by whatever means, it is that and then its end
        for said in [answer, queued, peer, STOPPED] {
            let mut t = t.clone();
            t.push(on(said, 5));
            let at = crate::json::field(&on(said, 5), "timestamp");
            assert_eq!(of(&t), Ok(epoch_ms(&at).unwrap()), "{said}");
            t.push(on(DURATION, 5));
            assert_eq!(of(&t), day(5, "21:31:20.977"), "{said}");
        }
        // a slash command says nothing by itself, and the turn it opens counts
        let mut c = t.clone();
        c.push(on(command, 5));
        assert_eq!(of(&c), spoken);
        c.push(on(DURATION, 5));
        assert_eq!(of(&c), day(5, "21:31:20.977"));
        assert_eq!(of(&[asked.clone(), over.clone(), on(command, 5)]), spoken);
        // a task reporting back to a turn somebody opened still counts
        assert_eq!(
            of(&[asked, over, on(NOTIFIED, 2), on(DURATION, 2)]),
            day(2, "21:31:20.977")
        );
        // not far enough back to tell: a guess, which a deeper read replaces
        assert_eq!(
            of(&[on(DURATION, 1), on(woken, 2), on(DURATION, 2)]),
            Err(spoken.ok())
        );
        assert_eq!(
            of(&[on(woken, 2), on(DURATION, 2), on(woken, 3)]),
            Err(day(2, "09:47:00.572").ok())
        );
        assert_eq!(of(&["{}".to_string()]), Err(None));
    }

    /// What a resume appends, a dozen times over: a tail with no turn in it. The
    /// turn before it is found all the same, and not the resume's own time.
    #[test]
    fn a_turn_behind_a_tail_of_resume_bookkeeping_is_still_found() {
        let dir = std::env::temp_dir().join(format!("taimux-deep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("t.jsonl");
        let cost = format!(
            "{}\n",
            r#"{"type":"cost-state","pad":"PAD"}"#.replace("PAD", &"x".repeat(1000))
        );
        let bookkeeping = cost.repeat(3 * TAIL as usize / cost.len());
        std::fs::write(&f, format!("{}\n{}\n{}", TYPED, DURATION, bookkeeping)).unwrap();
        assert_eq!(
            last_event(&read_tail(&f, TAIL).unwrap()),
            None,
            "the tail alone has none"
        );
        assert_eq!(
            last_event_in(&f),
            Some((Event::Over, epoch_ms("2026-09-22T21:31:20.977Z").unwrap()))
        );
        // and a transcript with no turn anywhere still says so
        let g = dir.join("none.jsonl");
        std::fs::write(&g, format!("{}\n{}", NOTIFIED, bookkeeping)).unwrap();
        assert_eq!(last_event_in(&g), None);
        assert_eq!(last_event_in(&dir.join("absent")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_timestamp_becomes_epoch_milliseconds() {
        assert_eq!(epoch_ms("2026-09-02T01:23:45.678Z"), Some(1788312225678));
        assert_eq!(epoch_ms("2026-09-02T01:23:45Z"), Some(1788312225000));
        assert_eq!(epoch_ms("2026-09-02T01:23:45.6Z"), Some(1788312225600));
        assert_eq!(epoch_ms("1970-01-01T00:00:00Z"), Some(0));
        // a leap day, which a hand-rolled calendar is where it goes wrong
        assert_eq!(epoch_ms("2024-02-29T00:00:00Z"), Some(1709164800000));
    }

    #[test]
    fn an_unparseable_timestamp_is_no_answer() {
        assert_eq!(epoch_ms(""), None);
        assert_eq!(epoch_ms("yesterday"), None);
        assert_eq!(epoch_ms("2026-09-02 01:23:45"), None);
        assert_eq!(epoch_ms("2026-13-02T01:23:45Z"), None);
    }
}
