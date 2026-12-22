//! Which model a claude session is on, at which effort, and the command line
//! that puts it on another.
//!
//! A session is moved by RESUMING it with `--model` and `--effort` rather than
//! by typing `/model` and `/effort` into it. Measured on 2.1.355, against a mock
//! API: `/model <id>` on a conversation with a warm cache opens a "Switch
//! model?" dialog, and both commands save what they were given as the default
//! for every new session, so moving ten sessions that way would answer ten
//! dialogs and rewrite the user's settings. The flags do neither.
//!
//! Three places say what a session is on, and which one is right depends on
//! when it was written:
//!
//! - **the transcript**: every reply carries the model and the effort it was
//!   made with, and `/model` and `/effort` leave a record of their own;
//! - **the flags** it was started with, in its argv or, for a background session,
//!   its job's record (`status::job_flags`), which outrank anything the
//!   transcript recorded before the process started: a session resumed on
//!   another model has not taken a turn on it yet, and reading its last reply
//!   would move it again. An alias, `opus`, is whatever the release running it
//!   says it is (see `alias`);
//! - **the settings**, for the effort alone. A plain `--resume` brings the model
//!   back and NOT the effort, which starts over at the model's own setting.

use crate::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The effort levels `--effort` takes, with the short forms accepted for each.
const EFFORTS: [(&str, &[&str]); 5] = [
    ("low", &["l"]),
    ("medium", &["m", "med"]),
    ("high", &["h"]),
    ("xhigh", &["xh"]),
    ("max", &["mx"]),
];

/// The families a single letter stands for, as in `O5.6`.
const FAMILIES: [(&str, &str); 5] = [
    ("o", "opus"),
    ("s", "sonnet"),
    ("h", "haiku"),
    ("f", "fable"),
    ("m", "mythos"),
];

/// Every effort level, lowest first.
pub fn efforts() -> impl Iterator<Item = &'static str> {
    EFFORTS.iter().map(|(full, _)| *full)
}

fn effort_of(s: &str) -> Option<&'static str> {
    let s = s.trim().to_lowercase();
    EFFORTS
        .iter()
        .find(|(full, short)| *full == s || short.contains(&s.as_str()))
        .map(|(full, _)| *full)
}

/// A model name in any of its spellings, as `opus-5-6`, with whatever followed
/// the version: `claude-opus-5-6`, `Opus 5.6 (1M context)`, `opus-5.6`, `O5.6`
/// and `claude-haiku-4-5-20251001` are each one model.
///
/// `None` when there is no version to compare: `opus` alone is whatever Claude
/// Code makes of it that day.
fn key_and_rest(name: &str) -> Option<(String, String)> {
    let low = name.trim().to_lowercase().replace([' ', '.', '_'], "-");
    // past a provider's prefix, `us.anthropic.claude-...`, when there is one
    let low = low.rsplit_once("claude-").map_or(low.as_str(), |(_, r)| r);
    let at = low
        .find(|c: char| !c.is_ascii_alphabetic())
        .filter(|at| *at > 0)?;
    let (family, mut rest) = low.split_at(at);
    let family = FAMILIES
        .iter()
        .find(|(short, _)| *short == family)
        .map_or(family, |(_, full)| *full);
    let mut key = family.to_string();
    loop {
        let part = rest.strip_prefix('-').unwrap_or(rest);
        let digits = part.bytes().take_while(u8::is_ascii_digit).count();
        // a longer run is a snapshot date, not a version
        if !(1..=2).contains(&digits) {
            break;
        }
        key.push('-');
        key.push_str(&part[..digits]);
        rest = &part[digits..];
    }
    (key != family).then(|| (key, rest.to_string()))
}

/// `key_and_rest`, for a name that is only being compared.
fn key_of(name: &str) -> Option<String> {
    key_and_rest(name).map(|(k, _)| k)
}

/// A model and maybe an effort, as typed: `O5.5/xh`, `opus-5-5/xhigh`,
/// `claude-opus-5-5`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    /// What `--model` is given.
    pub id: String,
    /// What it is compared by.
    pub key: String,
    pub effort: Option<String>,
}

