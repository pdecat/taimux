//! Background sessions no pane shows: agent view's jobs, running or parked.
//!
//! Claude Code's agent view runs a conversation as a **job**: a worker process
//! (`claude bg-spare`) while it works, nothing at all once it has parked itself
//! `blocked` on an answer. A pane shows one only while something attaches to it
//! (`claude attach <id>`, or a client whose conversation was moved into it), so
//! the rest were invisible to the picker. Worse, a job with no pane has a
//! transcript and no pane, which is exactly what a past conversation looks like,
//! so the past list offered it, and Enter there resumed a conversation agent
//! view still owns, branching it.
//!
//! Asked of `claude agents --json`, the documented interface, which lists the
//! jobs agent view counts as active (running or blocked, not done, stopped or
//! failed) and, for one with a worker, that worker's pid and status. Which of
//! them a pane shows is the pane scan's to say: each local row carries the job
//! its pane shows in an eleventh field (see `panes::list_rows`), so the picker
//! leaves those out without reading a single screen twice.

use std::collections::HashSet;
use std::path::PathBuf;

use crate::json;

/// The id prefix of a row of this list: `bg:<job id>`, as `dead:` is a past
/// row's. Nothing here is a pane, and every reader of a row id checks for this
/// before taking what is left of a colon for a host.
pub const PREFIX: &str = "bg:";

/// One background session agent view reports as active.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Job {
    /// The job id, the one `claude attach` and `claude respawn` take.
    pub id: String,
    /// The conversation it writes. Not always the job id's prefix: a job that
    /// resumed a conversation runs under that conversation's id.
    pub session_id: String,
    pub cwd: String,
    pub name: String,
    /// The job's own state: `blocked` for one parked on an answer.
    pub state: String,
    /// What its worker says it is doing, where one runs: `busy`, `waiting`,
    /// `idle`.
    pub status: String,
    /// Its worker, or 0 for a job with none running.
    pub pid: i32,
    /// When it started, in epoch milliseconds.
    pub started_at: i64,
}

/// Whether this list exists at all: on unless `TAIMUX_DETACHED=0`, and off
/// with the rest of the session-file reading when `TAIMUX_CLAUDE_STATUS=0`.
pub fn enabled() -> bool {
    crate::env::on("TAIMUX_DETACHED") && crate::env::on("TAIMUX_CLAUDE_STATUS")
}

fn jobs_dir() -> PathBuf {
    crate::conv::claude_dir().join("jobs")
}

/// Whether the list could ever hold anything here: turned on, and agent view
/// has run a job on this machine at least once. Where it never has, the stop
/// would only ever be one more empty list to Tab past.
pub fn possible() -> bool {
    enabled() && jobs_dir().is_dir()
}

/// Every background session agent view reports as active.
///
/// Asked only where a job was ever recorded: with no `jobs` directory there
/// can be no job, and a machine that never ran one, or a test fixture pointing
/// `CLAUDE_CONFIG_DIR` at a few transcripts, then never runs the CLI at all.
/// The answer is the one `status` caches for ten seconds, so the past list and
/// this one share a run.
pub fn active() -> Vec<Job> {
    if !enabled() || !jobs_dir().is_dir() {
        return Vec::new();
    }
    crate::status::agents_cached()
        .map(|t| parse(&t))
        .unwrap_or_default()
}

/// The background entries of a `claude agents --json` listing. An entry with
/// an id that could not be passed to a shell as it stands is left out, since
/// attaching it means typing that id.
pub fn parse(text: &str) -> Vec<Job> {
    json::objects(text)
        .into_iter()
        .map(json::top_level)
        .filter(|t| json::scan(t, "kind").as_deref() == Some("background"))
        .filter_map(|t| {
            let id = json::scan(&t, "id").filter(|id| typable(id))?;
            Some(Job {
                session_id: json::scan(&t, "sessionId").unwrap_or_default(),
                cwd: json::scan(&t, "cwd").unwrap_or_default(),
                name: json::scan(&t, "name").unwrap_or_default(),
                state: json::scan(&t, "state").unwrap_or_default(),
                status: json::scan(&t, "status").unwrap_or_default(),
                pid: json::number(&t, "pid").map_or(0, |p| p as i32),
                started_at: json::number(&t, "startedAt").unwrap_or(0),
                id,
            })
        })
        .collect()
}