impl Spec {
    pub fn parse(s: &str) -> Result<Spec, String> {
        // A slash can belong to the name, `anthropic/claude-opus-5-6`: only
        // what follows the model is an effort.
        let (name, effort) = match s.rsplit_once('/') {
            Some((m, e)) if !e.contains("claude") => {
                let level = effort_of(e).ok_or_else(|| {
                    format!("{:?} is not an effort: low, medium, high, xhigh or max", e)
                })?;
                (m, Some(level.to_string()))
            }
            _ => (s, None),
        };
        let name = name.trim();
        let (key, rest) = key_and_rest(name)
            .ok_or_else(|| format!("{:?} names no model version, as opus-5-6 or O5.6 do", name))?;
        // A full id is the user's to spell and goes through as it stands.
        // Anything shorter is completed, so it has to be understood whole.
        let id = if name.contains("claude-") {
            name.to_string()
        } else {
            match rest.trim_start_matches('-') {
                "" => format!("claude-{}", key),
                "[1m]" | "(1m)" | "(1m-context)" => format!("claude-{}[1m]", key),
                other => return Err(format!("{:?} in {:?} is not understood", other, name)),
            }
        };
        Ok(Spec { id, key, effort })
    }

    pub fn label(&self) -> String {
        match &self.effort {
            Some(e) => format!("{}/{}", self.key, e),
            None => self.key.clone(),
        }
    }
}

/// What a session is on now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub id: String,
    pub key: String,
    /// `None` when nothing says, which a session resumed without `--effort` is
    /// until its next reply, unless the settings name one for its model.
    pub effort: Option<String>,
    /// The effort the settings give its model, which is the one a resume with no
    /// `--effort` comes back at.
    pub configured: Option<String>,
    /// The model of its last reply, as `key` is spelled, which is the one a
    /// resume with no `--model` comes back on.
    pub replied: Option<String>,
}

impl Running {
    pub fn label(&self) -> String {
        format!("{}/{}", self.key, self.effort.as_deref().unwrap_or("?"))
    }

    /// `O5.6/xh`, for a row, where every column is the summary's loss. It is a
    /// spelling `Spec` reads, so what a row shows is what `taimux model` takes.
    /// An effort nothing says is left out.
    pub fn short(&self) -> String {
        let (family, version) = self.key.split_once('-').unwrap_or((&self.key, ""));
        let family = FAMILIES
            .iter()
            .find(|(_, full)| *full == family)
            .map_or(family.to_string(), |(letter, _)| letter.to_uppercase());
        let effort = EFFORTS
            .iter()
            .find(|(full, _)| self.effort.as_deref() == Some(full))
            .map_or(String::new(), |(_, short)| format!("/{}", short[0]));
        format!("{}{}{}", family, version.replace('-', "."), effort)
    }
}

/// The newest model and the newest effort a transcript records, each with when,
/// in epoch milliseconds. They are looked for apart, since `/effort` moves one
/// and leaves the other where it was.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub model: Option<(String, i64)>,
    pub effort: Option<(String, i64)>,
    /// The model of the last reply, which is not `model` once a `/model` has
    /// been typed after it. It is the one a resume goes back to.
    pub replied: Option<String>,
}

impl Recorded {
    fn whole(&self) -> bool {
        self.model.is_some() && self.effort.is_some() && self.replied.is_some()
    }
}

/// What one transcript line says of the model and the effort.
fn said(line: &str) -> (Option<String>, Option<String>) {
    const NOTHING: (Option<String>, Option<String>) = (None, None);
    // Cheap, and nearly every line stops here.
    let note = line.contains("<local-command-stdout>Set ");
    if !note && !line.contains("\"type\":\"assistant\"") {
        return NOTHING;
    }
    // Read at the top level only: a tool call's input can hold a `model` and an
    // `effort` of its own, the Agent tool's does.
    let top = json::top_level(line);
    if top.contains("\"isSidechain\":true") {
        return NOTHING; // a subagent's, which has a model of its own
    }
    let message = json::member(line, "message").unwrap_or_default();
    match json::field(&top, "type").as_str() {
        "assistant" => {
            let model = json::field(&json::top_level(message), "model");
            // `<synthetic>` is a line Claude Code wrote itself, an API error
            // for one, and says nothing of either.
            if key_of(&model).is_none() {
                return NOTHING;
            }
            let effort = effort_of(&json::field(&top, "effort")).map(str::to_string);
            (Some(model), effort)
        }
        "system" => said_by_command(&json::field(&top, "content")),
        "user" => {
            let text = json::field(&json::top_level(message), "content");
            if !text.is_empty() {
                return said_by_command(&text);
            }
            // Local commands can also ride on the prompt typed after them, a
            // text block each. A tool's result is a block of another type.
            let mut out = NOTHING;
            for block in json::objects(json::member(message, "content").unwrap_or_default()) {
                // `scan`, since the first "text" in one is the value of its type
                if json::field(block, "type") == "text" {
                    let (m, e) = said_by_command(&json::scan(block, "text").unwrap_or_default());
                    out = (m.or(out.0), e.or(out.1));
                }
            }
            out
        }
        _ => NOTHING,
    }
}

/// What `/model` or `/effort` printed when it took: ``Set model to `Opus 5.6`
/// and saved as...``, `Set effort level to max (this session only)...`.
fn said_by_command(text: &str) -> (Option<String>, Option<String>) {
    let Some(text) = text.strip_prefix("<local-command-stdout>") else {
        return (None, None);
    };
    if let Some(name) = text.strip_prefix("Set model to ") {
        // Bold, as the JSON escapes it, in the versions that print it so.
        let name = name
            .replace("\\u001b[1m", "")
            .replace("\\u001b[22m", "")
            .replace('`', "");
        let model = key_and_rest(&name).map(|(key, rest)| {
            let long = rest.trim_start_matches('-').starts_with("(1m");
            format!("claude-{}{}", key, if long { "[1m]" } else { "" })
        });
        return (model, None);
    }
    let effort = text
        .strip_prefix("Set effort level to ")
        .and_then(|r| r.split([' ', ':', '(']).next())
        .and_then(effort_of);
    (None, effort.map(str::to_string))
}

/// The newest of each in some transcript text.
pub fn recorded(text: &str) -> Recorded {
    let mut r = Recorded::default();
    for line in text.lines().rev() {
        let (model, effort) = said(line);
        if model.is_none() && effort.is_none() {
            continue;
        }
        let top = json::top_level(line);
        let Some(at) = crate::turn::epoch_ms(&json::field(&top, "timestamp")) else {
            continue;
        };
        // Of the records that name a model, only a reply is an assistant's.
        if r.replied.is_none() && json::field(&top, "type") == "assistant" {
            r.replied = model.clone();
        }
        r.model = r.model.or(model.map(|m| (m, at)));
        r.effort = r.effort.or(effort.map(|e| (e, at)));
        if r.whole() {
            break;
        }
    }
    r
}

/// `recorded`, from the end of a transcript, reading further back only when the
/// end holds neither: the steps `turn::last_event_in` takes, for its reasons.
///
/// Remembered by length for as long as this process runs, since the list asks
/// about every session once a second. One idle for hours is not read again, and
/// one that has grown is read over what was added, which matters most for a
/// transcript that never says an effort, an older Claude Code's: that one would
/// be read to its full reach every time.
fn recorded_in(path: &Path) -> Recorded {
    static SEEN: Mutex<BTreeMap<PathBuf, (u64, Recorded)>> = Mutex::new(BTreeMap::new());
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let before = SEEN
        .lock()
        .ok()
        .and_then(|s| s.get(path).cloned())
        .filter(|(was, _)| *was <= len);
    let r = match before {
        Some((was, r)) if was == len => return r,
        Some((was, old)) => {
            // From a little before, for a line that was half written then.
            let added = crate::turn::read_tail(path, len - was + crate::turn::TAIL);
            let new = recorded(&added.unwrap_or_default());
            Recorded {
                model: new.model.or(old.model),
                effort: new.effort.or(old.effort),
                replied: new.replied.or(old.replied),
            }
        }
        None => recorded_from_the_end(path, len),
    };
    if let Ok(mut s) = SEEN.lock() {
        s.insert(path.to_path_buf(), (len, r.clone()));
    }
    r
}

fn recorded_from_the_end(path: &Path, len: u64) -> Recorded {
    let mut r = Recorded::default();
    for max in [crate::turn::TAIL, 1024 * 1024, crate::turn::REACH] {
        r = recorded(&crate::turn::read_tail(path, max).unwrap_or_default());
        if r.whole() || max >= len {
            break;
        }
    }
    r
}

/// The value a flag has in an argv, as `--flag value` or `--flag=value`. The
/// last one, which is the one that counts.
fn flag<'a>(argv: &'a [String], name: &str) -> Option<&'a str> {
    argv.iter().enumerate().rev().find_map(|(i, a)| {
        if a == name {
            return argv.get(i + 1).map(String::as_str);
        }
        a.strip_prefix(name)?.strip_prefix('=')
    })
}

/// An argv with a flag set to one value, whatever it said before.
fn with_flag(argv: &[String], name: &str, value: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(argv.len() + 2);
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        if a == name {
            i += 2;
            continue;
        }
        if !a.strip_prefix(name).is_some_and(|r| r.starts_with('=')) {
            out.push(a.clone());
        }
        i += 1;
    }
    // An argv that could not be read stays one, for the caller to refuse.
    if !out.is_empty() {
        out.extend([name.to_string(), value.to_string()]);
    }
    out
}