/// An id that can be typed into a shell as it stands: a job id is eight hex
/// digits, and anything else means the listing says something this does not
/// understand.
fn typable(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The job id a row id names, or None for any other row.
pub fn split_id(id: &str) -> Option<&str> {
    id.strip_prefix(PREFIX).filter(|j| typable(j))
}

/// The active job a row names, as the listing has it now.
pub fn find(job: &str) -> Option<Job> {
    active().into_iter().find(|j| j.id == job)
}

/// The conversations active jobs write, by session id, which the past list
/// leaves out: a job is not past, and resuming its conversation there would
/// branch it.
pub fn active_sessions() -> HashSet<String> {
    active()
        .into_iter()
        .filter(|j| !j.session_id.is_empty())
        .map(|j| j.session_id)
        .collect()
}

impl Job {
    /// The transcript it writes: where Claude Code puts one for its directory,
    /// else wherever a file of that id is, since a job keeps the project it was
    /// created in.
    pub fn transcript(&self) -> Option<PathBuf> {
        if self.session_id.is_empty() || self.session_id.contains('/') {
            return None;
        }
        if !self.cwd.is_empty() {
            let p =
                crate::conv::project_dir_for(&self.cwd).join(format!("{}.jsonl", self.session_id));
            if p.is_file() {
                return Some(p);
            }
        }
        crate::conv::transcript_by_id(&self.session_id)
    }

    /// The state its row shows. A job with a worker is what that worker says;
    /// one parked `blocked` has none, and is waiting on an answer, which is
    /// what agent view lists it for.
    pub fn row_state(&self) -> &'static str {
        match self.status.as_str() {
            "busy" => "run",
            "waiting" => "input",
            "idle" => "idle",
            _ if self.state == "blocked" => "input",
            _ => "unknown",
        }
    }
}

/// What the job last said about where it stands, off its own record
/// (`~/.claude/jobs/<id>/state.json`, its `detail`): for a parked one, what it
/// is waiting for. Not documented, so only ever shown, never acted on.
pub fn detail(job: &str) -> Option<String> {
    if !typable(job) {
        return None;
    }
    let text = std::fs::read_to_string(jobs_dir().join(job).join("state.json")).ok()?;
    json::scan(&json::top_level(&text), "detail").filter(|d| !d.trim().is_empty())
}

/// The rows of every active job no pane shows, newest first, in the fields a
/// pane row has:
///   `bg:<job> \t <age> \t cwd \t claude \t version \t state \t - \t name \t last \t - \t - \t model \t transcript`
///
/// `shown` holds the job ids the pane scan found on screen somewhere. The age
/// stands where a pane's label would, as a past row's does, and `last` is when
/// it last said something, in milliseconds, for ctrl-s: not when its transcript
/// was last written, which a respawn does with nothing said (see
/// `turn::last_said_in`). One that has said nothing yet goes by when it was
/// started. The transcript
/// is a field no other row has, for the search: see `indexed`.
pub fn rows(jobs: &[Job], shown: &HashSet<String>, now: i64) -> String {
    let mut prober = crate::version::Prober::new();
    let mut out: Vec<(i64, String)> = Vec::new();
    for j in jobs.iter().filter(|j| !shown.contains(&j.id)) {
        let tr = j.transcript();
        let last = tr
            .as_ref()
            .and_then(|p| crate::turn::last_said_in(p))
            .unwrap_or(j.started_at);
        // Only a worker has a version to report: a parked job runs nothing,
        // and attaching it starts whichever release agent view runs then.
        let ver = if j.pid > 0 {
            let argv = crate::conv::argv_of(j.pid).join(" ");
            crate::panes::running(j.pid, "claude", &argv, &mut prober).unwrap_or_default()
        } else {
            String::new()
        };
        // Nor a model, for the same reason.
        let model = (j.pid > 0)
            .then(|| crate::model::of_session(tr.as_ref()?, j.pid))
            .flatten()
            .map_or("-".to_string(), |r| r.short());
        let title = if j.name.is_empty() {
            "(no name)"
        } else {
            &j.name
        };
        out.push((
            last,
            format!(
                "{}{}\t{}\t{}\tclaude\t{}\t{}\t-\t{}\t{}\t-\t-\t{}\t{}\n",
                PREFIX,
                j.id,
                crate::index::age(last / 1000, now),
                if j.cwd.is_empty() { "?" } else { &j.cwd },
                ver,
                j.row_state(),
                title.replace('\t', " "),
                last,
                model,
                tr.map_or("-".to_string(), |p| p.display().to_string())
            ),
        ));
    }
    out.sort_by_key(|(last, _)| std::cmp::Reverse(*last));
    out.into_iter().map(|(_, l)| l).collect()
}