/// What a session is on, from what its transcript recorded, the argv it runs
/// and when it started. `configured` is the effort the settings give a model, and
/// `alias` the model one without a version means to it.
pub fn running(
    r: &Recorded,
    argv: &[String],
    started_ms: i64,
    configured: &dyn Fn(&str) -> Option<String>,
    alias: &dyn Fn(&str) -> Option<String>,
) -> Option<Running> {
    let since = |x: &Option<(String, i64)>| {
        x.as_ref()
            .filter(|(_, at)| *at >= started_ms)
            .map(|(v, _)| v.clone())
    };
    let mut id = since(&r.model)
        .or_else(|| flag(argv, "--model").map(str::to_string))
        // Not `r.model`: a `/model` typed after the last reply went with the
        // process it was typed into. Measured on 2.1.355.
        .or_else(|| r.replied.clone())?;
    // `--model opus` and no reply since: which opus is not written anywhere, and
    // the last reply, from before, may well have been on another.
    if key_of(&id).is_none() {
        id = alias(&id)?;
    }
    let key = key_of(&id)?;
    let configured = configured(&format!("claude-{}", key));
    let effort = since(&r.effort)
        .or_else(|| {
            flag(argv, "--effort")
                .and_then(effort_of)
                .map(str::to_string)
        })
        .or_else(|| configured.clone());
    Some(Running {
        id,
        key,
        effort,
        configured,
        replied: r.replied.as_deref().and_then(key_of),
    })
}

/// The effort a settings file gives a model: `modelSettings.<id>.effortLevel`.
/// The top-level `effortLevel` is not read, since a session does not read it
/// either: measured on 2.1.355, with only that one at xhigh Opus 5.5 started at
/// its own medium.
fn configured(settings: &str, id: &str) -> Option<String> {
    let model = json::member(json::member(settings, "modelSettings")?, id)?;
    effort_of(&json::field(&json::top_level(model), "effortLevel")).map(str::to_string)
}

/// The models a settings file has settings for, by the key they are compared by:
/// the ones somebody here has used, whether or not a session is on one now.
fn models_in(settings: &str) -> Vec<String> {
    let known = json::member(settings, "modelSettings").unwrap_or_default();
    // Nested values gone, what is quoted is the names.
    let names = json::top_level(known);
    names
        .split('"')
        .skip(1)
        .step_by(2)
        .filter_map(key_of)
        .collect()
}

/// `models_in`, for the settings Claude Code reads here.
pub fn models_known() -> Vec<String> {
    let path = crate::conv::claude_dir().join("settings.json");
    models_in(&std::fs::read_to_string(path).unwrap_or_default())
}

/// What the session running as `pid` on this transcript is on.
pub fn of_session(transcript: &Path, pid: i32) -> Option<Running> {
    let settings = crate::conv::claude_dir().join("settings.json");
    let flags = crate::status::job_flags(pid).unwrap_or_else(|| crate::conv::argv_of(pid));
    running(
        &recorded_in(transcript),
        &flags,
        crate::proc::started_epoch(pid)?.saturating_mul(1000),
        &|id| configured(&std::fs::read_to_string(&settings).ok()?, id),
        &|name| {
            let exe = std::fs::read_link(format!("/proc/{}/exe", pid)).ok()?;
            crate::alias::model_of(&exe, name)
        },
    )
}

/// An argv that brings a session back on the model and at the effort it is on
/// now, rather than on what it was launched with or what a resume makes of it.
///
/// A resume goes back to the model of the last reply, so an argv that names none
/// is left naming none while that is the model the session is on. After a
/// `/model` with no reply since it is not, and the switch would be undone: two
/// sessions put on 5.6 that way were back on 5.5 after a restart. One that names
/// a model would undo it the same way. The effort is added because a resume
/// always drops it: a session put at max with `/effort` came back at its model's own level
/// after every restart. Not when the settings say the same, though, or the
/// session would be held at that level once they no longer did.
pub fn carry(argv: &[String], now: Option<&Running>) -> Vec<String> {
    let mut out = argv.to_vec();
    let Some(now) = now else {
        return out;
    };
    // An alias stays while it can still mean the model the session is on.
    let same = |m: &str| match key_of(m) {
        Some(k) => k == now.key,
        None => now.key.starts_with(&format!("{}-", m.to_lowercase())),
    };
    let resumed = match flag(argv, "--model") {
        Some(m) => same(m),
        None => now.replied.as_deref() == Some(now.key.as_str()),
    };
    if !resumed {
        out = with_flag(&out, "--model", &now.id);
    }
    if let Some(is) = &now.effort {
        let resumed = match flag(argv, "--effort") {
            Some(e) => effort_of(e),
            None => now.configured.as_deref(),
        };
        if resumed != Some(is.as_str()) {
            out = with_flag(&out, "--effort", is);
        }
    }
    out
}

/// Every session on one model, moved to another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    pub from: Spec,
    pub to: Spec,
}

/// Whether a switch is about a session.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// On the model being moved off.
    Move,
    /// On something else, or already where the switch would put it.
    Leave,
    /// On the model, at an effort nothing says, when the switch named one.
    EffortUnknown,
}

impl Switch {
    pub fn judge(&self, r: &Running) -> Verdict {
        if r.key != self.from.key {
            return Verdict::Leave;
        }
        if self.from.effort.is_some() {
            if r.effort.is_none() {
                return Verdict::EffortUnknown;
            }
            if r.effort != self.from.effort {
                return Verdict::Leave;
            }
        }
        if r.key == self.to.key && (self.to.effort.is_none() || self.to.effort == r.effort) {
            return Verdict::Leave;
        }
        Verdict::Move
    }

    /// The effort a session comes back at: the one asked for, else the one it
    /// is at, which has to be said because a resume does not bring it back.
    fn effort_for<'a>(&'a self, r: &'a Running) -> Option<&'a str> {
        self.to.effort.as_deref().or(r.effort.as_deref())
    }

    /// The argv that resumes a session on the new model.
    pub fn argv(&self, argv: &[String], r: &Running) -> Vec<String> {
        let out = with_flag(argv, "--model", &self.to.id);
        match self.effort_for(r) {
            Some(e) => with_flag(&out, "--effort", e),
            None => out,
        }
    }