/// Each of this list's rows with the id its text is indexed under, as
/// `(row id, index id)`.
///
/// On no pane, a job's conversation is indexed as every other conversation on no
/// pane is, under its past id, so its row has to be told where to look. Before
/// it was, no background session could be found by what was said in it: this
/// list looked under the row's own id, where nothing is ever filed, and the past
/// list, which has the text, leaves these conversations out.
pub fn indexed(rows: &str) -> Vec<(String, String)> {
    rows.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let tr = f.get(12).filter(|t| !t.is_empty() && **t != "-")?;
            Some((f[0].to_string(), crate::index::past_id("claude", tr)))
        })
        .collect()
}

/// The job ids the rows of a pane scan say their panes show: the eleventh
/// field of a local row (see `panes::list_rows`). Another host's rows never
/// carry it, and `-` is a pane showing no job.
pub fn shown(tsv: &str) -> HashSet<String> {
    tsv.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let job = *f.get(10)?;
            (f[0].starts_with('%') && job != "-" && !job.is_empty()).then(|| job.to_string())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = r#"[
  {
    "id": "d26c9184",
    "cwd": "/w/ha-bert",
    "kind": "background",
    "startedAt": 1782925117926,
    "sessionId": "d26c9184-df27-4dd4-8b3d-05258f831377",
    "name": "ha-bert: Debug a freeze",
    "state": "blocked"
  },
  {
    "id": "858ab0b3",
    "cwd": "/w/litellm",
    "kind": "background",
    "pid": 4242,
    "status": "idle",
    "startedAt": 1786000000000,
    "sessionId": "0f1e2d3c-0000-4000-8000-000000000000",
    "name": "litellm: failed mcp",
    "state": "running"
  },
  {
    "pid": 77,
    "kind": "interactive",
    "sessionId": "11111111-0000-4000-8000-000000000000",
    "cwd": "/w",
    "status": "busy"
  },
  {
    "id": "$(rm -rf ~)",
    "kind": "background",
    "sessionId": "x",
    "state": "blocked"
  }
]"#;

    /// Only the background entries, each with what its row needs, and never
    /// one whose id could not be typed as it stands.
    #[test]
    fn the_listing_gives_the_background_jobs() {
        let jobs = parse(LISTING);
        assert_eq!(
            jobs.iter().map(|j| j.id.as_str()).collect::<Vec<_>>(),
            ["d26c9184", "858ab0b3"]
        );
        assert_eq!((jobs[0].pid, jobs[0].state.as_str()), (0, "blocked"));
        assert_eq!(jobs[0].name, "ha-bert: Debug a freeze");
        assert_eq!((jobs[1].pid, jobs[1].status.as_str()), (4242, "idle"));
        assert_eq!(jobs[1].session_id, "0f1e2d3c-0000-4000-8000-000000000000");
    }

    /// A parked job is waiting on an answer; one with a worker is what that
    /// worker says, and a status this does not know is not guessed at.
    #[test]
    fn a_row_shows_what_the_job_is_doing() {
        let job = |state: &str, status: &str| Job {
            state: state.into(),
            status: status.into(),
            ..Job::default()
        };
        assert_eq!(job("blocked", "").row_state(), "input");
        assert_eq!(job("running", "busy").row_state(), "run");
        assert_eq!(job("running", "waiting").row_state(), "input");
        assert_eq!(job("running", "idle").row_state(), "idle");
        assert_eq!(job("running", "compacting").row_state(), "unknown");
    }

    /// A row id names its job, and nothing else does: not a pane, not a past
    /// row, not one whose id could not be typed.
    #[test]
    fn a_row_id_names_its_job() {
        assert_eq!(split_id("bg:d26c9184"), Some("d26c9184"));
        assert_eq!(split_id("%4"), None);
        assert_eq!(split_id("dead:claude:/x.jsonl"), None);
        assert_eq!(split_id("bg:a b"), None);
        assert_eq!(split_id("bg:"), None);
    }

    /// A job a pane shows has no row of its own, and the rest come newest
    /// first, with no version for a job that runs no worker.
    #[test]
    fn the_rows_leave_out_what_a_pane_shows() {
        let jobs = vec![
            Job {
                id: "aaaaaaaa".into(),
                state: "blocked".into(),
                name: "older".into(),
                started_at: 1_000_000,
                ..Job::default()
            },
            Job {
                id: "bbbbbbbb".into(),
                state: "blocked".into(),
                name: "newer".into(),
                started_at: 2_000_000,
                ..Job::default()
            },
            Job {
                id: "cccccccc".into(),
                state: "blocked".into(),
                name: "on a pane".into(),
                started_at: 3_000_000,
                ..Job::default()
            },
        ];
        let shown: HashSet<String> = ["cccccccc".to_string()].into();
        let rows = rows(&jobs, &shown, 4_000);
        let f: Vec<Vec<&str>> = rows.lines().map(|l| l.split('\t').collect()).collect();
        assert_eq!(f.len(), 2);
        assert_eq!((f[0][0], f[0][7]), ("bg:bbbbbbbb", "newer"));
        assert_eq!((f[1][0], f[1][7]), ("bg:aaaaaaaa", "older"));
        assert_eq!(f[0][2], "?", "no directory known");
        assert_eq!((f[0][3], f[0][4], f[0][5]), ("claude", "", "input"));
        assert_eq!(
            f[0][8], "2000000",
            "dated by when it started, lacking a transcript"
        );
        assert_eq!(
            f[0][10..],
            ["-", "-", "-"],
            "on no pane, no worker, and nothing said yet"
        );
    }

    /// A row is dated by its conversation's last reply, whatever has been written
    /// to the transcript since.
    #[test]
    fn a_row_is_dated_by_what_its_job_last_said() {
        let _guard = crate::env::ENV_LOCK.lock().unwrap();
        let root = std::env::temp_dir().join(format!("taimux-bgsaid-{}", std::process::id()));
        std::env::set_var("CLAUDE_CONFIG_DIR", &root);
        let pdir = crate::conv::project_dir_for("/w");
        std::fs::create_dir_all(&pdir).unwrap();
        // written just now, and last spoken in months ago
        std::fs::write(
            pdir.join("5e551017.jsonl"),
            concat!(
                r#"{"type":"assistant","message":{"model":"m"},"timestamp":"2026-09-22T21:40:00.000Z"}"#,
                "\n",
                r#"{"type":"cost-state"}"#,
                "\n",
            ),
        )
        .unwrap();
        let job = Job {
            id: "aaaaaaaa".into(),
            state: "blocked".into(),
            session_id: "5e551017".into(),
            cwd: "/w".into(),
            started_at: 1_000,
            ..Job::default()
        };
        let rows = rows(&[job], &HashSet::new(), 4_000);
        std::env::remove_var("CLAUDE_CONFIG_DIR");
        let _ = std::fs::remove_dir_all(&root);
        let at = crate::turn::epoch_ms("2026-09-22T21:40:00.000Z").unwrap();
        assert_eq!(rows.split('\t').nth(8), Some(at.to_string().as_str()));
    }

    /// A row says where its text is filed, which is not under its own id: the
    /// job's name and its conversation's are different things. One nothing has
    /// been said in has nowhere to look.
    #[test]
    fn a_row_is_searched_under_its_conversation() {
        let rows = "bg:aaaaaaaa\t2h\t/w\tclaude\t\tinput\t-\tt\t1\t-\t-\t-\t/p/a b.jsonl\n\
                    bg:bbbbbbbb\t2h\t/w\tclaude\t\tinput\t-\tt\t1\t-\t-\t-\t-\n\
                    bg:cccccccc\t2h\t/w\tclaude\t\tinput\t-\tt\t1\t-\n";
        assert_eq!(
            indexed(rows),
            [(
                "bg:aaaaaaaa".to_string(),
                "dead:claude:/p/a b.jsonl".to_string()
            )]
        );
    }

    /// What the scan says panes show: a local row's eleventh field, never
    /// another host's, and never `-`.
    #[test]
    fn the_scan_says_which_jobs_panes_show() {
        let tsv = "%1\tw:1.1\t/w\tclaude\t2.1\tidle\t-\tt\t1\t-\td26c9184\n\
                   %2\tw:1.2\t/w\tclaude\t2.1\tidle\t-\tt\t1\t-\t-\n\
                   %3\tw:1.3\t/w\tbash\t\tpane\t-\tlogs\t-\t-\n\
                   ha:%4\td:1.1\t/w\tclaude\t2.1\tidle\t-\tt\t1\t-\teeeeeeee\n";
        assert_eq!(shown(tsv), ["d26c9184".to_string()].into());
    }
}