    /// `opus-5-5/xhigh -> opus-5-6/xhigh`, for the plan.
    pub fn label(&self, r: &Running) -> String {
        format!(
            "{} -> {}/{}",
            r.label(),
            self.to.key,
            self.effort_for(r).unwrap_or("?")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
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

    // Real records, trimmed of the fields nothing here reads, in the key order
    // 2.1.355 writes them.
    fn reply(model: &str, effort: &str, at: &str) -> String {
        format!(
            r#"{{"parentUuid":"a","isSidechain":false,"message":{{"model":"{model}","id":"msg_1","type":"message","role":"assistant","content":[{{"type":"tool_use","name":"Agent","input":{{"model":"haiku","effort":"low"}}}}]}},"type":"assistant","effort":"{effort}","perTurnEffort":"{effort}","timestamp":"{at}"}}"#
        )
    }
    fn typed(out: &str, at: &str) -> String {
        format!(
            r#"{{"isSidechain":false,"type":"user","message":{{"role":"user","content":"<local-command-stdout>{out}</local-command-stdout>"}},"timestamp":"{at}"}}"#
        )
    }
    const T1: &str = "2026-12-22T07:20:51.228Z";
    const T2: &str = "2026-12-22T07:30:00.000Z";
    fn ms(t: &str) -> i64 {
        crate::turn::epoch_ms(t).unwrap()
    }
    fn unset(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn every_spelling_of_a_model_is_one_model() {
        for s in [
            "claude-opus-5-6",
            "claude-opus-5-6[1m]",
            "us.anthropic.claude-opus-5-6-v1:0",
            "Opus 5.6",
            "Opus 5.6 (1M context) (default)",
            "opus-5.6",
            "opus5.6",
            "O5.6",
        ] {
            assert_eq!(key_of(s).as_deref(), Some("opus-5-6"), "{s}");
        }
        assert_eq!(
            key_of("claude-haiku-4-5-20251001").as_deref(),
            Some("haiku-4-5")
        );
        // 5 is not 5.5, and an alias has no version to compare
        assert_eq!(key_of("claude-opus-5").as_deref(), Some("opus-5"));
        assert_eq!(key_of("opus"), None);
        assert_eq!(key_of("<synthetic>"), None);
        assert_eq!(key_of(""), None);
    }

    #[test]
    fn a_spec_is_read_as_the_status_line_or_the_api_spells_it() {
        let s = Spec::parse("O5.6/xh").unwrap();
        assert_eq!(
            (s.id.as_str(), s.key.as_str()),
            ("claude-opus-5-6", "opus-5-6")
        );
        assert_eq!(s.effort.as_deref(), Some("xhigh"));
        assert_eq!(s, Spec::parse("claude-opus-5-6/xhigh").unwrap());
        assert_eq!(Spec::parse("opus-5-6").unwrap().effort, None);
        assert_eq!(
            Spec::parse("O5.6[1M]/mx").unwrap().id,
            "claude-opus-5-6[1m]"
        );
        // a full id is passed on as it was typed
        let id = "anthropic/claude-opus-5-6-v1:0";
        assert_eq!(Spec::parse(id).unwrap().id, id);
    }

    #[test]
    fn a_row_shows_a_spelling_that_can_be_typed() {
        for (key, effort, short) in [
            ("opus-5-6", Some("xhigh"), "O5.6/xh"),
            ("fable-5-2", Some("max"), "F5.2/mx"),
            ("opus-5", Some("medium"), "O5/m"),
            ("haiku-4-5", None, "H4.5"),
            ("nova-1-0", Some("low"), "nova1.0/l"),
        ] {
            let r = on(key, effort);
            assert_eq!(r.short(), short);
            let s = Spec::parse(short).unwrap();
            assert_eq!((s.key.as_str(), s.effort.as_deref()), (key, effort));
        }
    }

    /// The second read of a transcript that has grown looks at what was added
    /// and keeps what it knew, and one replaced by a shorter one is read anew.
    #[test]
    fn a_transcript_that_grew_is_read_over_what_was_added() {
        let dir = std::env::temp_dir().join(format!("taimux-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("t.jsonl");
        let first = format!("{}\n", reply("claude-opus-5-5", "high", T1));
        std::fs::write(&f, &first).unwrap();
        assert_eq!(recorded_in(&f), recorded(&first));
        let more = format!("{first}{}\n", typed("Set effort level to max (this", T2));
        std::fs::write(&f, &more).unwrap();
        let r = recorded_in(&f);
        assert_eq!(r.model.unwrap().0, "claude-opus-5-5");
        assert_eq!(r.effort.unwrap().0, "max");
        std::fs::write(&f, "{}\n").unwrap();
        assert_eq!(recorded_in(&f), Recorded::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every session on the model gets this string, so a typo is refused rather
    /// than completed into an id no API answers to.
    #[test]
    fn a_spec_not_understood_whole_is_refused() {
        assert!(Spec::parse("O5.6/xhh").unwrap_err().contains("xhh"));
        assert!(Spec::parse("opus").unwrap_err().contains("version"));
        assert!(Spec::parse("O5.6x").is_err());
        assert!(Spec::parse("").is_err());
        assert!(Spec::parse("/xh").is_err());
    }

    /// The reply's own, not the ones its tool call was given.
    #[test]
    fn a_reply_says_its_model_and_effort() {
        let r = recorded(&reply("claude-opus-5-5", "xhigh", T1));
        assert_eq!(r.model, Some(("claude-opus-5-5".into(), ms(T1))));
        assert_eq!(r.effort, Some(("xhigh".into(), ms(T1))));
    }

    #[test]
    fn a_switch_typed_since_the_last_reply_is_newer() {
        let old = reply("claude-opus-5-5", "xhigh", T1);
        let r = recorded(&format!(
            "{old}\n{}",
            typed(
                "Set model to `Opus 5.6 (1M context)` and saved as your default for new sessions",
                T2
            )
        ));
        assert_eq!(r.model, Some(("claude-opus-5-6[1m]".into(), ms(T2))));
        assert_eq!(r.effort, Some(("xhigh".into(), ms(T1))));

        let bold = r"Set model to \u001b[1mOpus 5.6\u001b[22m and saved as your default";
        let r = recorded(&format!("{old}\n{}", typed(bold, T2)));
        assert_eq!(r.model, Some(("claude-opus-5-6".into(), ms(T2))));

        let r = recorded(&format!(
            "{old}\n{}",
            typed(
                "Set effort level to max (this session only): Maximum capability",
                T2
            )
        ));
        assert_eq!(r.model, Some(("claude-opus-5-5".into(), ms(T1))));
        assert_eq!(r.effort, Some(("max".into(), ms(T2))));

        // one that changed nothing says nothing
        let kept = format!("{old}\n{}", typed("Kept model as `Opus 5.6`", T2));
        assert_eq!(recorded(&kept), recorded(&old));
    }

    /// The other two shapes a local command is written in.
    #[test]
    fn a_switch_is_read_from_a_system_record_and_from_a_text_block() {
        let system = format!(
            r#"{{"isSidechain":false,"type":"system","subtype":"local_command","content":"<local-command-stdout>Set model to Opus 5.6 and saved</local-command-stdout>","timestamp":"{T2}"}}"#
        );
        assert_eq!(recorded(&system).model.unwrap().0, "claude-opus-5-6");
        let block = |kind: &str, key: &str| {
            format!(
                r#"{{"isSidechain":false,"type":"user","message":{{"role":"user","content":[{{"type":"{kind}","{key}":"<local-command-stdout>Set model to Opus 5.6 and saved</local-command-stdout>"}}]}},"timestamp":"{T2}"}}"#
            )
        };
        assert_eq!(
            recorded(&block("text", "text")).model.unwrap().0,
            "claude-opus-5-6"
        );
        // a tool that printed the same words switched nothing
        assert_eq!(
            recorded(&block("tool_result", "content")),
            Recorded::default()
        );
    }

    #[test]
    fn a_subagent_and_a_synthetic_reply_say_nothing_of_the_session() {
        let side = reply("claude-haiku-4-5", "low", T2)
            .replace("\"isSidechain\":false", "\"isSidechain\":true");
        assert_eq!(recorded(&side), Recorded::default());
        assert_eq!(
            recorded(&reply("<synthetic>", "low", T2)),
            Recorded::default()
        );
    }

    /// What makes a second run find nothing to do: a session just moved has
    /// taken no turn on its new model, and its last reply names the old one.
    #[test]
    fn the_argv_outranks_a_reply_from_before_the_process() {
        let r = recorded(&reply("claude-opus-5-5", "high", T1));
        let argv = v(&["claude", "--model", "claude-opus-5-6", "--effort=xhigh"]);
        assert_eq!(
            running(&r, &argv, ms(T2), &unset, &unset),
            Some(Running {
                replied: Some("opus-5-5".into()),
                ..on("opus-5-6", Some("xhigh"))
            })
        );
        // and a reply since the process started outranks the argv
        assert_eq!(
            running(&r, &argv, ms(T1) - 1, &unset, &unset),
            Some(on("opus-5-5", Some("high")))
        );
    }

    /// A plain resume brings the model back and not the effort.
    #[test]
    fn a_resumed_session_keeps_its_model_and_takes_the_configured_effort() {
        let r = recorded(&reply("claude-opus-5-5", "max", T1));
        let argv = v(&["claude", "--resume", "/t.jsonl"]);
        assert_eq!(
            running(&r, &argv, ms(T2), &unset, &unset),
            Some(on("opus-5-5", None))
        );
        let settings =
            r#"{"effortLevel":"low","modelSettings":{"claude-opus-5-5":{"effortLevel":"xhigh"}}}"#;
        assert_eq!(
            running(&r, &argv, ms(T2), &|id| configured(settings, id), &unset),
            Some(Running {
                configured: Some("xhigh".into()),
                ..on("opus-5-5", Some("xhigh"))
            })
        );
    }

    #[test]
    fn the_models_with_settings_are_named() {
        let s = r#"{"model":"opus","modelSettings":{"claude-opus-5-5":{"effortLevel":"xhigh"},"claude-fable-5-2":{"x":{"y":1}}}}"#;
        assert_eq!(models_in(s), ["opus-5-5", "fable-5-2"]);
        assert!(models_in(r#"{"model":"claude-opus-5-5"}"#).is_empty());
        assert!(models_in("").is_empty());
    }

    #[test]
    fn a_session_nothing_is_known_of_is_no_answer() {
        assert_eq!(
            running(&Recorded::default(), &v(&["claude"]), 0, &unset, &unset),
            None
        );
        // an alias moves, so the last reply does not say what it means now
        let r = recorded(&reply("claude-opus-5-5", "high", T1));
        let argv = v(&["claude", "--model", "opus"]);
        assert_eq!(running(&r, &argv, ms(T2), &unset, &unset), None);
    }

    /// Found on a background session last on 5.5, whose worker was put on a
    /// release that takes `opus` for 5.6: its row went on saying 5.5.
    #[test]
    fn an_alias_is_what_the_release_running_it_says() {
        let r = recorded(&reply("claude-opus-5-5", "high", T1));
        let flags = v(&["--name", "x", "--model", "opus"]);
        let says = |a: &str| (a == "opus").then(|| "claude-opus-5-6[1m]".to_string());
        let on = |start| running(&r, &flags, start, &unset, &says).unwrap();
        assert_eq!(
            (on(ms(T2)).key.as_str(), on(ms(T2)).effort),
            ("opus-5-6", None)
        );
        // a reply since it started knows better, and nobody is asked
        assert_eq!(on(ms(T1) - 1).key, "opus-5-5");
    }

    #[test]
    fn a_switch_takes_the_sessions_on_its_model_and_no_other() {
        let sw = |a: &str, b: &str| Switch {
            from: Spec::parse(a).unwrap(),
            to: Spec::parse(b).unwrap(),
        };
        let s = sw("O5.5/xh", "O5.6/xh");
        assert_eq!(s.judge(&on("opus-5-5", Some("xhigh"))), Verdict::Move);
        assert_eq!(s.judge(&on("opus-5-5", Some("max"))), Verdict::Leave);
        assert_eq!(s.judge(&on("opus-5-5", None)), Verdict::EffortUnknown);
        assert_eq!(s.judge(&on("opus-5-6", Some("xhigh"))), Verdict::Leave);
        assert_eq!(s.judge(&on("opus-5", Some("xhigh"))), Verdict::Leave);
        // no effort named: any
        let any = sw("O5.5", "O5.6");
        assert_eq!(any.judge(&on("opus-5-5", None)), Verdict::Move);
        // the effort alone, and nothing for a session already there
        let up = sw("O5.6", "O5.6/max");
        assert_eq!(up.judge(&on("opus-5-6", Some("xhigh"))), Verdict::Move);
        assert_eq!(up.judge(&on("opus-5-6", Some("max"))), Verdict::Leave);
    }

    #[test]
    fn a_moved_session_is_resumed_on_the_new_model() {
        let sw = Switch {
            from: Spec::parse("O5.5").unwrap(),
            to: Spec::parse("O5.6").unwrap(),
        };
        let argv = v(&["claude", "--model=claude-opus-5-5", "--verbose"]);
        // the effort it is at is said, or the resume would drop it
        assert_eq!(
            sw.argv(&argv, &on("opus-5-5", Some("max"))),
            v(&[
                "claude",
                "--verbose",
                "--model",
                "claude-opus-5-6",
                "--effort",
                "max"
            ])
        );
        assert_eq!(
            sw.label(&on("opus-5-5", Some("max"))),
            "opus-5-5/max -> opus-5-6/max"
        );
        // an argv that could not be read is not made into one that could
        assert!(sw.argv(&[], &on("opus-5-5", None)).is_empty());
    }

    #[test]
    fn a_replayed_argv_names_the_model_the_session_is_on() {
        let argv = v(&["claude", "--model", "claude-opus-5-6", "--effort", "xhigh"]);
        assert_eq!(
            carry(&argv, Some(&on("fable-5-2", Some("high")))),
            v(&["claude", "--model", "claude-fable-5-2", "--effort", "high"])
        );
        // still true, unknown, or an alias that still fits: as it was
        assert_eq!(carry(&argv, Some(&on("opus-5-6", None))), argv);
        assert_eq!(carry(&argv, None), argv);
        let alias = v(&["claude", "--model", "opus"]);
        assert_eq!(carry(&alias, Some(&on("opus-5-6", None))), alias);
    }

    /// `/model` typed after the last reply: on the new one while this process
    /// lives, on the old one after a plain resume, and named by a restart so that
    /// it is not.
    #[test]
    fn a_switch_with_no_reply_since_is_carried_or_lost() {
        let r = recorded(&format!(
            "{}\n{}",
            reply("claude-opus-5-5", "high", T1),
            typed("Set model to `Opus 5.6` and saved as your default", T2)
        ));
        assert_eq!(r.replied.as_deref(), Some("claude-opus-5-5"));
        let argv = v(&["claude", "--resume", "/t.jsonl"]);
        let on = |start| running(&r, &argv, start, &unset, &unset).unwrap();
        let live = on(ms(T1) - 1);
        assert_eq!(live.key, "opus-5-6");
        assert_eq!(
            flag(&carry(&argv, Some(&live)), "--model"),
            Some("claude-opus-5-6")
        );
        // resumed since, with nothing said of it
        let after = on(ms(T2) + 1);
        assert_eq!(after.key, "opus-5-5");
        assert_eq!(flag(&carry(&argv, Some(&after)), "--model"), None);
    }

    /// The model comes back by itself and is not named. The effort does not, and
    /// is, unless the settings would give the same.
    #[test]
    fn a_replayed_argv_carries_an_effort_a_resume_would_drop() {
        let argv = v(&["claude", "--verbose"]);
        let maxed = v(&["claude", "--verbose", "--effort", "max"]);
        let mut now = on("opus-5-6", Some("max"));
        assert_eq!(carry(&argv, Some(&now)), maxed);
        now.configured = Some("xhigh".into());
        assert_eq!(carry(&argv, Some(&now)), maxed);
        now.configured = Some("max".into());
        assert_eq!(carry(&argv, Some(&now)), argv);
        // a flag it was launched with outranks the settings, so it is corrected
        // even to what they say
        assert_eq!(
            carry(&v(&["claude", "--effort", "low"]), Some(&now)),
            v(&["claude", "--effort", "max"])
        );
    }
}
