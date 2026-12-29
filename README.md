# tAImux

*t**AI**mux, said "thai-mux": the **AI** sessions in your **tmux**. Written
`taimux` everywhere you type it.*

List, select and **jump** between live AI coding-agent sessions running across
your tmux panes, windows and sessions, from a single picker, bound to
`prefix + a` and to `F1`.

**taimux runs on the tmux you already have.** It is not a multiplexer and does
not want to become one: your config, your plugins and your bindings are
untouched, and removing it leaves nothing behind. See
[Prior art](#prior-art) for what to use instead if you want the opposite.

![taimux: the picker listing agent sessions across local panes and a remote
host, filtering them by typing, and cycling with Tab through the sessions that
are waiting, working, running outdated code, and have already ended](demo/demo.gif)

*Recorded from [`demo/demo.sh`](demo/demo.sh), which builds an isolated tmux
server full of synthetic sessions: every project, task and agent above is
fabricated. Run it yourself with `just demo`.*

```
  work:1.1     ✳ Refactor auth middleware      webapp/api        claude 2.1.229
  work:2.1     ◐ Write tests for the parser    webapp/frontend    gemini 0.41.2
  work:3.1       Add pagination to results     services/search     codex 0.20.3
● ops:1.1      ◐ Fix the flaky CI pipeline     infra/terraform  opencode 1.18.10
  ops:2.1      ✳ Update README and changelog   docs/site              pi 0.9.4
  ops:3.1        deploy: cut the release       infra/deploy       claude 2.1.235
```

Each row is a tmux pane whose **foreground process is a coding agent**, labelled
with its `session:window.pane`, then what that session is doing and the task
summary it publishes as its pane title (or, for a pane that publishes none yet,
such as a `claude attach` client, [the title its conversation last
recorded](#past-sessions), looked up on the host the pane is on, so a row from
another host has it too; the host name tmux titles a pane with until something
sets one counts as none), and pinned to the right edge the working
directory (last two components), the agent and the version it is running. The
summary comes first because it is what you read the list for; everything that only
says *where* the session is sits behind it, costing it no width, aligned in columns
of its own, and is the first thing a row too long for the window truncates away.

A pane that is an `ssh` into another box's tmux brings **that** server's sessions
into the same list, labelled by host, with no configuration at all. The picker
opens on this machine's alone, and `F10` (`Ctrl-f`) brings every other host's
rows in: see [Sessions on other hosts](#sessions-on-other-hosts). And every other pane, a
shell, an editor, a log being followed, has a list of its own: see
[Every pane](#every-pane). So do Claude Code's background sessions that no pane
shows: see [Background sessions not attached](#background-sessions-not-attached).

Everything above is about *finding* a session. For Claude Code specifically,
taimux also puts one **back**: `restart` relaunches the panes a self-update has
left behind, on the conversation each was already having, and `resurrect` makes a
tmux-resurrect restore bring those conversations back rather than opening new
ones. `model` is the same restart with another model on the way back, for every
session on a given one. Same pane scan, same reading of what each session is
doing. See
[Putting a Claude Code session back](#putting-a-claude-code-session-back).

## Contents

- [What a session is doing](#what-a-session-is-doing)
- [In Claude Code's own words](#in-claude-codes-own-words)
- [Told, rather than guessed](#told-rather-than-guessed)
- [Narrow windows](#narrow-windows)
- [Supported agents](#supported-agents)
- [Agent version](#agent-version)
- [Model and effort](#model-and-effort)
- [Requirements](#requirements)
- [Install](#install)
  - [From a release, with no toolchain](#from-a-release-with-no-toolchain)
  - [From source](#from-source)
  - [As a tmux plugin (tpm / tpack)](#as-a-tmux-plugin-tpm--tpack)
  - [Oh My Tmux](#oh-my-tmux)
- [Usage](#usage)
- [A terminal that changes size](#a-terminal-that-changes-size)
- [Searching what a session said](#searching-what-a-session-said)
- [Sessions running background work](#sessions-running-background-work)
- [Sessions running outdated code](#sessions-running-outdated-code)
- [Every pane](#every-pane)
- [Background sessions not attached](#background-sessions-not-attached)
- [Past sessions](#past-sessions)
- [Carrying a conversation into another agent](#carrying-a-conversation-into-another-agent)
- [atuin threads](#atuin-threads)
- [Sessions on other hosts](#sessions-on-other-hosts)
  - [Only this machine](#only-this-machine)
- [Putting a Claude Code session back](#putting-a-claude-code-session-back)
  - [`taimux restart`](#taimux-restart)
  - [`taimux model`](#taimux-model)
  - [Restarting a background session](#restarting-a-background-session)
  - [A pane too short to read](#a-pane-too-short-to-read)
  - [`taimux resurrect`](#taimux-resurrect)
  - [`taimux print-cmds`](#taimux-print-cmds)
- [How detection works](#how-detection-works)
- [Demo](#demo)
- [Notes](#notes)
- [The daemon](#the-daemon)
- [Not a shell script](#not-a-shell-script)
- [The picker](#the-picker)
- [Development](#development)
- [History](#history)
- [Prior art](#prior-art)
- [Uninstall](#uninstall)
- [License](#license)

## What a session is doing

The column before the summary answers it, in three states:

| | |
|---|---|
| `✳` | **waiting for an answer**, the one worth looking for (and the only state in colour) |
| `◐` | working: a turn is in flight |
| blank | idle at the prompt, background work included: a turn that left a shell running is over, so its row stays blank, but the working list and Tab's [background stop](#sessions-running-background-work) both hold it |

The column is two wide whichever it is, so every summary starts in the same place.
A restart borrows it too: `↻` while one is [in flight](#usage), and a red `✗`
for half an hour after one **fell short**, which gives way only to `✳` (see
[why a restart failed](#usage)).

That marker is taimux's own reading rather than anything the agent publishes,
because the pane title cannot carry it. Claude shows the same `✳` there whether
it is sitting idle, running a tool or holding a permission dialog, and shows it
**mid-turn** as well: a session was caught with a plain `✳ <project>: <title>`
title while its screen read `Twisting… (35s · ↓ 1.6k tokens)`. Its long
`<project>: <title> ⑂ <last prompt>` form leads with nothing at all. Whatever
glyph a title does carry is therefore stripped, not shown.

The pane's own **screen** is one reading of it, off a single capture per pane
(about 2 ms each). For Claude Code it is the corrective rather than the source,
since Claude Code publishes what each of its sessions is doing (see [In Claude
Code's own words](#in-claude-codes-own-words)), and where it does not, the
session reports on itself and its transcript records what no report covers (see
[Told, rather than guessed](#told-rather-than-guessed)); for every other agent it
is the only reading there is:

- **waiting**: a dialog draws a numbered choice list, and the lowest prompt line
  on screen is the one that owns it, with the footer read over the last few lines
  as well (on a narrow pane the list wraps and pushes itself off the bottom,
  leaving the footer as the only sign). Those lines are read **joined**, because
  narrower still the footer wraps too, and `Esc to` on one line with `cancel` on
  the next is the same footer;
- **working**: the turn line Claude keeps above the prompt box. There is one per
  turn and it is rewritten in place, from `✽ Twisting… (35s · ↓ 1.6k tokens)`
  while the turn runs to `✻ Crunched for 9m 55s · done 11:07 AM` once it ends, so
  the **lowest** one on screen belongs to the most recent turn and says whether
  that turn is still going. It is read over the last sixteen lines of content,
  because it is nowhere near the bottom of the screen: Claude tucks a tip row and
  a token count under it, and then come the title rule, the prompt box, its own
  rule and two status rows. Measured across 39 live panes it sat 2 to 9 lines up.
  A finished line ending `· 1 shell still running` is a turn that left work in
  flight. It reads as **idle**: the session will wake itself when that work
  reports back, but until then its prompt is as free as any other. It used to
  read as working, and one pane whose two watchers were due to report at 19:00
  and 19:25 would have been marked working for two and a half hours at an empty
  prompt. The work still counts, where it matters: the working list holds such a
  session, unmarked, and see `bg` below;
- **over**: that finished line, or `⎿  Interrupted · What should Claude do
  instead?`, which is all an interrupted reply leaves behind;
- **idle**: the prompt box, but only the live one, the `❯` with a rule directly
  above it. The conversation marks every prompt already sent with the same
  glyph, and taking any `❯` for the box read a pane as idle while a permission
  prompt sat unanswered in it for 35 hours: its viewport had been scrolled up,
  which Claude Code's fullscreen renderer allows, and a scrolled viewport shows
  old prompts and no box at all.

The fullscreen renderer also draws **no turn line** while a reply streams, only
the reply, so the lowest turn line on screen is then the previous turn's
finished one. Two more signs keep that from reading as done: the status row
under the box says `esc to interrupt` for as long as a turn runs (where the row
has room for it), and a sent prompt below a turn line makes that line an earlier
turn's.

A dialog wins over a turn line, since it is the row that wants you.

**Tab** cycles the list through those states, one at a time and back, with three
further stops that are not states at all. Two ask a different question of the
same list: what each session left *running* when its turn ended (see [Sessions
running background work](#sessions-running-background-work)), and what code it
is running (see [Sessions running outdated code](#sessions-running-outdated-code)).
The third is a different list entirely, the conversations nothing is running any
more (see [Past sessions](#past-sessions)).

```
all sessions  →  waiting  →  working  →  idle  →  background  →  outdated  →  past sessions  →  all sessions
```

**Shift-Tab** walks the same ring the other way, and skips the same empty stops.
The ring is short enough that the list you want is as often the one behind you as
the one ahead, and overshooting the waiting list by one press used to cost four
more to come back to it.

Every list opens **by date**, in the order its sessions last said something,
newest first, and the border says `by date` while it is on: on the idle list the
session you left waiting a minute ago comes first, the one forgotten since
yesterday last. **Ctrl-s** (`F4`) puts the list back in the order it came in,
tmux order on the live lists, and a second press sorts it again. It is bound on
every list, one switch for all of them that holds through `Tab`. Set
`TAIMUX_BY_DATE=0` (in the environment, or the keybinding) to open in tmux order
instead, with `Ctrl-s` still there to sort. "Last said something" is the newest turn in the
session's transcript, its last message, and not when its hook line was written,
because a resumed session rewrites that line with nothing said at all. For the
same reason the transcript is read back as far as its last turn, up to 8 MB,
when its last 64 KB hold none: every resume appends a few KB of bookkeeping with
no timestamp, so a session restarted often enough has nothing else there, and
reading only that far put it at the top of the list after every restart. A
session part way through a turn is dated by the prompt that opened it, so
working sessions do not trade places while you look, until it stops to ask you
something: then it is dated by the question, and comes up. **A run a schedule
started does not count**, whether it is still going or done: a session keeping a
daily watch wakes itself every morning, and would otherwise sit above the ones you
were just in. If it stops to ask you something it comes up like any other, and
from your answer on the turn counts. `taimux state <pane>` says when a run was
left out. A
pane that only shows a background session (`claude attach <id>`, agent view
itself as `claude agents`, or one whose conversation was moved into the
background) is dated by that session's own transcript: an attach client writes no hook line, and without that it went out
with no date and sank under sessions idle for days. Only claude reports it, so
a session of any other agent keeps its place after every dated one, as does one
on a host whose taimux predates the field. The
[past list](#newest-first-or-best-match-first) opens by date too, and a query
keeps the order it sets.

The border label names the list you are looking at, and the mode is kept across a
refresh (by hand or on the timer), so a picker left open on the waiting list is a
live list of the sessions that want an answer, one that empties itself as you deal
with them.

Every Tab puts the cursor back on **the session you are in**, whenever the mode it
lands on still lists it, so cycling round never loses your place even though the
modes in between may list nothing at all. It is left alone in the two cases where
moving it would be a guess: when the session is not in that state, and while you
have a query typed, since the row numbers then count what matches rather than what
the list was given.

## In Claude Code's own words

Every interactive Claude Code process keeps a small file about itself,
`~/.claude/sessions/<pid>.json`, and rewrites it whenever its state changes:
`busy`, `waiting` (with what for: `permission prompt`, `input needed`, `dialog
open`) or `idle`, the conversation it is on now, and its tmux pane. That is the
session's own state machine rather than a reading of its outside, so a claude row
asks it **first**, and falls back to the hook line and the screen only where
there is no such file. It needs nothing installed.

It earns that place on exactly the cases the other readings had to patch.
Measured on Claude Code 2.1.288 in a throwaway tmux server, against a logging
command hook and a 50 ms watch on the file, each time from the keypress:

| | the session's own status | the hook line |
|---|---|---|
| a permission **granted**, the tool then running for 8 s | `busy` after 46 ms | nothing until the tool finished, 8 s later |
| **Esc** part way through a reply | `idle` after 107 ms | nothing at all |
| **Esc** on a permission prompt | `idle` after 101 ms | nothing at all |
| a permission prompt appearing | `waiting` within 80 ms | `PermissionRequest` (which auto mode fires too), confirmed 6 s later |
| `/clear` | the new conversation, at once | `SessionStart` |

A dialog drawn on screen still outranks it, since that is the state which must
never be wrong; the two agreed on every dialog measured. Three more things it
does:

- **A file is only believed for the process that wrote it.** Pids get handed
  out again, so the file's `procStart` has to match the start time `/proc` gives
  for the process holding that pid now.
- **A background session is followed.** A pane running `claude attach <id>`
  holds no session of its own: it shows one that agent view's supervisor runs
  under another pid, and that session's file is the one read, found by its job id
  or its session id (a job that resumed a conversation runs under that
  conversation's id). Since 2.1.299 the attach client writes a file of its own
  too, with no status in it, and the attach wins over it. The same goes for a
  pane whose conversation was backgrounded from under it, which Claude Code
  2.1.286 left behind as a client: its own file stops at whatever it said at that
  moment (one read `busy` for 41 hours at an idle prompt), and its transcript
  ends with a `continued-in` record naming the session it went to. Parking it
  with `←` also writes the job into the client's own file as `parkedJobId`,
  which is what gives away a session parked before its first prompt: it has no
  transcript to carry a `continued-in`, and its file goes on naming that empty
  conversation as its own (2.1.332). That pane is
  agent view's client from then on, and `←` can attach it to any other
  background session, which nothing on disk records. The screen does: the name
  Claude Code draws on the rule above the prompt box is that of the session
  shown, and a running background session of that name is the one read. A name
  Claude Code derived itself (`renovate-90`) is not drawn, so a pane showing one
  of those is read as showing where its conversation went. While a dialog (a
  question, a permission prompt) takes the box's place, the named rule is the
  last line on screen, under it, and is read there.
- **Agent view itself is read by its screen.** A pane running `claude agents`
  writes no file at all and shows whichever background session was last picked
  off its list, so it is read the way a parked pane is: by the name on its
  screen. Read by its own file, it was no session, and one working in plain
  sight went out with no date and sank to the bottom of the by-date list
  (2.1.348). A pane showing the list itself, or a session whose name is not
  drawn, shows no session. Scrolled up, the screen names nothing, the named rule
  being at the bottom of it, and the pane's title stands in: agent view titles
  the pane with the name of the session it shows, and with `claude agents` on its
  list. Without that, a pane scrolled away from an open question was listed idle,
  with no date, under everything else (2.1.357).
- **An unfamiliar file is asked about the documented way.** The file is not an
  interface Claude Code documents; `claude agents --json` is, and reads the same
  store. So a file this does not recognise, one with no `status` in it, is looked
  up there instead, one run of the CLI (about a tenth of a second) serving every
  such pane for ten seconds.

What it does not carry is the **permission mode**, and whether a finished turn
left work in flight (`bg`): both still come from the hook line, below. Nor can a
Claude Code mod supply the mode instead: on a Team or Enterprise plan the
built-in `sec-default` guard keeps user-installed mods from seeing the events
that carry it.

`taimux state <pane>` prints what the session says, and where that came from, on
its own line. `TAIMUX_CLAUDE_STATUS=0` turns the whole reading off, which leaves
every row to the hook line and the screen exactly as before.

## Told, rather than guessed

Where Claude Code says what a session is doing (above), that is the answer, and
this section is what a row falls back to without it: an older version, or a file
that cannot be read. The hook line is still the only source of the permission
mode and of `bg` either way.

Reading a pane from the outside has limits, and two of them matter:

- **the permission mode** is on the screen, one line under the prompt box, but a
  dialog or a redraw hides it, and a dialog is up exactly when a session is asking
  you something. Measured on 22 real panes: readable on 20;
- **working** is inferred from the *shape* of the turn line, which is the most
  fragile thing in this tool and has broken twice now.

So a session can report itself instead, through its own hooks:

```sh
taimux install-hooks      # registers `taimux hook` in ~/.claude/settings.json
```

That registers one command for nine events. Six are turn boundaries:
`SessionStart`, `UserPromptSubmit` (a turn started), `Stop` (it ended),
`StopFailure` (it ended on an API error, which runs instead of `Stop`),
`PermissionRequest` (about to ask you) and `SessionEnd`. Two more, `PostToolUse`
and `PostToolUseFailure`, say a tool just ran and so the turn is still going.
Those two fire per tool call rather than per turn, which the bash version could
not have afforded and this one can: 685 µs an invocation, so a thirty-call turn
spends 20 ms of CPU over the minutes it takes. The last, `Notification`, is
there for one kind only (below). Each writes one line under
`$XDG_RUNTIME_DIR/taimux/`, keyed by the pane:

```
<agent pid>   <state>   <permission mode>   [<subagent>]
```

The state is one of five:

| | |
|---|---|
| `run` | a turn is in flight |
| `input` | a permission was asked for, which auto mode may have answered unseen |
| `ask` | the same, **confirmed on screen**: Claude's own `permission_prompt` notification goes out once a prompt has sat there unanswered for about six seconds, and never for one auto mode settled. AskUserQuestion and MCP forms count too |
| `idle` | the turn is over |
| `bg` | the turn is over, but `Stop` listed background work still in flight (a shell, a subagent), and the session will wake itself when it reports back. Reads as **idle**, since its prompt is free, but `restart` still leaves it alone: that work runs as the session's children and would die with it. Tab's [background stop](#sessions-running-background-work) lists it |

`ask` is what lets a session read as waiting when its screen cannot show the
dialog: a pane too short to draw one, or a viewport scrolled away from it.

**Subagents fire these hooks too**, with an `agent_id` in the payload, and since
Claude Code 2.1.198 they run in the background by default, so their tool calls
go on landing after the main thread's `Stop`. Taken at their word they put a
session back in the working list while it sat at an empty prompt. A subagent's
tool call now changes only one thing, a dialog that same subagent raised (the
fourth field says whose it is), since running is how a granted permission shows.

The pane comes from `$TMUX_PANE`, which every agent started in a tmux pane carries
in its environment and hands to the hooks it spawns. The **pid** is what makes the
line worth reading: it names the process the line is about, so a line left by an
earlier session in that pane, or one written by a nested `claude -p` that
inherited `$TMUX_PANE` from the session that launched it, does not match the
pane's live agent and is ignored. A nested session cannot write over the line, nor
delete it on its way out.

A tool call is also the only **repair** the line has. A turn whose opening
`UserPromptSubmit` never reached the hook leaves the line reading whatever the
previous turn closed with, and nothing else in the turn would touch it. Its first
tool call puts it back to `run`. Found in the wild on a pane prompted twice one
morning and two minutes into a turn, whose line had not moved in two days.

**An interrupt fires nothing at all.** `Stop` does not run when you stop a turn
yourself, and a probe found no other event that does: Esc part way through a
reply, Esc on a permission prompt, and not even an `idle_prompt` notification a
minute later. So the line went on reading `run` until the next prompt, and across
twelve transcripts over two days that was about fifty turns. The **transcript**
does record it, at once, as `[Request interrupted by user]`, so its last 64 KB
are read too, for the newest record that opened or closed a turn, and set
against the line's own mtime: an interrupt, or the end of a turn, written after a
line reading `run` means that line is stale, and so does a typed prompt written
after one reading `idle`. It costs nothing measurable, since the captures are
what a list pays for.

A dialog **on screen** still outranks the line, because that is the state which
must never be wrong: granting a permission fires no event of its own, so the line
reads `input` until the tool actually runs and `PostToolUse` lands. Three more
readings overrule it, the same argument in all three directions: an idle prompt
box under a line reading `input` or `ask`, a turn line with a live counter under
one reading `idle`, and a **finished** (or interrupted) turn line with an idle
prompt box under it and no later turn line or sent prompt below, under one
reading `run`. A counter running under `ask` is a permission granted to a tool
still at work, and reads as working. Each time the screen says
positively what the line has stopped saying, and a line that stopped being written
is what a missed event leaves behind. That last one is the worst of the three
while it lasts, because nothing ever clears it: the pane sits in the working list
for good and `restart` refuses it. Found on a session Claude had put in the
background (`sessionKind: "bg"`), whose own transcript recorded `taimux hook`
running on every `Stop` with no error while the line it should have written never
appeared, six and a half hours of it.

The **absence** of a turn line is deliberately not read as an answer, and that is
what keeps the last rule honest: a session part way through a long reply can show
no turn line at all, and then `run` is the only thing that knows. Everything else
the line says is taken as it stands, which is why it is written at all: `run` and
`input` tell the list what a screen often cannot show.

The permission mode has nowhere else to come from, and it is shown by how brightly
the agent name is painted, so it costs the summary no width:

| the agent name | the session |
|---|---|
| magenta | will stop and ask you: manual or plan mode, or no hook installed |
| **bright** | accepts edits on its own, and still asks for the rest |
| **bold bright** | asks nothing at all: auto, or bypassed permissions |

Two things to expect: a mode flipped mid-turn with `shift+tab` shows up at the end
of that turn (no event announces the flip, and scraping the footer is what this
exists to stop doing), and a session already running when an event is added
reports it from its next turn, since Claude Code picks up hook changes as it
goes. None of it is required: with no hook installed every row still comes off
`ps` and the screen, exactly as before. Claude Code is the only agent wired up
so far.

When a row reads wrong, `taimux state <pane>` prints every input behind it: the
hook line and its age, the newest turn record in the transcript, when the session
last said something (what the lists are sorted by date on), what the screen
shows, and what those come to:

```
$ taimux state %34
pane        %34, claude pid 3876934
hook line   run (mode auto), written 6s ago
transcript  Interrupt 1s ago, /home/you/.claude/projects/-home-you-src-app/27266dd7-….jsonl
corrected   idle (the transcript is newer than the line)
last said   1s ago
screen      idle: prompt box shown, turn line Done
reading     idle
```

## Narrow windows

On a narrow window (under 100 columns, the same threshold at which the binding
switches the popup to full width) session names are cut to the fewest letters
that still tell them apart: a single one where nothing else in the list starts
with it, three for `main` next to `master`, the whole thing for `main` next to
`main2`. `window.pane` is never touched, and the label column shrinks with the
names, so the summary gets the width back.

**Resizing the terminal re-lays the list out.** Each row is built with its
trailing columns right-aligned by a measured gap, so the padding belongs to one
particular width. Left alone, shrinking the window would leave every row too long
and truncate from the right, cutting off exactly the directory, agent and version
that were pinned to the edge, while growing it would strand that tail in the
middle of the row. Crossing the 100-column threshold changes the shape again,
since that is where session names start being shortened. So a resize rebuilds the
rows at the new width, keeping whatever state `Tab` is filtering on and your place
in the list, by session rather than by row number.

The pane you're in is marked `●` and is selected by
default when the picker opens. A live preview of the highlighted pane is shown
below the list. Hit **Enter** to
jump straight to that pane, across windows and sessions, and it's automatically
zoomed to fill its window. The list refreshes itself once a second while the
picker is open, on a thread of its own so it never interrupts your typing or
your place in the list, so sessions that start or finish appear and disappear on
their own (the border reads `· live`).

**Pressed from a pane that is not an agent session**, which is what `F1` from a
shell is, there is no `●` row to open on. Sorted
[by date](#what-a-session-is-doing), as every list opens, the cursor goes to the
newest session, the top row: the one you left last. Opened in tmux order
(`TAIMUX_BY_DATE=0`), it goes to the session nearest to where you are rather
than to the top row, which is only whichever session tmux happens to list
first. Nearest means the working directory first: the session in the same directory, else the one closest
to it in the tree, counting a subdirectory of where you are before the parent of
it (the parent is often just where several unrelated projects happen to live).
Only where the directory cannot separate two sessions does the tmux list decide,
and then it is the nearer pane: the same session before another one, the nearer
window inside it, and this machine before another host. So in tmux order `F1`
from a shell in a project lands on that project's session, and `F1` from
somewhere unrelated lands next door instead of wherever the scan happened to
start.

## Supported agents

`claude` · `codex` · `opencode` · `gemini` · `antigravity` · `agy` · `pi`

Native binaries (`claude`, `codex`, `opencode`, `agy`) are matched by name.
Node-wrapped CLIs whose process shows up as `node` (e.g. `gemini`) are matched on
the foreground process's **full argv**, so they're detected too. To add or change
agents, edit the `agent_of()` patterns in `core/src/panes.rs`.

`claude` has a second shape, because Claude Code self-updates by writing a whole
new binary to `~/.local/share/claude/versions/<version>` and repointing the
launcher symlink. A session started from one of those files directly has no
`claude` word in its argv at all: the version *is* the filename, and `comm` reads
`2.1.239`. That install layout is matched as well, and the headless exclusion
still applies to it. Anchoring on the layout rather than on a bare version number
is deliberate, since the latter would match nearly any argv.

## Agent version

The version at the right of a row is the version that pane is **actually running**,
not the one `<agent> --version` prints today. Agents update themselves in place,
so a long-lived session routinely sits a release or two behind the binary that
name now resolves to, and seeing which sessions those are is the whole point of
showing it. It is read off the live process, cheapest source first:

1. the running binary's own path, which carries the version both for the
   self-updating native installers (`~/.local/share/claude/versions/2.1.229`) and
   for version-managed installs (`…/mise/installs/opencode/1.18.10/opencode`);
2. the `package.json` above the entry point, for Node-wrapped CLIs like `gemini`
   whose running binary is `node`;
3. failing both, `--version` on that same binary (the file the pane is running,
   never whatever `$PATH` points at now), cached under `$XDG_CACHE_HOME/taimux`
   and keyed by the binary's path and mtime, since the picker rebuilds the list
   every second.

A pane showing a [background session](#in-claude-codes-own-words) is a client
of it, and the process read is the one running that session, the worker under
agent view's supervisor, rather than the client in the pane. The two routinely
differ: the client is usually started on the latest release to attach, while the
worker stays on whatever it started on, and only the worker's version says
whether the conversation runs outdated code. `taimux state <pane>` prints that
process and its version on a line of its own.

When none of them can tell, nothing is shown rather than a version the pane may
not be running. Sources 1 and 3 read `/proc`, so on a system without it only
source 2 can answer. `TAIMUX_VERSIONS=0` turns the whole thing off, and with it
the [outdated](#sessions-running-outdated-code) stop, which has nothing left to
compare against.

## Model and effort

Right of the version, a Claude Code row says which model its session is on and at
which effort: `O5.6/xh` is Opus 5.6 at xhigh, `F5.2` Fable 5.2 at an effort
nothing says yet. It is what [`taimux model`](#taimux-model) prints and takes,
read the same way.

It is there **only when there is room**: where the summary would be left with
fewer than 60 columns beside it, no row has it, and the others are laid out as if
there were none. That is a matter of the window's width and of how wide the other
columns are, not of the summaries, so it does not come and go as sessions rename
themselves. Shown, it is part of the row like the rest: type `o5.5` to list the
sessions still on that model.

At the very end of the row, on the same terms, is **how long ago the session last
spoke**: `28m`, `5h`, `44d`. It is the date the lists are sorted
[by](#what-a-session-is-doing), so the order can be read off the rows. In a window
too narrow for both it goes before the model does. The past sessions and the
background ones not attached say it on the left instead, where a pane's label
would be.

Other agents have none, nor has a [past session](#past-sessions). Another host's
sessions have it once its taimux knows to send it.

## Requirements

- `tmux` (≥ 3.2 for `display-popup`; tested on 3.6)
- **Rust stable, but only to build from source.** A release needs none: it
  carries one statically linked artefact that runs on any x86_64 Linux with no
  glibc version to match, which is what lets one file serve every machine you
  put it on
- `curl`, only to install from a release
- `bash`, for the tmux plugin entry point, the test harness and the demo. Nothing
  taimux does at runtime goes through a shell
- `/proc` (Linux) for the version column, and for the hook to tell which agent
  it is running under; without it versions are mostly blank and `install-hooks`
  has nothing to key on
- `jq`, for `install-hooks`: `settings.json` is a file the agent rewrites for
  itself, and hand-rolled JSON edits over someone's real configuration is how a
  config gets mangled. `restart` uses it too, but only to *name* the background
  agents in its report, and skips that if it is missing. Nothing else needs it:
  the transcripts are read with `awk`, since the fields wanted are flat strings
- `tac`, `find` and `date`, for `restart` / `resurrect` / `print-cmds` only
- `ssh`, only for [sessions on other hosts](#sessions-on-other-hosts), plus a
  `taimux` on each of those hosts. With no ssh panes open none of it runs
- **nothing at all** for [past sessions](#past-sessions): every agent's history is
  read by taimux itself, including the two that keep theirs in SQLite. There is
  no `sqlite3` to install and no agent that has to be present for the others to
  be listed

## Install

### From a release, with no toolchain

```sh
./scripts/install-release.sh
taimux install
```

The first line downloads the statically linked x86_64 binary attached to the
latest release, installs it as `~/.local/bin/taimux`, and points
`~/.local/bin/taimux` at it. It runs the binary before installing it and
refuses one that does not execute here or whose version disagrees with the
release tag, because a picker that silently does nothing is a poor way to find
out. Already on that version, it downloads nothing and says so, which makes it
safe to call from a configuration-management run; `--force` re-downloads and
`--tag vX.Y.Z` takes a specific release.

Releases are cut by [release-please](https://github.com/googleapis/release-please)
from the commit messages, so the version in `taimux version` is the release tag.

### From source

```sh
just build
just install
```

Either way, `install`:

- symlinks `taimux` into `~/.local/bin`, and
- binds **`prefix + a`** and **`F1`** (no prefix) to a centered popup that runs
  the bare `taimux` launcher (no checkout path baked into your tmux config),
  live in the running server and persisted to your tmux config.

`taimux install-hooks` is separate and optional: `install` touches your tmux
config and is what the picker needs, that one touches an agent's own settings and
only makes the rows better informed (see [Told, rather than
guessed](#told-rather-than-guessed)).

### As a tmux plugin (tpm / tpack)

The other way in, if you already manage plugins with
[tpm](https://github.com/tmux-plugins/tpm) or
[tpack](https://github.com/tmuxpack/tpack). Add it to your tmux config and press
**`prefix + I`**:

```tmux
set -g @plugin 'pdecat/taimux'
```

The manager clones the checkout and runs `taimux.tmux` from it on every tmux
launch and reload, which binds the same two keys in the running server, calling
the picker by **that checkout's own absolute path** so nothing has to be on
`PATH`. Nothing is written to your tmux config, and removing the plugin removes
all of it.

Two options, resolved at bind time, so they belong in the same config that loads
the plugin (set them before the manager's `run` line). An option set to the empty
string means "don't bind that one":

```tmux
set -g @taimux-key      'a'     # prefix binding
set -g @taimux-root-key 'F1'    # no prefix, easy to send from a phone
```

Changing a key binds the new one. Like any tmux plugin it knows nothing about
what it bound last time, so the old key keeps working until the next fresh
server.

**A plugin can bind a key, and that is all it can do.** The rest of taimux is a
CLI: `restart`, `model`, `resurrect`, `print-cmds`, `install-hooks`, and the `list` that
[another host's picker](#sessions-on-other-hosts) asks for over ssh. Run
`taimux install` from the plugin checkout to get those: from a directory a
plugin manager owns it symlinks `~/.local/bin/taimux` and leaves your tmux
config alone, since the bindings are already the plugin's job.

A host that has taimux *only* as a plugin is still listed by another host's
picker: with no symlink to find, the remote lookup falls back to
`~/.tmux/plugins/taimux*/taimux` (and the XDG path), a real install still
winning where there is one.

`taimux bind` is that same bind-in-the-running-server step on demand, and the
repair for a binding that outlived its checkout: tpack 2.x installs a plugin into
`<name>-<hash>`, so a re-install moves the directory the old binding names, and a
long-running server goes on calling a path that is gone (the key answers
`returned 127`). Run it from the new checkout and the live server is fixed in
place, with no restart and no reload.

### Oh My Tmux

Install writes the bindings to **`~/.tmux.conf.local`** when that file exists
(the override file used by [Oh My Tmux](https://github.com/gpakosz/.tmux) and
similar setups), inserting them under its `-- user customizations --` section.
Otherwise it falls back to `~/.tmux.conf`.

Why: on Oh My Tmux, `~/.tmux.conf` is a dual-purpose file that tmux also runs as
a shell program via `cut -c3- | sh`; appending raw `bind-key` lines to it breaks
every reload with `Syntax error: "(" unexpected`. The `-- user customizations --`
section of `~/.tmux.conf.local` lives inside that file's heredoc and is only
`tmux source`d, so it's safe. As a safety net, if `~/.tmux.conf.local` is absent
but the main config is detected as Oh My Tmux (resolves under `~/.tmux/`, or has
an `_apply_configuration` marker), install creates `~/.tmux.conf.local` rather
than touching the dual-purpose file. Re-running `install` is idempotent.

To add it by hand instead, put this under `-- user customizations --` in
`~/.tmux.conf.local` (Oh My Tmux) or anywhere in `~/.tmux.conf` (plain tmux). The
`if-shell` makes the popup near-full-width on small screens (e.g. a phone over
SSH) and 80% on a roomy terminal. tmux's `#{<:}` is a string compare, so the
numeric width test is done in the shell:

```tmux
bind-key a   if-shell '[ "#{client_width}" -lt 100 ]' 'display-popup -E -e TAIMUX_POPUP=1 -w 100% -h 90% "taimux pick #{pane_id}"' 'display-popup -E -e TAIMUX_POPUP=1 -w 80% -h 80% "taimux pick #{pane_id}"'
bind-key -n F1 if-shell '[ "#{client_width}" -lt 100 ]' 'display-popup -E -e TAIMUX_POPUP=1 -w 100% -h 90% "taimux pick #{pane_id}"' 'display-popup -E -e TAIMUX_POPUP=1 -w 80% -h 80% "taimux pick #{pane_id}"'
```

`-e TAIMUX_POPUP=1` is how the picker knows it is in a popup rather than inline
in a pane, which is what lets it [follow a terminal that
grows](#a-terminal-that-changes-size). A binding without it still works; it just
never resizes itself. `taimux install` writes the current form, so re-running it
is how an older binding catches up.

## Usage

- **`prefix + a`**: open the picker in a tmux popup. The popup is
  near-full-width on small screens (< 100 cols) and 80% on larger ones.
- **`F1`**: same, but with no prefix, handy from phone SSH clients like
  ConnectBot where the `C-a` chord is awkward. (Root binding, so `F1` is
  intercepted by tmux instead of reaching the focused program.)
- **`taimux pick`**: open the picker inline in the current pane (bare `taimux`
  prints its commands).

Inside the picker:

| key            | action                          |
|----------------|---------------------------------|
| type           | filter on what each row shows, and on [what was said inside each session](#searching-what-a-session-said) |
| `F3` / `Ctrl-t` | stop searching what was said, or start again, in the list on screen |
| `F4` / `Ctrl-s` | switch [any list](#what-a-session-is-doing), the [past](#newest-first-or-best-match-first) one included, between newest first by when each session last said something (how it opens, unless `TAIMUX_BY_DATE=0`) and its own order |
| `F10` / `Ctrl-f` | [local only](#only-this-machine): put every other host's sessions on every list, the past one included, or take them off again (it opens without them, unless `TAIMUX_LOCAL=0`) |
| `↑` / `↓`      | move (wraps around at the ends) |
| `Ctrl-j` / `Ctrl-k` | same, and `Ctrl-n` / `Ctrl-p` too |
| `PgUp` / `PgDn`| move a screenful (stops at the ends, it does not wrap) |
| `Home` / `End` | jump to the first / last row    |
| wheel          | move, one row per notch (wraps, like the arrows) |
| click          | put the cursor on that row       |
| double-click   | …and switch to it, as `Enter` would |
| `Enter`        | switch to the pane (and zoom it), or [reopen a past session in its own tool](#past-sessions) |
| `Tab`          | cycle the list: all → waiting → working → idle → [background](#sessions-running-background-work) → [outdated](#sessions-running-outdated-code) → [every pane](#every-pane) → [background sessions not attached](#background-sessions-not-attached) → [past](#past-sessions) → all |
| `Shift-Tab`    | …the same ring, backwards       |
| `F5` / `Ctrl-r` | refresh the list now           |
| `F2` / `Ctrl-/` | toggle the preview             |
| `F7` / `Ctrl-x` | restart the highlighted claude session, onto the installed version, even one already on it |
| `F6` / `Ctrl-o` | [carry this conversation into a different agent](#carrying-a-conversation-into-another-agent) |
| `F8`           | restart every [outdated](#sessions-running-outdated-code) claude session, after showing the plan and asking, [background sessions no pane shows](#restarting-a-background-session) included. `F8` again on that plan: every session, the up-to-date ones too (see below) |
| `F12` / `Ctrl-e` | [move every session on one model to another](#taimux-model): asks which, then where to, then shows the plan |
| `Ctrl-w`       | delete the last word of the query (`Alt-Backspace` too) |
| `Ctrl-h`       | delete a character, as `Backspace` does |
| `F9` / `Ctrl-u` | clear the query                |
| `Ctrl-l`       | repaint, for a screen something else wrote over |
| `Shift-↑` / `Shift-↓` | scroll the preview |
| `Esc`          | cancel (`Ctrl-c`, `Ctrl-g` and `Ctrl-q` too) |

**Every action has a function key**, so a phone never needs its keyboard up to
drive the picker. A client such as ConnectBot keeps `F1` to `F12`, the arrows,
`Tab`, `Enter` and `Esc` on a key bar of its own, and the soft keyboard covers
half the popup. Each function key is an alias of the chord beside it, not a
second binding of the same action, so the two cannot drift apart, and the
header names the function keys, in the longest wording that fits the popup: a
word for each below about 155 columns, all of them down to about 125, and as many
as there is room for under that. The `Ctrl-o` and
`Ctrl-e` menus are moved in with the arrows and `Enter`, and take `F1`, `F2` and
so on for their entries as well as their numbers. In a popup every function key reaches the
picker, even one your tmux binds in the root table, since tmux hands a popup all
of its keys. A picker run inline in a pane loses any your tmux binds, `F1` first.

`Ctrl-x` and `F8` are the picker's front end to [`taimux restart`](#taimux-restart),
and a **yellow version** on a row is what says one applies: that session is
running code a self-update has already replaced. `Tab` gathers those rows into a
[list of their own](#sessions-running-outdated-code), so they can be dealt with
without hunting for the yellow. They inherit every refusal the
command makes on its own, so a pane that is working, holding a permission dialog,
running another agent or none at all, or whose conversation cannot be identified
is left alone, and so, for a plain `F8`, is one already current. A mistyped chord
is a no-op, not a lost turn. A pane
showing a [background session](#in-claude-codes-own-words) is restarted too, by
[respawning its worker](#restarting-a-background-session) rather than by retyping
the pane.

`Ctrl-x` restarts the highlighted row straight away when it can, **whatever its
version**: it plans with `--include-current`, since picking a session by hand is
reason enough, usually a changed environment or setting that only a new process
reads. When it **can't**, it gives the exact cause, the plan's own line for that
pane, and offers to force it, because a silently declined keypress is
indistinguishable from a key that does nothing. Should the plan have no line for
the pane at all, the screen quotes what `taimux restart` printed instead of
guessing at a cause. Forcing is `--include-busy`: it
accepts losing an in-flight turn, and it still cannot skip the dialog check, so a
pane holding a permission prompt is refused either way and nothing is ever
answered on your behalf. Where forcing would not help at all (an unresolved
conversation, a transcript already claimed by another pane) it is not offered. The
offer takes `Y` as its default too, on the same terms as `F8` below.

That escalation exists because of a failure mode with no other way out. A line
that stops being rewritten at `run` or `input` folds into "working" either way:
the pane then reads as working forever and a plain `Ctrl-x` declines it forever.
Found in the wild on a line **38 hours stale**, against a session that was plainly
idle (0.8% CPU, 35 minutes of CPU across nearly three days), in a pane too small to
render its prompt box. That last part is no longer the wall it was: a pane too
short to draw a box is now [read at a size it can be read
at](#a-pane-too-short-to-read), and a screen positively showing an idle box is
what overrules a stale line. The escalation is for what the screen cannot settle
either way.

That one was a granted permission, which `PostToolUse` closes now. What has no
closing event at all is an **interrupted** turn: `Esc` fires nothing, checked with
all thirteen of Claude Code's hook events subscribed at once, so the line stays at
`run` until some later turn in that pane completes. The screen cannot settle it
either, since a session streaming a long answer shows the same prompt box an
abandoned turn does.

**`F8` asks first**, because a sweep touches panes you
are not looking at and is not a decision you can take back one row at a time: it
draws the plan over the picker, the panes it would restart and every one it would
leave alone, each with the plan's reason for it. `Y` is the default, so `Enter` goes ahead with the plan you
just pressed `F8` to see. Anything that is not `Enter` or `y` cancels, which is
stricter than `[Y/n]` usually reads: a cursor key reaches that prompt as an escape
sequence, and "anything but `n`" would let a stray one start a sweep.

**`F8` again restarts every session**, not only the outdated ones: pressed on
that plan, it redraws it for every session, the ones already on the installed
version too, and asks again. A third `F8` goes back to the outdated ones. It is
[`taimux restart --include-current`](#taimux-restart), for a restart wanted for
some other reason than a version, typically a changed environment or setting
that a session only reads when it starts. Only the version guard is lifted: a
session that is working, waiting for an answer, holding an unsent draft or whose
conversation cannot be identified is still left alone and listed with its
reason, and so is the pane taimux runs in. A [background session no pane
shows](#restarting-a-background-session) is added only when it is outdated,
since its respawned worker starts from Claude Code's own daemon, with the
daemon's environment rather than yours.

`F8` only ever switches between the two plans, it **never says yes**: pressing
it twice from the picker shows the wider plan and waits for `Enter` on it, so
the decision is still taken with the plan on screen. Where nothing is outdated
the screen says so and offers the same `F8` instead of an upgrade, since every
session being current is exactly when a restart for some other reason gets
asked for. A session already current keeps its version once restarted, so the
yellow says nothing there: its row's `↻` is what to watch.

The restart itself runs **detached** either way. It waits up to 12s for a session
to exit and then polls for it to come back, and the picker hands a command the
terminal for as long as it runs, so doing that inline would freeze the popup for
half a minute. Instead the version column stops being yellow on the next
auto-refresh, which is the real progress indicator. What happened is logged to
`$XDG_RUNTIME_DIR/taimux/restart.log`, since a detached job has nowhere to
print. Both keys are absent unless the picker was launched by the script, since
it is the script that carries them out.

**Why a restart failed** is on the row, not only in that log. A run that cannot
bring a pane back (`did not exit, left alone`, a refused respawn, a session that
exited and never came back), or whose own plan leaves it alone by the time it
runs, writes the exact line it printed for that pane under
`$XDG_RUNTIME_DIR/taimux/restart-failed/`. Every list then marks the row `✗` in
red, the preview header carries `✗ restart fell short 2m ago: ` and those words,
pinned so a long screen cannot scroll them away, and `taimux state <pane>` prints
them too. The next attempt on the pane clears it, and it lapses after half an
hour. `✳` still outranks it, since a session asking for you must never be hidden
that long. Like `↻`, it is this host's alone, and so is every run that writes it,
`taimux restart -y` from a shell included. A dry run writes nothing.

A restarting row **holds its place**. Between the old session exiting and the new
one starting, the pane runs a shell for about a second, and a scan in that gap
finds no agent there, so the row used to drop out of the list and come back,
moving every row under it up and down again. Now the restart writes the pane's
row down before its first keystroke, under `$XDG_RUNTIME_DIR/taimux/restarting/`,
and every scan lists that row in the pane's place, marked `↻`, until the new
session is up or the attempt is over (40s at most, for a restart killed before it
could clean up). It is the restart that holds the row rather than the picker, so
this covers `Ctrl-x`, every row of an `F8` sweep, a `taimux restart` run from a
shell and a picker opened mid-restart. Another host's picker listing this one
keeps the row too, without the `↻`, which only this host can see.

While either key runs, the command it started **owns the terminal**, and it is
handed `/dev/tty` rather than the picker's stdout: the picker writes exactly one
thing to stdout, the pane you chose, and a child inheriting it put its whole
screen there in front of that. The picker also clears what the child drew before
taking the screen back, since that frame otherwise sits on the normal screen
under the picker and gets revealed again the moment you pick a row, which reads
as the sweep having run a second time.

**Why a function key and not `Alt-x`.** Alt+X reaches a terminal as `ESC`
followed by `x`, and that only reads as `alt-x` when both bytes arrive in the same
read. A phone keyboard with no Alt key sends them as two separate presses seconds
apart, which is a bare `ESC` (cancel) followed by a bare `x`. Measured on fzf at
the time: `ESC` then `x` exited with 130, while `ESC`+`x` in one write fired the
binding. Nothing about that is fzf's fault and nothing about it changed with the
picker, since it is the terminal doing the sending. A function key is the one
thing that survives every client, `F1` being already taken by the binding that
opens the picker.

`Home` and `End` are bound to the ends of the **list**. A text-editing default
would point them at the ends of the query, which in a picker you rarely type into
is a key that visibly does nothing.

`PgUp` and `PgDn` move by the height the list is actually drawn at, so they
follow the popup's size and whether the preview is open. They **stop** at the
ends where the arrows wrap, because holding one to reach the bottom of a long
list should not sail past the end and land back at the top with nothing on the
row to say so.

`Shift-↑` and `Shift-↓` scroll the **preview**, which is a window onto
something longer: a live pane's whole screen, or the last turns of a past
conversation. A pane's preview opens on the **bottom** of its screen, since what
a session is doing is the last thing on it, so `Shift-↑` is how you see what came
before; a past conversation opens at the top and reads forwards. It stops at
both ends, and the offset resets when the cursor moves, because an offset
measured against one session's screen means nothing on the next.

The **mouse** is on by default. The wheel is the arrow keys (one row per notch,
wrapping with them), a click moves the cursor, and a double-click within 400 ms
accepts the row the way `Enter` does. A click outside the list, above it or
below the last row, does nothing rather than guessing. Set `TAIMUX_MOUSE=0`
where capture costs more than it gives: while it is on, the terminal hands drag
selection and tmux's own copy mode to the picker instead.

On selection the target pane is **zoomed** to fill its window. Set
`TAIMUX_ZOOM=0` (in the environment, or the keybinding) to disable that.

Even the **first** scan runs off the loop, so a popup is never blank: it reads
`Looking for agent sessions…` until the rows arrive, and takes keys throughout.
That one was also reported as a stuck picker, an empty box over a session, from
back when the first scan was the one thing the picker still waited on.

With **nothing to list**, the picker says so rather than closing again: a machine
with no agent sessions running, a `Tab` filter nothing is in, a query nobody
matches and an empty past-sessions list each read differently, and each says which key
gets you out. It used to close itself on an empty list, which was reported as
"F1 no longer works" by someone whose machine simply had nothing running: an
empty popup that opens and shuts is indistinguishable from an unbound key, a
missing binary, or a popup that failed to start.

The list **auto-refreshes** so sessions that start or exit show up on their own;
the cursor stays pinned to the same session across refreshes, and so does the
state `Tab` last filtered on. Tune it with `TAIMUX_REFRESH` (timer interval in
seconds, fractional OK, default `1`; `0` disables and leaves just `Ctrl-r`).
What the interval really buys is how quickly a session that starts asking for
you turns `✳` while you are looking at the list, which is most of what the list
is open for. It is not free (a scan is 85 ms on 35 panes, so a second apart is
under a tenth of a core, and only while a picker is open) and it does not go
below 750 ms usefully, since that is how long a captured screen may be reused:
two refreshes closer than that would read one capture twice.
There is no idle gate: fzf needed one because a reload blocked its input
loop and swallowed arrow keys mid-navigation, and a tick in the picker's own loop
is just a redraw. A typed query and the cursor both survive one.

A refresh runs **off the input loop**, on a thread of its own, so the picker
keeps drawing and keeps taking keys while one is out and the rows it already has
stay on screen until the new ones land. One at a time, since a timer that stacked
refreshes would do it on exactly the machine where they are slow. Where one takes
longer than a second the border says `· refreshing`, and where it takes longer
than `TAIMUX_SLOW_REFRESH` (2s) it writes itself down in
`$XDG_RUNTIME_DIR/taimux/restart.log` with what the time went on: how many pane
captures, version probes and ssh calls it made, and how long each kind took.

That is not a hypothetical. The scan used to run **on** the loop, and after an
`F8` sweep restarted 30 sessions the picker sat on the sweep's last screen for
the whole 85 seconds the restarts took: no redraw, no key, and nothing on screen
to say it was alive. Every part of it measured in milliseconds afterwards, which
is why the log now carries the breakdown as well as the fix.

The **bottom border** carries two things: how many rows the query kept out of how
many there are, on the left, and on the right **which taimux drew the list**.

```
┌ agent sessions · live ──────────────────────────────────────────────────────┐
│ …                                                                           │
└ 5/7 ───────────────────────────────────────────────────────── taimux 0.4.0 ┘
```

That stamp is the same string `taimux version` prints. It is worth a permanent
corner because nothing else on screen answers it: the picker is a popup a tmux
binding launches, there is one binary per host, and an update swaps the launcher
under a running tmux server without touching a single pane, so the same keypress
can draw a different version tomorrow. It is dim, and on a popup too narrow for
both it is the half that **gives way**, since the count is the one you read
constantly.

## A terminal that changes size

**Smaller is tmux's job and it does it**: a popup is clamped to fit a client that
shrank, and grown back up to the size it was asked for when the client returns.
The picker sees that as an ordinary resize event and re-lays its rows at the new
width, so rotating a phone to portrait and back needs nothing from taimux.

**Bigger than the popup was ever asked for is nobody's job**, and that is the
gap this fills. A picker opened in portrait was asked for 100% of 80 columns; in
landscape it is still 80 columns wide, on a 140-column screen it was entitled to
80% of. tmux has no command that resizes a popup in place, so the picker does the
only thing that can work: it closes and asks for a new one at the geometry the
binding would choose now, carrying its query, its `Tab` filter, its search and
preview toggles and the row the cursor was on. What you see is a flicker and the
same list, wider.

It only ever does this in a popup that told it so with `-e TAIMUX_POPUP=1` (see
the binding above), because a picker running inline in a pane needs none of it:
tmux resizes a pane with the client already. `TAIMUX_RESIZE=0` turns it off and
leaves the popup at whatever size it opened with.

**And only when tmux can name the client without guessing**, which means exactly
one attached to the session the popup belongs to. `#{client_width}` with no
target answers for whichever client tmux considers current, and with two
attached, say a 213-column desktop and a 46-column phone, a picker opened on the
phone measured its 44-column popup against the desktop, decided it had been
outgrown, closed itself and reopened over there, on top of an unrelated session.
Nothing exposes which client owns a popup (there is no format for it, and
`display-popup -e` does not expand formats, so the binding cannot pass it
either), so with more than one client the picker leaves its size alone.

The reopen goes through `tmux run-shell -b`, which is tmux running the command
itself once the old popup is gone. A detached child of the picker was tried first
and does not work: tmux accepts the request, reports success, and then discards
the popup as it tears down the one the picker was in. Should the reopen fail
anyway, it says so in `$XDG_RUNTIME_DIR/taimux/restart.log` rather than leaving
you wondering where the picker went.

## Searching what a session said

Everything on a row answers **where** a session is: the host, the tmux target, the
directory, the agent, and whatever its title makes of the task. That is the wrong
half of what you actually remember. What sends you looking for a session two days
later is a word from **inside** it: a hostname, an error string, the name of the
thing you were arguing about. None of that is on the row.

So each claude session's transcript is indexed, and typing searches that too:

```
pick ❯ worktree                                                          10/27

  work:6.5       api-gateway: retry-budget-tuning              ⌕ …d it on a worktree off the release branc··
  work:9.4       config-generator: ruff-style-refactor          ⌕ …ing in a scratch worktree, so the main ··
  main:1.3       docs-site: rollback-the-theme-bump             ⌕ …hat worktree is still checked out here,··
```

The **snippet takes the place of the path column**, so a row that appears out of
nowhere says why it did, and the preview shows the first few places the word turns
up, with the term picked out. Nothing to configure and nothing on disk: the index
lives in `$XDG_RUNTIME_DIR` and dies with the boot.

**It is on from the start, in every list.** `Ctrl-t` switches it off, and on
again, for the list on screen only: turn it off to jump by name among the live
sessions and the [past list](#past-sessions) goes on searching what was said. The
border shows `⌕` wherever it is on, and where it is off and a query matches no
row, the list says `Ctrl-t` would search further.

It used to start off everywhere, and what that cost is the one search people
actually reach for. What you remember about a conversation is what was said in
it, a link or an error string, far more often than its title: a merge request
URL pasted into the past list matched no row and the list answered "Nothing
matches", while rses, which always searched content, found the very sessions it
came from (taimux finds four, since its index also keeps the URLs a session
fetched). The past list went on first, and the live lists followed.

Each list reads only the conversations it can show, told apart by file name, so
a keystroke on a live list reads 38 index files here (3.1 MB) and one on the
past list the other 756 (18.8 MB), rather than all 794 every time; searching the
lot was 42 to 57 ms.

The default was once OFF for a safety reason. fzf
reads a pasted line break as Enter, and the only thing stopping the picker
accepting on a paste is that [a pasted line matches no session](#notes). Searching
transcripts hands it something to match: measured over a few hundred real
transcripts, a line of pasted shell config went from matching 0 rows to matching
14, and one of them was plain
prose, so no "does it look like a paste" heuristic can save it. Left always on,
the picker accepts on the paste's first line, closes, and the rest is typed into
the agent in the pane behind. That is the bug the guard was written for, and it
came back the day search shipped, with a host going down behind it. Off by
default, typing matches rows exactly as it always did.

That reason is gone: the picker reads a paste as a paste (see
[the picker](#the-picker)), which is also what made it safe to turn search on by
default.

Three things about how it matches, each of which had to be that way:

- **Substring, not fuzzy.** The row matcher is fuzzy, and a fuzzy query against a
  quarter of a megabyte of prose matches *everything*: the letters of `worktree`,
  in order but scattered, are in any long conversation. So taimux does the
  content matching itself, one plain substring test per whitespace-separated
  term, and puts only the short snippet on the row, which contains what you typed
  and so can be matched the ordinary way, on a row you can see all of.
- **Case-insensitive, always**, on the row and in the transcript alike. This was
  fzf's smart case until now, matching literally as soon as the query carried a
  capital, which is a reasonable default for file names and a poor one for what
  was *said*: two days later you do not remember how a hostname, an error string
  or a URL was capitalised, and one capital anywhere made every term strict at
  once, so a pasted link with a capital in its path quietly matched nothing while
  the same link in lower case matched fine.
- **Three characters minimum.** Below that a term is in every transcript and the
  match would say nothing, so short queries filter on the row alone.

Indexing runs **behind** the picker, never in front of it: a cold pass over two
dozen live sessions is a second or two of `awk`, and the popup has to be up before
that. A list is built from whatever the cache already holds and a refresh is fired
off detached, so the auto-refresh timer shows the new coverage a tick or two
later. The honest cost is that for a moment after the first picker of a boot, a
search finds less than it is about to. Afterwards a refresh only reads the bytes a
transcript has *gained*, which is a few kilobytes for the session you are actually
working in.

What gets indexed is the **prose**: what you typed, what the agent wrote back, and
the names of files you attached. What does not is everything that would drown it:
tool results (file contents and command output, which are most of a transcript's
bytes: 23 MB of transcript here yields 428 KB of prose), tool-call arguments,
subagent sidechains, and the harness's injected catalogues and system reminders.
That last one is not hypothetical: the deferred-tool list alone puts
`EnterWorktree` in every session, and indexing it made `worktree` match 154
sessions instead of the 9 that had discussed one.

**URLs are the one exception**, and they are picked back out of the tool-call
arguments that are otherwise dropped whole. A URL is short, it is specific, and
it is exactly the thing that sends you looking for a session two days later, so
the page an agent *fetched* and the endpoint a command *called* are worth as much
as the ones either of you typed. Nothing else about the call comes with them: a
`WebFetch` contributes its address and not its prompt, a `curl` its endpoint and
not its flags. Tool RESULTS stay out altogether, links and all, because a fetched
page's own content carries hundreds of them; so does anything a
`<system-reminder>` holds, which is why the arguments are read from the JSON key
they sit under rather than swept off the record, a key no prose can spell because
inside a string its quotes would be escaped.

This part is **claude-only** for now, live pane or past session alike. It is not
a limit worth lifting blindly: measured over Gemini and Antigravity histories
here, every single URL their records carry and their prose does not is inside a
tool's *output* or a terminal render, which is the flood the exclusions exist
for. Each of those formats needs its own key, the way claude's `input` is one.

For a **live pane** it is claude-only, like `restart` and `resurrect` and for the
same reason: it has to know which conversation a pane is on, and claude is the
only agent that publishes that. Live rows for other agents still match on what
they show.

A pane that shows a [background session](#in-claude-codes-own-words), agent view
(`claude agents`) included, is searched by what **that** session said, and moves
with it when you pick another off agent view's list. A background session
[no pane shows](#background-sessions-not-attached) is found in its own list.

For a **[past session](#past-sessions)** that limit does not apply, because a
conversation on disk names itself: every agent's history is indexed, so a word
from inside a Gemini chat or an OpenCode session finds it too. Each is boiled
down the same way, and each needed its own exclusions for the same reason claude
needed `<system-reminder>`: Gemini opens a session with a `<session_context>`
block carrying the whole workspace listing, Codex staples an
`<environment_context>` to your first message, and Antigravity adds
`<ADDITIONAL_METADATA>` to everything you type. Indexing any of those would put
every project's file names in every conversation that ever touched it.

**Other hosts' live panes are searched too**, by what each host indexed itself:
once a minute the indexer asks every host it found for `taimux index-dump` over
ssh and files the answer under that host's pane ids (`ha:%6`). An answer is all
that host has, so a pane it leaves out is dropped from the search here, while a
host that does not answer keeps what it had for a day. Their past lists
stay where they are. Each answer is easily megabytes, and for a long time none
arrived: the answer was read only once ssh had exited, ssh could not exit with
more than a pipe's 64 KiB still to write, and the kill at the deadline looked
exactly like an old host with nothing to say. So each host's last fetch leaves a
note in `$XDG_RUNTIME_DIR/taimux/index/.<host>.fetch`, as `<when> <ssh status>
<panes> <why>`: `0 30 ok` is thirty panes searchable, `124 0 timed out` is an
answer that is not getting through, and `127 0 no taimux on that host` says so.

| variable | default | |
|---|---|---|
| `TAIMUX_SEARCH` | `1` | `0` removes `Ctrl-t` and the index entirely |
| `TAIMUX_SEARCH_MIN` | `3` | shortest query worth searching content for |
| `TAIMUX_SEARCH_CAP` | `262144` | prose kept per session, in bytes; the most **recent**, since the opening of a live session is already on its row |
| `TAIMUX_SEARCH_TTL` | `5` | seconds between background index refreshes |
| `TAIMUX_SEARCH_REMOTE` | `1` | `0` leaves other hosts' rows matching on what they show |
| `TAIMUX_SEARCH_REMOTE_TTL` | `60` | seconds between index fetches per host |



## Sessions running background work

A turn can end with work still going: a shell Claude put in the background, a
subagent it sent off, a watcher due to report at seven. The session is
[idle](#what-a-session-is-doing) meanwhile, since its prompt is as free as any
other, so the idle list is where it sits, looking exactly like the sessions with
nothing left to do. Tab's fifth stop is the ones that are not:

```
running background work                                                     2/7

  work:1.1        Watch the deploy and report back   infra/deploy    claude 2.1.243
  ops:3.1       ◐ Fix the flaky CI pipeline          infra/terraform claude 2.1.243
```

A row is here when either sign of that work is up, the same two `restart` reads
before it refuses a session (see [`taimux restart`](#taimux-restart)): the hook
line reads `bg`, which `Stop` writes when its `background_tasks` lists anything
(see [Told, rather than guessed](#told-rather-than-guessed)), or the finished
turn line says so, `✻ Sautéed for 11s · done 11:39 PM · 1 shell still running`.
So these are also the sessions a restart leaves alone for that reason.

Like the outdated stop below it, this one is **not a state**, and it crosses
the states above it: the work outlives the turn that started it, so a session
that has taken a new prompt since is working *and* still has that shell going.
Left open, it empties itself as each piece of work reports back.

The working stop holds these rows as well, whatever their state, since the
list of what is busy is where you look for work still going on. They keep
their own marker there, blank for an idle one, and the list is named for both
halves, `working or running background work`. They leave it as their work
reports back, as they leave this one, and the idle list still holds the idle
ones, since their state has not changed.

Only Claude Code says what it left running, so a session of any other agent is
never in this list, and neither is one on a [host](#sessions-on-other-hosts)
whose taimux predates the field. The stop is always in the ring, as the states
are: it is often empty, but nothing about a machine says it always will be.

## Sessions running outdated code

Claude Code updates itself several times a day and a running session keeps the
inode it started with, so on any machine that has been up a while some of these
rows are executing code that was replaced hours ago. The
[version column](#agent-version) says which ones by painting them **yellow**.
Tab's sixth stop is that same question asked of the whole list:

```
running outdated code                                                       2/2

  work:1.1        Refactor auth middleware      webapp/api      claude 2.1.229
  ops:3.1       ✳ Fix the flaky CI pipeline     infra/terraform claude 2.1.229
```

It is not a state, which is why it sits outside the four that are: a session
waiting for an answer is as far behind as an idle one, so this stop **crosses**
the three states above it. What it holds is exactly the rows `Ctrl-x` and `F8` act on,
and for the same reasons: never a session on
[another host](#sessions-on-other-hosts) (the installed version here says
nothing about what that box would start), never an
[past](#past-sessions) one however far behind it last ran (there is no
process to put back), and never another agent (only claude publishes what it
would take to relaunch it). One predicate answers both the colour and the list,
so the two can never disagree.

Left open, it **empties itself**: a row being restarted, by `Ctrl-x`, `F8` or
`taimux restart`, stays put, marked `↻`, until the session comes back on the
installed version and drops out of the list. `F8` clears the whole of it in one go, after showing you the plan, a pane
[too short to be read](#a-pane-too-short-to-read) included.

The stop is not in the cycle at all where nothing is installed to compare a
version against (no launcher under `~/.local/share/claude/versions/`, or
`TAIMUX_VERSIONS=0`), since every row would then be judged against nothing.
Tab skips it rather than landing on a list that could only ever be empty,
exactly as it skips the past list without a sessions cache.

## Every pane

Every list above holds sessions, so a pane running a shell, an editor or a
`tail -f` is in none of them, and a picker you reach for to move around has
nowhere to send you when that is the pane you want. Tab's seventh stop is every
pane on the server, the sessions among them:

```
every pane                                                                 6/6

  work:1.1        Refactor auth middleware      webapp/api      claude 2.1.229
  work:2.1        logs                          webapp/api        tail
● work:3.1        frontend                      webapp/frontend   nvim
  ops:1.1       ✳ Fix the flaky CI pipeline     infra/terraform claude 2.1.229
  ops:2.1         box ❐ main ● 1 main           ~                  ssh
  box/main:1.4    notes                         ~/notes           bash
```

A pane with no session in it gets a row from what tmux already knows about it.
The **command** it is running stands where an agent's name would, in the grey of
the path, so the sessions still stand out among the shells. The **summary** is
the pane's title when something set one, and the window's name otherwise: tmux
titles every pane with the host name until a program says otherwise, so a shell
at its prompt would read as the machine it is on, on every row. A title with no
letter or digit in it says nothing either, and is passed over the same way.

The list is in **tmux's order**, each session where its pane is, so it doubles
as a map of the server. Everything that works from a pane works here: `Enter`
switches to it, another host's included, the preview shows its screen, typing
filters, and the cursor opens on the pane you came from. What only a session has
does not: there is no state, no version and nothing said to search, and `Ctrl-x`
and `Ctrl-o` say there is no session in it rather than going looking for one.

It costs the picker **nothing it was not already doing**. The host discovery
behind [Sessions on other hosts](#sessions-on-other-hosts) asks tmux for every
pane on each refresh, and now asks for the few fields a row needs along with
them. Nothing about a pane with no agent is read off its process or its screen,
so there is no capture and no `/proc` read for it. These rows come back with
every scan, in a state of their own, `pane`, which is how every other list
leaves them out.

**Other hosts' panes** are in it too: the picker asks each one for
`list --panes`. A host whose taimux predates the flag answers with its sessions
alone, so its other panes are missing from this list and nothing else changes.

The stop is always in the ring, just before the past list (and the
[background sessions not attached](#background-sessions-not-attached), where
that stop is on), which stays the last stop: `Shift-Tab` from the first list
still lands on the past one.

## Background sessions not attached

Claude Code's agent view runs a conversation as a **background session**, a job
with a worker process while it works and none at all once it has parked itself
`blocked` on an answer. A pane shows one only while something attaches to it
(`claude attach <id>`, or a client whose conversation was moved into the
background), so the rest were in no list, and the one place they did turn up was
the wrong one: a job with no pane has a transcript and no pane, which is what a
past conversation looks like, and `Enter` there resumed a conversation agent view
still owns, branching it. Tab's stop after every pane lists them instead:

```
background sessions not attached                                           3/3

  2h      billing: reconcile the ledger              services/billing   claude 2.1.333
  57d   ✳ api: retire the v1 endpoints               webapp/api         claude
  88d   ✳ infra: chase the NIC resets                infra/terraform    claude
```

They come from `claude agents --json`, the documented way to ask: every job agent
view counts as active, running or blocked, and not done, stopped or failed. Each
is listed until a pane shows it, which the pane scan already works out for its
own rows, so leaving those out reads no screen twice. How long ago it last said
something goes where a pane label would, as on the past list, and the version
column is its worker's, painted yellow when it is behind, or empty for a parked
job, which runs nothing. A parked job is listed as waiting on an answer, since
that is what agent view keeps it for.

**Enter** attaches it, `command claude attach <id>` in its directory, which
starts a worker for one parked with none. It opens
[back in the window its conversation last ran in](#back-where-it-ran) when that
window is still there, else in a window of its own, named after it. From then on a pane
shows it, so it leaves this list for the live ones. The **preview** shows what the
job last said about where it stands (for a parked one, what it is waiting for,
read off `~/.claude/jobs/<id>/state.json`), then its last few turns.
**Ctrl-o** hands its conversation over like any other. **Ctrl-x** says what a
restart is for one of these, a respawn, which `F8` does for every outdated one
after showing the plan (see
[Restarting a background session](#restarting-a-background-session)).

Their conversations are **off the past list**, running or parked: a job is not
past, and it is listed once, here, the way a session open in a pane is listed
once, in the live lists. Typing here [searches what was said](#searching-what-a-session-said)
in them, as it does everywhere else.

The stop is in the ring only where agent view has ever run a job (there is a
`~/.claude/jobs`): anywhere else it could only ever be empty. The listing is the
one the session-file reading already caches, so it costs one run of the CLI, a
twentieth of a second, at most every ten seconds while this stop or the past
list is on screen, and nothing on the others. It is this machine's alone for now: another host's
background sessions are not asked for. `taimux detached-rows` prints what the
stop would list.

| variable | default | |
|---|---|---|
| `TAIMUX_DETACHED` | `1` | `0` takes the stop out of the ring, and leaves those conversations on the past list |

## Past sessions

Everything above lists **panes**, so everything above can only find a session
that is still running. The ones you actually lose are the other kind: a pane
closed, a tmux server restarted, a machine rebooted, and a conversation you were
three hours into is now a file nothing points at. The tool that wrote it will
bring it back, but only if you can say *which* one, and by then you rarely can.

Tab's last stop lists them, **across every agent**, but for the conversations
of Claude Code [background sessions](#background-sessions-not-attached) agent
view still runs or holds parked, and for those open in a pane, here or, once
`F10` shows them, [on another host](#sessions-on-other-hosts), none of which are
past:

```
past sessions                                                              712/712

  3h    billing: reconcile the ledger              services/billing   claude 2.1.229
  2d    Docker networking on the spot VM           cloud/platform     opencode
  6d    taimux: debug-tmux-script-issue            ai/taimux          claude 2.1.243
  41d   why are my chrome windows not tiled?       ~                  agy
  119d  Resolve the conflict                       homeassistant/…    gemini
```

How long ago it stopped goes where a pane label would, because that column is the
one thing a past session cannot have and the one thing you sort them by in your
head. **Enter** opens the conversation again, **in its own tool**, in the
directory it ran in, and [back in the tmux window it ran in](#back-where-it-ran)
when that window is still there. The **preview** shows how it left off, the last few turns
with your own prompt among them. And typing here searches
[what was said](#searching-what-a-session-said) from the start, no `Ctrl-t`
needed, which is half the reason to have them: what you remember about last
Tuesday is what was said, not where it ran.

### Newest first, or best match first

The list opens **newest first**, and typing keeps what it matches in date
order, since every list opens [by date](#what-a-session-is-doing). For a claude
conversation that date, and the age on its row, is when it **last said
something**: its last reply, or the end of its last turn, [scheduled
runs](#what-a-session-is-doing) left out here too. It is not when its file
last changed, because every resume appends to the transcript with nothing said,
which used to bring a conversation from September up as yesterday's. The other
agents go by when their store last changed, and a conversation atuin recorded on
another host by the date atuin gives it. Ranking the
matches **best match first** instead, the way fzf does, scatters them across
the months on this list: search for a word from last week and the conversation
you want can sit under older ones that happen to match it more tightly.

**`Ctrl-s`** ranks them best match first anyway, and the border stops saying
`by date`. It is the same key, and the same switch, as on the
[live lists](#what-a-session-is-doing), so it holds through `Tab`, and
`TAIMUX_BY_DATE=0` opens with it off. The cursor stays on the conversation it
was on, so a second press puts you back exactly where the first one started.

It is **not** "leave every match where it stands", which is what fzf's
`--no-sort` does and what was tried first. The ranking was doing a second job
nobody had noticed: the row matcher is fuzzy, so the letters of `ha-bert`, in
order but scattered, are in a dozen rows that have nothing to do with it, and
ranking is what kept those under the rows that actually say it. Against the real
history, with that gone, the top of the list was all noise. So by date puts the
rows that hold **every word as you typed it** first, newest first, and the loose
matches after them, newest first too. The same rows either way; only their
order changes.

### Five agents, three shapes

| agent | where it keeps a conversation | what Enter runs |
|---|---|---|
| Claude Code | `~/.claude/projects/<project>/<uuid>.jsonl` | `claude --resume <transcript>` |
| Codex | `~/.codex/sessions/**/rollout-*.jsonl` | `codex resume <id>` |
| Gemini | `~/.gemini/tmp/<project>/chats/session-*.jsonl` | `gemini --resume <id>` |
| Antigravity | `~/.gemini/antigravity-cli/brain/<id>/…/transcript.jsonl` | `agy --conversation <id>` |
| OpenCode | `~/.local/share/opencode/opencode.db` | `opencode --session <id>` |

Each is read where it is, in whatever shape it is in, and each one had something
in it worth knowing:

- **Gemini names its project directory after a SHA-256** of the path the session
  was opened in, so taimux carries a SHA-256 to read it. Half the directories on
  this machine are hashes and half are friendly labels, depending on which
  version wrote them, and both are resolved through `~/.gemini/projects.json`.
  It also has **two layouts**, one object per line and one pretty-printed object
  holding a `messages` array; the second is 106 of the 132 sessions here, and a
  line-based reader finds nothing at all in it. Both are read by the same code,
  by marker rather than by line.
- **Gemini's id is in the header, not in the filename**, which carries only its
  first eight characters. `--resume` is a recent addition over there and rses
  predates it, which is also the one thing on this page not verified against a
  live tool: Gemini is not installed on the machine this was written on, so the
  flag is what its session-management documentation specifies and everything
  else here was checked against real data.
- **Antigravity keeps the directory somewhere else entirely**, in a
  `history.jsonl` keyed by conversation id, and staples an
  `<ADDITIONAL_METADATA>` block to everything you type. The block is dropped.
- **Codex has two schemas**, and a rollout is one or the other depending on when
  it was written. Their record shapes are disjoint, so both are recognised per
  record, which is what lets a backwards reader that cannot see line 0 read
  either. Its own `state_<n>.sqlite` index is not used: everything the list needs
  is in the rollout, so this keeps working when that database changes shape.
- **OpenCode is a database**, which changes three things: the key is a session id
  rather than a path, there is no transcript to point a handoff at, and its
  fingerprint is a timestamp rather than a byte count. It is read through
  [rusqlite](https://github.com/rusqlite/rusqlite), with SQLite's own
  amalgamation compiled in so there is nothing to find on the host.
  `--no-default-features` drops it and nothing else.

**Nothing is ever written where those tools live.** SQLite creates a `-wal` file
beside whatever path it is handed, so opening `opencode.db` where it lives drops
a file into another program's directory while that program may be running.
taimux opens a **symlink** in its own runtime directory instead, which puts the
`-wal` next to the symlink: same inode, same bytes read, nothing at all written
where OpenCode can see it.

### Only claude can be told apart from a live pane

Which conversation a pane is on is something the agent has to publish, and claude
is the only one that does (see [In Claude Code's own words](#in-claude-codes-own-words)).
So a **claude** session that is open in a pane is left out of this list, because
it is already on every other one. A session belonging to any other agent is not:
taimux cannot tell, and pretending otherwise would mean guessing. The exception
is a Codex, OpenCode or Pi pane while [atuin](#atuin-threads) is capturing it,
which can name the conversation such a pane is writing; that one leaves this list
while it is open, as a claude one does.

That is why this is "past sessions" rather than "ended" ones. It is the history,
and a conversation you happen to be in right now is part of it.

Leaving the open claude sessions out once cost a search. A merge request URL
pasted here answered "Nothing matches" and no more, while the session that had
opened it a week earlier sat in a pane one `Tab` away, so it was taken for a miss.
So where this list keeps nothing for a query, it counts what the live list would
keep for the same one, and says so:

```
Nothing matches https://git.example.com/group/project/-/merge_requests/13
A session still open in a pane matches it: Tab shows it.
```

`Tab`, because this list is the last stop on the ring and the next stop round
lists every live session. The count is the live list's own answer, its `Ctrl-t`
switch included, so the note never promises a row that `Tab` then fails to show.
It is only worked out when this list comes up empty: anywhere else it would be a
second layout on every keystroke, for a line nobody sees. A
[background session no pane shows](#background-sessions-not-attached) is left out
of this list as well, and is pointed at the same way, with `Shift-Tab`, since its
list is the stop before this one.

### Back where it ran

A pane id dies with its pane, so nothing tmux keeps can say where an ended
conversation used to be. taimux remembers it instead: which session and which
window each conversation was last seen in, under
`${XDG_STATE_HOME:-~/.local/state}/taimux/places/`, one small file per
conversation. Two things write it. The [indexer](#searching-what-a-session-said)
records every live conversation it can name, for every agent, each time the
picker opens, and Claude Code's `SessionStart` hook records the pane a session
starts in (or moves onto with `/clear`), which covers a session the picker was
never opened during. It is kept past a reboot on purpose: that is when it is
worth most, once tmux-resurrect has brought the windows back by name and every
id has changed.

Enter then puts the conversation back by the first of these that holds:

0. **The pane it ran in**, when it is still there on the same tmux server and
   sits at the shell claude left behind, waiting at its prompt: the resume is
   typed there, the way a [restart](#taimux-restart) types one (`C-c` to clear
   the line, then the command), behind a `cd` when the shell has moved away
   from the conversation's directory since. Every part of that is checked,
   because the alternative to a new pane is keys typed into a terminal you may
   be using: the pane is alive and not in copy mode, its root is a login or
   interactive shell (not a `sh -c`, the way taimux opens a pane, nor a shell
   running a script), and nothing but that shell is in the terminal's
   foreground. Anything else, or a pane that refuses the keys, falls through to
   the rest of this list.
1. **The window it ran in**, by its id on the same tmux server, wherever that
   window has been moved or however renamed since. The conversation gets a pane
   of its own there, split below the window's last one, and `select-layout -E`
   evens out only the column or row it landed in, so a hand-made layout keeps
   its shape. A window with no room for another pane gets a window beside it
   instead, in the same session, under its name.
2. **A window in the same session under the same name**, which is how a window
   comes back after a reboot. Only a name somebody chose counts: with tmux's
   `automatic-rename` on, every window running claude is called `claude`, so
   that name would pick one at random.
3. **A window of its own in the same session**, when the window has gone and
   the session has not.
4. **A window of its own wherever you are**, when the session has gone too, or
   the conversation was never seen in tmux here.

**A window of its own is named.** tmux would call it after what runs in it,
`claude` or `codex`, in a session whose other windows all carry names somebody
chose. It gets the name of the window the conversation ran in when somebody
chose that one, else the last component of its directory (`~` for the home
directory), and `-n` turns `automatic-rename` off for it, so the name stays put
while the agent runs. A [handoff](#carrying-a-conversation-into-another-agent),
an [atuin thread](#atuin-threads) and a
[background session](#background-sessions-not-attached) get named windows the
same way; a background session also goes back into its conversation's window.

**Conversations that ended before any of this** are found in
[tmux-resurrect](#taimux-resurrect)'s saves, which `taimux resurrect` fills
with each claude pane's `--resume <transcript>`, next to its session, window
index and the window's name. Each host reads every save once, on its first
indexer pass with this version, oldest first so the newest says where each
conversation was last, and `taimux places backfill [DIR]` does it again by
hand. A save holds no ids, so what it seeds is matched by session and name
only, and it never replaces a place recorded live. `taimux places` lists them
all, newest first, saying which kind each one is.

The record is forgotten once nothing could resume it: when its conversation's
file is deleted, or, for a conversation kept in a database rather than a file,
180 days after it was last seen. That runs at most once a day, and never by
whether the sessions cache still lists the conversation, since a picker run
against a throwaway tmux server, or the [demo](#demo), has a cache of its own.

### A few decisions worth knowing

- **There is no cap.** There used to be one, at the newest 200, and what it cost
  was exactly the sessions you go looking for: a conversation from last month is
  the one you cannot find any other way, and it is also the first one a recency
  cap drops. With 572 claude transcripts here, two thirds of the history was
  invisible and nothing on the list said so. `TAIMUX_SESSIONS_MAX` still exists
  for a machine that wants a bound back; it defaults to `0`, meaning none.
- **Enter refuses if the directory has gone**, rather than falling back to
  `$HOME`. A session resumed in the wrong directory writes its history into a
  different project, and does it silently.
- **Not the pane you came from**, unless it is the conversation's own. The
  picker is opened *from* somewhere, and taking that pane would be a jump that
  destroys where you jumped from. A conversation goes
  [back where it ran](#back-where-it-ran): its own pane when that one is idle
  at a shell, else its window, else a window of its own.
- **`Ctrl-x` says so.** There is no process to restart and no pane to type into,
  so the restart key explains itself instead of looking like a key that did
  nothing.
- **An untitled session shows its last prompt.** A session can end before it was
  ever titled (a short one, or one that was cleared), and the prompt it was last
  given identifies it far better than `(no title)`. One of the ones here turns out
  to be the tail of a pasted config file, which is exactly the session you would
  go looking for. For the agents that record no title at all, the opening prompt
  *is* the title.
- **Subagents are not sessions.** A claude subagent writes to
  `projects/<proj>/<session>/subagents/agent-*.jsonl`, and a workflow's goes a
  level deeper still. Those are sidechains of a conversation that is itself in
  the list, they carry no title and no directory, and resuming one opens
  something nobody ever had a pane on. 72 of them were on this list; they are
  not now.
- **It is local-only**, on the same rule as [restart](#taimux-restart): a
  conversation lives on the box that had the pane, and resuming one is a command
  in a directory over there.

The list comes off a cache the [background indexer](#searching-what-a-session-said)
builds in the same pass, so it costs the picker nothing to open.

### What a pass costs

A pass has to answer two questions about every conversation: what a row says
about it, and what it said. Both used to be answered by reading it, and going
from 200 conversations to 712 made that a thirty-second pass. It is **1.1s cold
and 0.12s warm** now, over more than three times the history, and every part of
that came from measuring rather than guessing:

- **Ask before reading.** A conversation reports a fingerprint (a file's length,
  a row's timestamp) for a `stat` or an indexed lookup. Reading it to find out it
  had nothing new was a gigabyte of I/O per pass.
- **Read the tail, not the file.** Everything a row says is restated near the end
  of a transcript, so a 37 MB conversation costs the same as a small one.
- **The prose extractor was quadratic**, and had been since before any of this:
  pulling one JSON string out of a record copied everything from the match to the
  end of the LINE, three times, and a record holds many strings. 978 MB of
  transcripts took 14s to extract and take 1.6s now. That fix helps every live
  session too.
- **A shared queue, not a slice each.** Conversation sizes are skewed by two
  orders of magnitude, so cutting a recency-sorted list into four equal counts
  put three quarters of the bytes in one piece: 0.2s, 0.2s, 0.4s and 13.1s.
  Threads that take the next conversation as they finish the last cannot be
  handed the wrong share.

| variable | default | |
|---|---|---|
| `TAIMUX_SESSIONS` | `1` | `0` takes the stop out of the Tab cycle |
| `TAIMUX_SESSIONS_MAX` | `0` | a cap on how many conversations are tracked, newest first; `0` is none |
| `TAIMUX_DEAD_TURNS` | `6` | turns of the conversation the preview shows |
| `TAIMUX_INDEX_THREADS` | half the machine, at most 4 | threads a pass reads with |

## Carrying a conversation into another agent

The list above answers "where did that session get to". **`Ctrl-o`** answers the
question that usually comes next: continue it somewhere else. A Codex session you
want Claude to finish; a Claude session whose directory you want Gemini to look
at. It is the thing rses existed for, and the reason a conversation is worth
finding in the first place is often that you want a different tool on it.

It opens a new window running the target agent with one prompt already typed,
named after the window the conversation ran in when somebody chose that name,
else after its directory (see [back where it ran](#back-where-it-ran)):

```
Continue this work. You are picking up from a Claude Code session.
Work in: /home/you/workspaces/billing
Branch: main

Task:
  billing: reconcile the ledger

Recent commits:
  8f2c1ad fix: the rounding on partial refunds
  …

Uncommitted changes:
   M src/ledger.rs

Recent conversation (6 messages):
  User: the totals are off by a cent on refunds
  Claude Code: That is the rounding in `apply_refund`. …

Full session transcript: /home/you/.claude/projects/…/8c1f….jsonl
Read this file if you need the complete conversation history.
```

Four things, in the order a model reads them: **the instruction** first, because
that is what it acts on; **the task**; **the git state**, which is the ground
truth of what was actually done and the half a conversation is worst at reporting
honestly; and **the last turns**, yours and its. Then a pointer to the
transcript, which is why the turn budget can stay small: the prompt is an
orientation, not an archive. (OpenCode keeps its conversation in a database and
so has no file to point at; everything it hands over is in the prompt.)

`Ctrl-o` works on a **past** row and on a **live claude pane**, which is the
other half of it: handing off what you are in the middle of is the common case,
and taimux can resolve a live claude pane to its transcript by the same ladder
[restart](#taimux-restart) uses. A live pane running any other agent refuses and
says why, on the rule above.

The menu offers only the agents actually on your `PATH`, the one the
conversation came from first, the way atuin's own chooser puts it: through
[atuin](#atuin-threads), **resume** (left out on a live pane, which is open
already) and **fork**, a new session with the same history; without it, a
prompt in a fresh session. It used to be left out, since continuing in the tool
that already has the conversation is **Enter**, but on a thread from another
machine nothing on the menu then said which tool it had been.

Each target is started the way that tool takes a prompt interactively, which is
not always the obvious flag: `opencode --prompt` rather than `opencode run`, and
`agy -i` rather than `agy --prompt`, both of which would otherwise answer once
and exit.

The same thing without the picker:

```sh
taimux handoff <row id>                  # print the prompt
taimux handoff <row id> --to codex       # open a window running codex on it
taimux handoff <row id> --to codex --print   # …show the command line instead
taimux handoff <row id> --to codex --prompt  # a prompt even where atuin could carry it
taimux handoff <row id> --fork           # fork it in its own agent, through atuin
```

A row id is what `taimux dead-rows` prints (`dead:<agent>:<key>`), or a local
claude pane id.

Where [atuin](#atuin-threads) captures the conversation and knows the target
(Claude Code, Codex and OpenCode), it carries the **whole** conversation over
instead of a prompt, and the menu says which way each target goes.

| variable | default | |
|---|---|---|
| `TAIMUX_HANDOFF_TURNS` | `6` | turns of the conversation the prompt carries |

## atuin threads

[atuin](https://atuin.sh) 18.24 and later can capture agent sessions as
**threads** (`[threads] capture = true` in its config, or `atuin threads
enable`): its daemon keeps Claude Code, Codex, OpenCode and Pi conversations in
its record store and syncs them between machines like shell history, and records
which conversation forked or continued which. Where it does, taimux uses it for
what it cannot do from this disk alone. It asks the `atuin` binary for
everything and never reads atuin's database, whose schema is atuin's business.

**Other machines' past sessions.** The past list reads each agent's files where
they lie, so it ends at this machine, and the [ssh federation](#sessions-on-other-hosts)
only ever asks another host about its panes. Threads only atuin has join the
list among this machine's, as `dead:atuin:<atuin id>` rows: another machine's
conversations, and those of an agent taimux has no reader for. The agent column
shows their agent, and the version column the host they were recorded on
(`claude @ha`), or `atuin` where atuin does not say. The ones from other hosts
stay off the list until `F10` brings them in ([only this machine](#only-this-machine)).
Left out:

- a thread whose session is on this disk, which is already on the list under its
  own agent, unless atuin's copy said something more than five minutes after
  this disk's last did. A conversation copied to another machine and carried on
  there is still one thread, so the copy left here would stand in for it, dated
  the day it stopped and searched only up to there: atuin's row replaces it, and
  Enter catches this disk's copy up before resuming it. atuin keeps the host
  that first recorded a thread, so such a row can show this machine's name;
  its directory tells where it went on;
- a subagent's thread (a Task agent, a workflow agent, an OpenCode child
  session), which atuin's own picker hides the same way. The listing is flat,
  and here those outnumbered the conversations they work for five to one.

**Forks under their originals.** A conversation forked or continued from
another (Claude Code's own forks, `atuin resume --fork`, a continuation in
another agent) is listed straight under the one it came from, `↳` before its
title, whichever machine either is on: atuin links them, and a local row is
matched to its thread by the session id atuin knows it by. A tree goes where its
newest member would, so a month-old conversation forked an hour ago comes up
with the fork, its age column still its own. A fork whose original is not on
the list (open in a pane, or a subagent's) is a row of its own.

**Which host.** atuin records a host only as an id, so every host's taimux
writes its own name against that id in atuin's synced key-value store
(namespace `taimux`), and each host reads the others' names from there: no host
needs to be reachable for its name to show. The name is the first label of the
hostname, or `TAIMUX_HOST` for a machine known by something else (a laptop
named by its asset tag); a host that has not written one shows by the end of its
id (`@41341acf`), as in atuin's own picker. This needs atuin 18.24.4 or later,
whose threads JSON carries the `host` field and whose `atuin info` prints this
host's id ([atuinsh/atuin#4600](https://github.com/atuinsh/atuin/pull/4600));
with an older one the rows show `atuin` there instead.

**Live Codex, OpenCode and Pi panes.** Those agents do not publish which
conversation a pane is on, the way Claude Code does, but atuin records what
each writes and where. A live pane is matched to the conversation its command
line names (`codex resume <id>`, `opencode -s <id>`), else to the newest of
that agent's threads in the pane's directory, on this host, that has said
something since the process started. That is what lets `Ctrl-o` hand off such a
pane, and what takes its conversation off the past list while it is open. Two
panes of one agent in one directory are refused instead, since atuin's record
says which conversation was written there and not from which pane.

**atuin's search beside taimux's.** In the past list, the query also goes to
`atuin threads search` on a worker thread, and what it finds joins the list when
it lands, with atuin's own snippet: it matches whole words, across every
machine, over the tool calls' input and the files they changed as well as what
was said, which taimux's substring index does not cover. A row both found shows
taimux's snippet, which has the words as typed. `taimux atuin-search <words>`
prints what it would add.

The indexer reads each such thread once with `atuin threads show`, and again
only when its `updated_at` moves: what was said goes into the search index like
any other past conversation's, so typing in the picker matches it, and its last
turns are kept in `$XDG_RUNTIME_DIR/taimux/atuin/` for the preview, which then
reads a file (3 ms, against 70 ms asking atuin). **Enter** runs
`atuin resume <id> --print` and opens what it prints in a new window: atuin
writes the conversation out as its agent's own transcript first, then picks the
directory (the conversation's own when it exists here, else the same place in a
checkout of the same repository, else where taimux was opened from). Once it is
written out, the conversation is on this disk, and from the next pass on it is
listed under its own agent instead.

atuin is run as its own binary: where `PATH` reaches it through a mise shim, mise
is asked once per process where the binary is, since the shim works that out
again on every call (20 ms of a 22 ms `atuin --version`). Not through atuin's
daemon, which answers only a client of its own exact build (`x-atuin-build`) and
has no protocol version for anyone else to hold on to; resume, fork and `--in`
are not the daemon's to do anyway.

**A handoff that carries everything.** `Ctrl-o` normally hands over a prompt:
the task, the git state and the last few turns, pointing at the transcript. For a
conversation atuin captured, going to an agent atuin knows (Claude Code, Codex
or OpenCode), it runs `atuin resume <id> --in <agent> --print` instead, which
writes the conversation out as a new session of that agent, tool calls and their
results included, linked back to the original as a continuation, and taimux
opens it in a new window. Gemini and Antigravity still get the prompt. The agent
the conversation came from leads the menu with `atuin resume <id> --print`
(resume) and `atuin resume <id> --fork --print` (a new session of the same
agent with the same history, the original left alone). If atuin refuses (a
session that went different ways on two machines, for one), the reason is shown
and `p` hands it over as a prompt instead.

Nothing here happens without atuin: no `atuin` on `PATH`, capture off, or
`TAIMUX_ATUIN=0`, and there are no atuin rows, no tree, no host names and no
atuin search, and every handoff is a prompt.

| variable | default | |
|---|---|---|
| `TAIMUX_ATUIN` | `1` | `0` leaves atuin alone entirely |
| `TAIMUX_ATUIN_TTL` | `30` | seconds between two listings of atuin's threads |
| `TAIMUX_ATUIN_HITS` | `50` | most hits atuin's search adds to the past list |
| `TAIMUX_HOST` | hostname | the name this host writes against its atuin id |

## Sessions on other hosts

A pane holding `ssh <host> -t tmux …` is a window onto a whole other tmux server,
and everything above is blind to it: those sessions are not this server's panes
and not this box's processes. They are listed anyway, labelled by host, once
`F10` turns [local only](#only-this-machine) off:

```
  work:1.1      ✳ Refactor auth middleware      webapp/api        claude 2.1.229
  box/main:1.7  ◐ infra: chase the NIC resets   ~                 claude 2.1.246
  box/main:2.2    torrent client: bump to 0.16  workspaces/torrent claude 2.1.246
  lap/main:2.4    notes: tidy the inbox         home/you          claude 2.1.245
```

**Nothing to configure.** Whatever your panes are already ssh'd into *is* the
list. A host is discovered from the pane's own foreground `argv`, which is
already being read for every pane, and it joins the moment taimux is installed
over there. Discovery beats a config file on three counts that all follow from
the same fact: the pane's connection already exists. Its `ControlMaster` is warm,
so a fetch is a tenth of a second rather than a handshake; the host drops off the
list when its pane goes; and it arrives with its jump target already identified,
because the pane it was found in *is* the way back to it. `TAIMUX_REMOTE=0`
turns the whole thing off, while local only (below) only hides it.

Each host is asked about **itself**, with `taimux list`. Nothing reaches in: the
hook state, the screen reading, the version, the transcript are all resolved on
the side that can actually see them, and the local tool only merges the replies.
That is also why `list` is deliberately local-only: it is the wire format, so a
host answering with remotes of its own is what would make a cycle (two boxes
ssh'd into each other) possible, and it simply cannot.

**However the ssh lands**, the answer is the same. The far side's `taimux` can
start with next to no environment: Tailscale SSH runs a command with no locale
and no `XDG_RUNTIME_DIR`. So every tmux it runs gets `-u`, because tmux turns the
tabs of a listing into `_` for a client it does not take for UTF-8, and a host
reached that way used to answer with no rows at all. It also looks for its state
under `/run/user/<uid>` when the variable is missing, which is where its own
sessions put their index.

Being the wire format, it also keeps its shape. A picker keeps only rows of the
fields it knows and says "its taimux answers in another format" for the rest, so
`list` prints the eight every taimux reads, the ninth, when each session last
said something (what the lists are sorted by date on), only to a picker that asks
with `list --since`, and the tenth, whether a finished turn left work in flight
(what the [background stop](#sessions-running-background-work) lists), only to
one that asks with `--background`. The [model](#model-and-effort) is the twelfth,
only with `--model`, after an eleventh that is always `-` there, and the
conversation the pane is on the thirteenth, only with `--session`: the asking
picker leaves it off its [past list](#past-sessions). `--panes` is asked the same way, and adds a
row for every pane running no agent, for the [every-pane list](#every-pane): a
picker that predates it would show those rows in every list. A taimux too old to
know a flag ignores it, and answers the fields it always did: its sessions are
listed as before, simply sort after the dated ones, and are never in the
background list.

**Enter** puts that host's tmux on the pane you picked, *then* takes you to the
pane ssh is running in, so the window is already right when you land. The remote
server is driven over ssh as a peer rather than by typing at it, which is what
keeps the nested-prefix problem out of this entirely. **Preview** works the same
way, rendering the pane where the pane is. A host that has gone quiet since the
list was built still takes you to its pane, because that is where the dead
connection is; a host whose pane has *closed* since then refuses, and says so.
Enter is the one key here that must never look like it did nothing.

That host may have **more than one client** attached, such as a laptop with its
own terminal open on the same tmux you reach from a desktop. Left to itself, its
tmux would move whichever client saw a key last, which is the laptop's screen,
and the jump would only land on the second try. So the client moved is the one
in *your* ssh pane, picked out by the `$SSH_CONNECTION` it was started with: the
jump's ssh shares the pane's `ControlMaster` connection, so the far side gives
both the same one. Without a shared master (or on a host with no `/proc`)
nothing matches, and the host's own choice stands. The cursor placement below
asks the same client.

Pressed from **inside** a nested session, the pane you are in is the ssh pane,
which is not an agent row at all, so the picker would open on whichever local
session sits nearest that pane precisely when you were already looking at one of
the sessions in the list. The
current pane is therefore translated into that host's own current pane, and the
`●` marker and the opening cursor land on the row you are actually on. That one
is asked live rather than read off the cache: it changes the moment you move
around over there, and a few seconds of staleness would put the cursor on the row
you just left, which is a worse answer than not placing it at all. It is bounded
tighter than anything else here (`TAIMUX_SSH_CUR_TIMEOUT`, default `2`) because
it happens in the opening frame, and a host already known to be down is not asked
at all: failing it costs the cursor placement and nothing else.

**Restarting does not.** `ctrl-x` on a remote row hands you the line that would
do it (`ssh <host> taimux restart --pane %6`) rather than half-doing it here: a
restart reads `/proc`, resolves a transcript under `~/.claude` and sends keys to
a tmux pane, all of which have to happen where the session is.

**[Searching what a session said](#searching-what-a-session-said) does**, and it
is the one part of federation that moves real bytes: each host indexes its own
sessions and hands the blobs over on request, and they are filed here beside the
local ones so a keystroke is still one pass over one directory. That is why it
has a TTL of its own, a minute rather than the three seconds a *list* is worth:
what was said in a session does not go stale on the timescale a pane's state
does. A host running a taimux that predates this answers with nothing, and its
rows go on matching what they show. Nothing breaks, and nothing has to be
upgraded in step.

Nothing on the refresh path waits on the network. A host with **nothing** cached
is fetched once, in parallel with the others, so the first picker after a reboot
is complete; after that a reply is served as it stands and refreshed behind the
picker, landing on the next tick. That matters because the refresh is on the
picker's critical path: a host over the network may cost the list its freshness,
never its responsiveness. Steady-state
cost of the whole feature: ~5 ms per host per refresh.

A host that **stops** answering keeps its place as one row saying so, since a
host silently vanishing looks exactly like a host with no sessions on it. Only
one that has answered before, though: a box that has simply never had taimux
installed is not an outage and does not get a row. Failures are cached for a
minute rather than seconds, so a sleeping host is not re-probed on every tick.

| variable | default | |
|---|---|---|
| `TAIMUX_REMOTE` | `1` | `0` disables federation entirely |
| `TAIMUX_REMOTE_TTL` | `3` | seconds before a reply is refreshed |
| `TAIMUX_REMOTE_FAIL_TTL` | `60` | seconds before a failed host is retried |
| `TAIMUX_HOSTS_TTL` | `5` | seconds before the host list is rediscovered |
| `TAIMUX_SSH_TIMEOUT` | `4` | hard limit on any one remote call |
| `TAIMUX_SSH_CONNECT_TIMEOUT` | `2` | ssh `ConnectTimeout` |
| `TAIMUX_SSH_CUR_TIMEOUT` | `2` | limit on the opening "which pane are you on" |

Two things worth knowing. A pane where you ssh'd in and then typed `tmux attach`
by hand cannot be told from a plain login shell and is not found; launching the
attach from the ssh command line is what makes it visible. And version staleness
is judged against the launcher on *this* box, so a remote version is reported but
never painted yellow: that host's own taimux is the one that knows.

### Only this machine

**The picker opens with only this machine's rows**, and **`F10`** (`Ctrl-f`)
puts every row about another machine on the list, a second press taking them off
again: the sessions over ssh, the row a host that stopped answering keeps, and in
the [past list](#past-sessions) the conversations [atuin](#atuin-threads)
recorded on another host. The border says `local` while they are off it. It is one switch for every list, holding through `Tab` and across a
[resize](#a-terminal-that-changes-size), as `Ctrl-s` does, and the cursor stays
on the session it was on wherever that session is still listed.

It is a filter, not `TAIMUX_REMOTE=0`: the other hosts are still asked on every
refresh, behind it, so a press shows them at once rather than after a round of
ssh. A list it empties says how many rows it is hiding and names the key, since
an empty list with the switch on reads exactly like a machine with nothing
running. Set `TAIMUX_LOCAL=0` (in the environment, or the keybinding) to open
with every host on.

In the past list, only a conversation atuin **names** another host for goes.
One atuin recorded here stays, a Pi conversation included, though only atuin
can list those. So does one atuin names no host for (an atuin before 18.24.4),
since nothing says it is elsewhere. atuin keeps the host that first recorded a
thread, so a conversation started here and carried on on another machine still
counts as this one's.

| variable | default | |
|---|---|---|
| `TAIMUX_LOCAL` | `1` | `0` opens the picker with every host on, `F10` still switching |

## Putting a Claude Code session back

Everything above is about *finding* a session. Three subcommands are about
putting one **back**, and they are Claude Code specific because the thing that
makes it possible is: a session lives as a JSONL transcript under
`~/.claude/projects/`, and `--resume` takes one.

All three share one question, *which conversation is this pane on?*, answered
by a ladder that **refuses rather than guesses** at the bottom, because resuming
the wrong conversation pulls another pane's history in and orphans the work that
was actually here:

1. **`claude attach <id>` in the live argv**, which names its session outright
   and settles the question either way. It comes before the pane map because an
   attach client fires no hook: a map for its pane was written by whatever ran
   there before, typically the conversation that was backgrounded into the very
   session it now attaches to. It is also the one shape that can put a pane on a
   conversation from *another* directory (attach runs wherever you happen to be,
   while the session keeps the project it was created in), so its id is looked up
   across every project rather than under the pane's cwd. Only as the *first*
   argument: a flag in front of it shifts it out of the subcommand slot and claude
   reads the whole line as a prompt instead. An id matching more than one
   transcript is refused rather than guessed at;
2. the **pane map** written by a `SessionStart` hook, which is rewritten on
   startup, resume, `/clear` and compact alike, so it tracks a session that
   changed conversation mid-life. Checked against the pane's cwd, which is what
   stops a nested `claude -p` (it inherits `$TMUX_PANE`) handing over its
   throwaway session;
3. an explicit **`--resume` in the live argv**, which covers every pane a
   previous restart relaunched. An id is looked for under the cwd's project, but
   a path is taken wherever it points, since that is how a resurrected pane and a
   conversation carried into another directory run: Claude Code keeps writing to
   the file it was given, while its hook names one under the cwd's project that
   does not exist. A *forked* session is the trap: it runs as
   `--session-id <new> --fork-session --resume <PARENT>`, so the `--resume` value
   names somebody else's conversation and the id is taken instead;
4. the **pane title** against the titles each recent transcript recorded, in both
   prefix directions and with or without the title hook's `<project>: ` prefix;
5. when several sessions share a title, a **`tool-results` path in the pane's own
   scrollback**, which is pane-anchored evidence. Only ever used to narrow an
   existing title match, never alone;
6. a project directory holding exactly **one** recent transcript.

### `taimux restart`

Claude Code self-updates by writing a new binary under
`~/.local/share/claude/versions/` and repointing the launcher symlink. A running
session keeps executing the inode it started with, so it stays on its old version
until something restarts it, and nothing in the CLI does. Updates land several
times a day, so stale panes are the normal state.

```sh
taimux restart          # print the plan, then ask (dry run with no terminal)
taimux restart -y       # restart without asking
taimux restart -n       # print the plan and stop
taimux restart -n --include-current   # panes already up to date too
```

Every confirmation here takes **`Y` as its default**, so `Enter` goes ahead with
the plan it has just printed. Anything that is not `Enter`, `y` or `yes` cancels,
including a read that fails outright, and that is stricter than `[Y/n]` usually
reads on purpose: see [the note under `F8`](#usage).

Only panes **behind** the installed version (see `--include-current` below), and
only **idle** ones unless `--include-busy`: the transcript is appended per
*completed* message, so restarting a working session drops its in-flight turn. A
pane is settled when its screen shows a plain empty prompt box, no dialog is
waiting, nothing is typed but unsent, and its transcript has been quiet for 45s.
An idle pane with **work still in flight** waits for `--include-busy` too, since
a shell or a subagent its last turn left running is a child of the session and
dies with it: the hook line reading `bg`, or a turn line ending `· 2 shells still
running`, is enough. `taimux state <pane>` says so on a line of its own, since the
list shows such a pane idle.

The dialog check is **never** skipped, `--include-busy` or not: an `Enter` sent to
a pane showing a permission prompt picks its highlighted option and approves a
tool call nobody approved.

**One run at a time.** A sweep of thirty sessions takes minutes, and a second one,
or a `Ctrl-x` on a pane it has not come to yet, waits for it: from the plan to the
last pane a run holds `$XDG_RUNTIME_DIR/taimux/restart.lock`, which the kernel
lets go of if it dies. The run that waited makes its plan then, leaving out what
the one before it has just restarted. Run at once, two of them typed into the
same panes. A dry run waits for nothing, and a run that asks does not hold
anything while it waits for the answer. Just before it touches a pane, a run also
checks that the session there is still the one it planned for, and leaves the
pane alone, saying so, when it was closed or restarted by hand meanwhile.

A pane with **no shell under claude** is **respawned** rather than typed into.
The resume command normally goes into the shell claude leaves behind, but a pane
whose own process is claude (opened as `tmux new-window 'claude ...'`, which is
how taimux opens one itself), or a `sh -c` that exits with it, would close the
moment claude does and take the session with it. So the restart turns that
pane's own `remain-on-exit` on before touching claude, and once claude has exited
runs the resume command in the dead pane with `tmux respawn-pane`, in claude's
directory. The pane comes back the way it was opened, with the new claude as its
own process and tmux's environment, as a new window gets. The pane's
`remain-on-exit` is then put back as it was, and the plan's line for such a pane
ends `no shell under claude: the pane is respawned`. Should tmux refuse the
respawn, the pane stays there, dead, and the run prints the `tmux respawn-pane`
line that brings it back. Should a pane still vanish during a run, the run says
the session was **not resumed**, prints the command that resumes it, and counts
it as lost rather than as left alone.

`--include-current` takes panes **already on the installed version** as well
(`F8` twice in the picker, see [Usage](#usage)),
for a restart wanted for some other reason: a session reads its environment and
some settings only when it starts (Claude Code fixes the scratchpad path it hands
the model, for one, so a changed `CLAUDE_CODE_TMPDIR` reaches a session only
through a restart). It lifts the version guard and nothing else. Busy panes, work
in flight, a dialog, an unsent draft and the pane taimux runs in are all still
left alone with their reasons, a pane showing a background session has its
worker [respawned](#restarting-a-background-session) as a stale one would, and
the plan marks such a pane `already current` rather than showing an upgrade.
Background sessions no pane shows are not included: the flag is about panes.

A restarted session comes back in the **permission mode it is in**, auto, manual,
plan or accept edits, rather than the one it was launched in. A plain `--resume`
does not carry it: measured on 2.1.319, a session left in accept-edits mode came
back in the startup default, which with `defaultMode: "default"` put every
session flipped to auto back in manual. So the command gets the current mode as
`--permission-mode`, replacing any the session was launched with. It is read
off the footer under the prompt box first, `⏵⏵ auto mode on (shift+tab to
cycle)`, because a `shift+tab` at an idle prompt fires no hook and writes nothing
to the transcript, so the footer is the only thing that moves; and a restart
only acts on an idle pane with no dialog over it, which is exactly when that
footer can be read. The hook line's mode, the mode of the session's last turn,
fills in where the footer names nothing, and with neither the argv is replayed
as it stands. A session launched with `--dangerously-skip-permissions` keeps
bypass on its `shift+tab` cycle through `--allow-dangerously-skip-permissions`,
and starts in bypass again only if it is still in it.

It comes back at the **effort it is at** too. A plain `--resume` brings back the
model of the last reply and not the effort, measured on 2.1.355: a session put at
`max` with `/effort`, which saves nothing, came back at its model's own level. So
the command gets the current one as `--effort`, read as [`taimux
model`](#taimux-model) reads it, unless that is the level `settings.json` gives
the model anyway. The model is passed as `--model` when it is not the one of that
last reply: a resume forgets a `/model` nothing has been said since, and a
`--model` the session was launched with would undo one.

### `taimux model`

A new model comes out and every open session stays on the one it started with.
Claude Code changes one session at a time; this changes every session on a given
model.

```sh
taimux model                      # which model and effort each session is on
taimux model O5.5/xh O5.6/xh      # print the plan, then ask
taimux model O5.5/xh O5.6/xh -n   # print the plan and stop
taimux model O5.5 O5.6 -y         # at any effort, each keeping its own
taimux model O5.6 O5.6/max        # the effort alone
```

A model is spelled `O5.6`, `opus-5-6` or `claude-opus-5-6`, and an effort `l`,
`m`, `h`, `xh`, `mx` or in full. A full id is handed to `--model` as typed, which
is what a provider with ids of its own needs. An alias such as `opus` is refused,
since which version it means changes under it. Nothing checks that the model
exists or that the account has it: the plan shows the id it would use.

**In the picker it is `F12`** (`Ctrl-e`): a menu of the models and efforts in use
with how many sessions are on each, then one of where they can go. `↑` and `↓`
move, `Enter` picks, and in the second `←` and `→` go through the efforts of the
model highlighted:

```
taimux: move opus-5-5/xhigh to which?

  ▶ 1  opus-5-6           same effort ›
    2  fable-5-2          same effort
    3  opus-5-5           max
    t  type another
```

It lists the other models in use or with settings in `settings.json`, each
starting at the effort its sessions are at already, then the model they are on,
for its effort alone. `t` types one that is not listed. A number or its function
key picks a line outright, at the effort it shows. The plan is then drawn and
asked about as `F8` draws its own, and the restarts run detached the same way.

It is a [restart](#taimux-restart), so everything said there holds: the plan, the
`Y` default, `--pane`, `--include-busy`, and every guard. A session that is busy,
holds a draft or was active in the last 45s is left alone with its reason, and
running the same command again later picks up only those. It takes sessions
already on the installed version, and an outdated one comes back on that version
too. Like a restart, it is about this machine: `ssh <host> taimux model ...` for
another.

**Why not type `/model` into each pane?** Measured on 2.1.355: on a conversation
with a warm cache `/model <id>` opens a `Switch model?` dialog, and both it and
`/effort` save what they are given as the default for every new session.
`--model` and `--effort` on a resume do neither. Either way the next turn
re-reads the whole conversation uncached, which is what that dialog warns about,
so moving many long sessions at once has a cost.

What a session is on is read from its transcript, where each reply carries its
model and effort and `/model` and `/effort` leave a line. The flags it was
launched with outrank whatever was recorded before it started, and for a
[background session](#restarting-a-background-session) those are its job's,
since its worker is a spare process that was handed the job. An alias there,
`--model opus`, means what the Claude Code release running the session takes it
for, which differs from one to the next (2.1.353 has it as Opus 5.5, 2.1.355 as
5.6): that binary is asked, once per release and without calling a model, and
the answer is kept in `$XDG_RUNTIME_DIR/taimux/alias/`. With neither, a resumed
session has kept its model and **not** its effort, which starts over at the one
`modelSettings` in `settings.json` gives that model; with none there, `taimux
model` shows `opus-5-5/?` until the next reply. An effort pinned by
`CLAUDE_CODE_EFFORT_LEVEL` outranks the flag, and this does not see it.

The flags stay on the session's command line, and a later `restart` or
[`resurrect`](#taimux-resurrect) brings them up to date with what the session is
on by then before replaying them.

A [background session](#restarting-a-background-session) is listed and never
moved, since `claude respawn` takes no model: `claude attach` it and type
`/model`. So is the pane taimux runs in.

### Restarting a background session

A pane showing a [background session](#in-claude-codes-own-words) is judged by
the version of the worker running it, as its row is, and is **never retyped**:
that would resume the transcript the pane started on, branching a conversation
that carries on in the worker. Agent view's supervisor restarts a worker that
has fallen behind on its own, but only one with nothing attached to it (2.1.299's
`respawnIfIdleStale`), so it never happens while the pane stays attached.

So the restart asks the supervisor for it, the way Claude Code documents:

```
  %115  main:1.7       homeassistant-config2: debug-zlinky-ota-failure
        2.1.332 -> 2.1.333, background session 58b11e6b, idle
        claude respawn 58b11e6b, then command claude attach 58b11e6b
```

`claude respawn` (2.1.333) stops the worker and resumes the same conversation,
under the same id and in the permission mode it was in, in a new one, in about
half a second, and it does so with a client attached. The pane's client is then
taken off it and the pane attached again:

- a **`claude attach <id>`** pane's client exits by itself when its session
  restarts (`Session <id> has exited`),
- a pane whose **conversation was moved** into the background runs agent view's
  client, which goes back to its list (`That session was stopped`) and stays.
  It is ended with **SIGTERM, never with keys**: a key reaches whichever session
  the client shows, so a client showing some other session would hand that
  session's worker two Ctrl-Cs. A signal reaches the client alone, which holds
  no conversation of its own.

The respawn comes first and the pane is touched only after it worked, so a
refusal leaves the pane exactly as it was. Every other guard applies as it does
to any pane, read off the session the pane shows: its own state, the screen
(dialog, draft, work still in flight) and its own transcript. Two panes showing
one session are both attached again, and the session respawned once. A pane
outside the plan showing it is detached by the respawn all the same, and
`claude attach <id>` puts it back.

The new worker runs the **supervisor's** version, not the launcher's, so the
restart reports the worker's version rather than the client's, and calls a
worker still behind the installed release a failure: the supervisor has not
taken the update yet.

A background session **no pane shows** is respawned too, by a whole plan
(`F8`, or `taimux restart` without `--pane`), and then the respawn is all there
is: no client to take off, nothing to retype. Those are the ones the
[background sessions not attached](#background-sessions-not-attached) stop
lists.

```
  f3836aef background     jumpmux: migration-stage-completion
        2.1.258 -> 2.1.333, no pane, idle
        claude respawn f3836aef
```

They are found in Claude Code's own session files (`kind: bg`), not in `/proc`:
a worker runs as `claude bg-spare` with its **version** for a process name, so
the scan for stale `claude` processes below never saw one. With no screen to
read, the guards read what Claude Code keeps instead:

- the session's own **status**: idle, or busy with `--include-busy`. One
  **waiting** on an answer is refused either way, as a dialog on screen is.
- the job's record, `~/.claude/jobs/<id>/state.json`, whose `inFlight` counts
  the **work its last turn left running** (`kinds: ["local_bash"]`), refused
  without `--include-busy`, and the **replies saved for its next start**,
  refused either way: a respawn sends them, which starts a turn nobody asked
  for now. A record with no `inFlight` is not taken to mean nothing is in
  flight.
- its **transcript**, settled as a pane's is.

The supervisor's own sweep of stale workers leaves these alone more often than
not: its log reads `respawned 0/7 stale workers, 7 refused` after every
takeover on the machine this was written on, where six of seven running workers
were behind.

### A pane too short to read

Every one of those readings is of a *screen*, and a pane can be too small to have
one. claude needs **six rows** before it draws its prompt box at all: measured a
row at a time against 2.1.278, at six the `❯` is there and whatever has been typed
into it with it, at five the last row is the box's own top rule and neither the
glyph nor the draft is anywhere on the pane, and by three nothing of the box
survives. Width does not move it, 46 columns through 213 all break in the same
place.

That is not a session in a strange state, it is a measurement that has not been
taken: the box, an unsent draft inside it and a dialog over it go off the bottom
together, so a plain read of such a pane says nothing about any of the three. It
was skipped as `no prompt box on screen`, and it would have gone on being skipped
for as long as the pane stayed that size. On the machine this was written on that
was **nine of the fourteen** panes a sweep was meant to clear.

So a pane under six rows is **zoomed for the few milliseconds claude takes to
redraw**, read there, and the window put straight back: same zoom flag, same
active pane, same pane behind it in `prefix + ;`, and the layout never touched at
all. Zoom rather than a resize because it is the only growth that does not come
out of a sibling, and a window with seven panes in seventeen rows can spare no
single one of them more than five. The read costs about 15ms, and a capture taken
with no wait at all comes back with no box on it, so the wait is what makes the
read real rather than padding.

`TAIMUX_ZOOM_TO_READ=0` turns it off, and takes those panes back to being skipped
unread.

Also `--update` (run `claude update` first), `--pane %id` (repeatable) and
`--transcript PATH` for a pane you have identified yourself. A pane `--pane`
names always gets a line in the plan, planned or skipped with its reason, the
reasons a whole plan keeps quiet about included: already on the installed
version, running another agent, or no agent in it (or no such pane).

Other stale claude processes that are **not** a pane's foreground job (Zed
ACP, the daemon's pty hosts) are reported and never touched: they have no tty
and no pane to send keys to. A [background session](#restarting-a-background-session)
is the exception, since Claude Code itself can restart one.

### `taimux resurrect`

[tmux-resurrect] saves the command line it finds under each pane and types it back
on restore. For a claude pane that is whatever the session was *launched* with,
normally a bare `claude`, so a restore opens a **new** conversation and orphans
the one that was live. This rewrites the save so each pane comes back on its own:

```tmux
set -g @resurrect-processes '... "~command claude"'
set -g @resurrect-hook-post-save-layout 'taimux resurrect'
```

Two details in that wiring are load-bearing. **`post-save-layout`**, not
`post-save-all`: it is handed the file just written and runs *before* resurrect
decides whether the save changed anything, so rewriting later would make every
save look like a change and pile up snapshots. And the restore-list entry must be
the **tilde** form: without `~` resurrect anchors the match at the start of the
string, and a rewritten command legitimately begins `cd <dir> &&`. A trailing
space inside the pattern is the other half of that trap, since
`"~command claude "` never matches a flagless `command claude`.

Each command also carries the session's **permission mode at save time**, read
the way [`restart`](#taimux-restart) reads it, so a restore brings a session back
in auto, plan or whatever it was in rather than in the mode its argv launched it
with, which after a restart would be the mode it was in back then.

A pane whose conversation cannot be identified comes back as a **fresh** `claude`
in the right directory with the same flags, rather than as the bare shell
resurrect would leave: an empty pane where a session used to be is silent, a
claude prompt in the right directory says dig here.

Logs one line per save to `<save dir>/taimux-resurrect.log`, which is the only
place the wiring is visible between reboots (saves run detached with output
discarded). `-n` shows the rewrite as a diff and changes nothing.

### `taimux print-cmds`

The resolution on its own, one TSV record per claude pane: `pane`, `target`,
`cwd`, `status` (`resume`/`unresolved`), `why`, `command`. Read-only, and
deliberately without the version filter and the settle checks a restart needs: a
pane mid-turn is exactly the pane whose conversation a restore has to bring back.
This is the seam `resurrect` is built on.

[tmux-resurrect]: https://github.com/tmux-plugins/tmux-resurrect

## How detection works

For each tmux pane, `taimux` scans the processes in its terminal's **foreground
process group** (read from `/proc`, `pgid == tpgid`) and matches their argv
against the agent patterns, taking the first that matches. Scanning the whole
group rather than just its leader means an agent started by a resident launcher
that stays in front (such as `rses` or `npx`, where the pane's leader is `node …`
and the agent is its child) is still detected. Because headless / SDK /
sub-agent invocations (e.g. `claude` with `--output-format` / `--print`) are
never a pane foreground, they're excluded, as is any agent running outside tmux.
Only the current tmux server is scanned; detection is stateless (the scan runs
again on every refresh, and nothing is cached but the version strings described
above, which [the daemon](#the-daemon) keeps across pickers).

## Demo

`demo/demo.sh` spins up an **isolated** tmux server (`-L taimux-demo`) populated
with synthetic agent sessions (generic project names and task summaries, fake
agent binaries) so you can try the picker without touching (or exposing) your
real sessions. Two of them draw a permission dialog and three an activity line,
so the state column and `Tab`'s filter have something to show. It binds
`prefix + a` in the demo server and attaches you to it; on exit it tears the
demo server down.

```sh
demo/demo.sh            # interactive: sets up fake sessions and attaches
demo/demo.sh --snapshot # non-interactive: rows, a sample preview, and print-cmds
demo/demo.sh --clean    # kill a leftover demo server
```

The snapshot also runs `print-cmds`, because the synthetic panes are exactly the
case it has to get right: a fake `claude` with no transcript behind it must come
back `unresolved` **with a reason**, never resolved to somebody else's
conversation. `restart` and `resurrect` are deliberately not demoed, since one
types into live panes and the other rewrites a resurrect save file, and a demo
should imitate neither.

## Notes

- The script prepends the mise shims directory
  (`${MISE_DATA_DIR:-~/.local/share/mise}/shims`) to `PATH`, because tmux's
  `display-popup` runs a non-login shell that otherwise can't find them.
- It also runs with `MISE_OFFLINE=1`. Reaching a tool through a shim otherwise
  puts mise's version resolution in front of the picker, and for a fuzzy pin
  (`latest`) it has never resolved before, that means a blocking call to
  `api.github.com`: while GitHub is unreachable the popup is an empty box for as
  long as the call takes to give up. Every tool the picker runs is one that is
  already installed, so nothing here needs the network. The cost is that a shim
  can no longer install a missing tool on first use; taimux says so instead of
  starting, and `MISE_OFFLINE=0 taimux` opts back in.
- Anything the picker runs on the way up is under a time limit. A helper that
  hangs cannot be escaped with `Ctrl-c` (the shell waits for it whatever it does
  with the signal), so that limit is the only thing standing between a wedged
  tool and a popup you can't close.
- The version column is painted **yellow** for a claude session running behind
  `~/.local/bin/claude`, so a self-update's leftovers are visible at a glance.
  Colour rather than an extra column, for the same reason the permission mode
  rides on the agent name: it costs the summary no width. An installed version
  that cannot be read marks nothing rather than everything.
- Other subcommands: `list` (machine-readable rows), `preview <pane_id>`,
  `switch <pane_id>`, `hook` (reads a hook payload on stdin),
  `places` ([where each conversation last ran](#back-where-it-ran), and
  `places backfill` to seed them from tmux-resurrect's saves),
  `bind` ([the bindings, in the running server only](#as-a-tmux-plugin-tpm--tpack)),
  `help`, and the
  four that put a Claude Code session back: `restart`, `model`, `resurrect`,
  `print-cmds` (see [Putting a Claude Code session back](#putting-a-claude-code-session-back)).
- The hook lines live in `$XDG_RUNTIME_DIR/taimux/`, so they die with the boot
  rather than outliving the pids they name. `SessionEnd` removes its own. The
  [transcript index](#searching-what-a-session-said), the list of
  [conversations](#past-sessions) and the pane scan behind a keystroke are
  cached there too, for the same reason: none of it is worth keeping across a
  reboot, and all of it is cheap to rebuild. The one exception is which window
  each conversation last ran in, which nothing can rebuild once the pane has
  gone and which is worth most right after a reboot: it is kept under
  `${XDG_STATE_HOME:-~/.local/state}/taimux/places/` (see
  [back where it ran](#back-where-it-ran)).
- **A paste that lands while the picker is open cannot escape it.** The picker
  asks the terminal for bracketed paste, so a paste arrives as one event
  carrying its own text and can never be mistaken for Enter.
  That is worth stating because the obvious implementation gets it wrong, and
  this one did. Reading keys one at a time, a pasted line break *is* Enter: the
  picker accepts on the first line, and every chunk still in flight arrives
  after it has gone, so the terminal hands them to whatever pane is current by
  then, types them into the agent living there, and the paste's own trailing
  newline submits them. That is not hypothetical: two sessions were caught days
  apart holding the tail of a pasted config file as a prompt nobody wrote.
  Guarding it after the fact takes an accept-on-non-empty rule, a drain of the
  terminal on the way out and a grace period to size, and still leaves a gap.
  Asking for bracketed paste removes the class instead, which is why the picker
  is drawn rather than delegated. See [the picker](#the-picker).

## The daemon

Every command runs in one binary, `taimux`. It started as a side process doing
the repeated collection work once instead of per picker, and it kept absorbing
until there was nothing left outside it.

Inside, it is four crates, and the boundaries are enforced by the compiler
rather than by convention:

| | |
|---|---|
| `core/` | pane scanning, transcripts, agent versions, paths, every agent's history. **One dependency, behind a default feature** |
| `daemon/` | the socket, the protocol both ends speak, and the background indexer. Depends only on `core` |
| `cli/` | the picker, the row layout, restart, resurrect, ssh federation. The only crate that links a terminal library |
| `src/` | the dispatcher, and the one binary everything ships as |

The split is not about shipping more artefacts, and it does not: the installer,
the tmux plugin, the launcher symlink and another host's ssh lookup all resolve
exactly one name. It is about the compiler being able to say no. "The daemon
does not link the terminal stack" used to be a claim in a comment; now
`cargo tree -p taimux-daemon -e normal --depth 2` prints three lines (itself,
`core`, and the `rusqlite` behind `core`'s default feature) and nothing can quietly
add a fourth.

**The picker starts one for itself**, the way atuin's client starts its own
daemon rather than asking you for a service file: on finding nobody listening it
spawns `taimux serve` in the background and does that refresh's work in process,
so the daemon is there from the next tick on. It goes away by itself after five
idle minutes, which means one exists while you are using the picker and nothing
is resident when you are not. `TAIMUX_DAEMON=0` turns that off, and
`taimux serve` still starts one by hand.

```sh
taimux ping        # is one listening?
taimux quit        # stop it; a picker sends this to a daemon of another build
```

There is no unit file and nothing to install, which is the point: for as long as
running one was a thing to remember, nobody had one and the memoisation it
exists for was never reached.

**What it is worth, measured here on 35 panes**, since the numbers below this are
from the bash era and no longer say anything about when to run one:

| | |
|---|---|
| a client that never asks | 80 ms |
| through a daemon, inside one refresh tick | **15 ms** |
| through a daemon, 3s apart, which is one picker on its own | 85 ms |

So a single picker gains nothing: its refreshes are further apart than the
capture cache lives, so the daemon re-captures exactly as the picker would have.
What it saves is the second, third and fourth client in the same tick, which is
two pickers open at once, or one picker plus the `taimux list` another host asks
for over ssh.

Before 2026-09-20 it was worse than not running one, 64 ms to 128 ms for the
same answer, because the accept loop polled on a 50 ms sleep: the memoisation
was going on the wait to be heard. Accept blocks on its own thread now.

Every client falls back to doing the work itself when the socket is absent, the
daemon refuses, it hangs, or it is running a **different build** from the client
asking, and all four have tests. That last one is the only one with no symptom
of its own: a daemon left listening by the previous build answers rows that are
still perfectly well-formed, just made by the code that shipped before. So the
request the picker uses (`rows`) answers with the daemon's own version on the
first line, and a daemon too old to know the word answers the protocol's
`!unknown request`, which is the same refusal.

The line names the **binary** as well, the file the daemon was started from, as
device, inode and mtime. The version alone cannot tell two builds apart, because
only a release bumps it: every build from a checkout carries the same one, so a
daemon the previous build left running used to pass the check and go on
answering with the old code. A build always writes a new file (the one a process
is running cannot be written to), and `/proc/self/exe` still names the old one
after it has been replaced on disk, so each side can say exactly which build it
is, and a picker trusts only a daemon started from its own.

Refusing it is not enough on its own, and this is the half that is easy to miss:
being *asked* is what keeps a daemon from being idle, so a picker that merely
ignored the old build would keep it alive for as long as it ran, and the one it
started could never have the socket. So a refusal also sends `quit`, and the
next refresh finds nobody listening and starts the current build. **The turn-boundary hook
deliberately does not use the socket at all**: the work is local and stateless
(parse a small payload, walk a few `/proc` entries, write one line), so a round
trip would add latency and a second failure mode and buy nothing, and it has to
keep working when nothing is running. That is also why it is the one client a
daemon cannot break.

Measured on 31 live panes, byte-identical output in all eight fields:

| | |
|---|---|
| `taimux list`, bash | 434 ms |
| the same list, daemon (warm) | **65 ms** |
| a full picker row build | 493 ms → **134 ms** |

It also carries the **session hook**, which is the most frequently executed command
in the whole system: six turn boundaries and the odd notification plus one per
tool call, per session, across ~28 sessions. `taimux install-hooks` registers it,
and refuses when the binary is not built rather than registering a command that
cannot run. Measured at **20.5 ms an event against 1.9 ms**, because every bash
run parses the 4400-line script before doing anything. That ratio is why the two per-tool-call events are
affordable at all: at 685 µs an invocation they cost a thirty-call turn 20 ms of
CPU, where bash would have spent 615 ms of it. It deliberately does *not* use the socket: the work is local and
stateless, so a round trip would add latency and a second failure mode and buy
nothing, and the hook must keep working when no daemon is running.

`taimux scan-list` does all of it in-process with no daemon at all, which is
what the equivalence check diffs against, and `taimux classify` reads a screen
on stdin so the two implementations can be fed identical input. That differential
found the one real porting bug: `capture-pane` pads its output to the pane height,
so a dialog four lines from the content's end was twenty lines from the text's
end, and every session waiting for an answer read as idle. Bash never had to think
about it because `$(...)` strips trailing newlines for free.

Five dependencies, and the count is deliberate: everything that can be std is
(the `/proc` scan, the socket, the protocol, the transcript parsing, the SHA-256
Gemini names its project directories with). Four are what the picker below needs:
`ratatui`, `crossterm`, `unicode-width` and `fuzzy-matcher`.

The fifth is [rusqlite](https://github.com/rusqlite/rusqlite) with `bundled`,
and it is the only one `core` takes. Two agents keep their conversations in a
database rather than in files, and reading a b-tree by hand is several hundred
lines that have to be right about overflow pages and WAL frames. It sits behind
the default `sqlite` feature, so `--no-default-features` drops it, and the only
thing that changes is that [OpenCode and Codex rows](#past-sessions) stop
appearing. The static artefact goes from 1.1 MB to 2.4 MB, and a C compiler is
needed to build it, since `bundled` compiles SQLite's own amalgamation.

**It was [turso](https://github.com/tursodatabase/turso) for a day**, a SQLite
rewritten in Rust, chosen for being C-free and written up here as such. It is
not: `turso_core` depends on `simsimd`, a C SIMD library, mandatorily and not
behind a feature, which surfaced as a release build that compiled cleanly and
then failed to link. With the one argument for it gone, the measurement was
one-sided. Same machine, same profile, same three queries against the same
71 MB database:

| | turso | rusqlite |
|---|---|---|
| static binary | 11.9 MB | 1.49 MB |
| cold build | 75s | 15s |
| dependency tree | 324 crates | 32 |
| opening the file | 16ms | 0.08ms |
| a 2000-row join | 26ms | 7ms |

rusqlite also has a real `SQLITE_OPEN_READ_ONLY`, which turso does not offer at
all, and a synchronous API, so the hand-rolled `block_on` that drove turso's
futures is gone with it.

## Not a shell script

taimux was 3479 lines of bash. It is now a Rust binary, ported subsystem by
subsystem over one day, and the bash that remains (the tmux plugin entry point,
the test harness, the demo) does nothing at runtime.

Every subsystem was held to the same bar: **the same bytes into both
implementations, byte-identical out**, on live data, before the bash was deleted.

| | |
|---|---|
| the row layout | 440 of 440 combinations, frozen as `tests/golden/rows.expected` |
| the transcript extractor | 436 of 436 real transcripts |
| the indexer | 200 of 200 index files, 199 of 200 blobs |
| the preview | 30 of 30 live panes, 8 of 8 past, and the remote row |
| `print-cmds` | every pane, three consecutive runs |
| `restart -n` | every option combination |
| resurrect | the rewritten save file, over a real 198-line save |
| federation | the merged list, and again with the caches cleared |
| the installer | the config written, and the message printed |

That method paid for itself. It found `find -L` having no maxdepth (subagent
transcripts four levels down changed which 200 a recency cap kept), an agent pid
read out of the version column, a helper that trimmed the trailing newlines a
`capture-pane` needs, and one real bug in the bash itself: `_fresh_from_saved`
dropped only the first word of a saved command, so a pane restored after a
previous resurrect pass came back as `command claude claude --model opus`.

Where the deletion would have taken the only definition of a behaviour with it,
a golden file was frozen first. `tests/golden/rows.expected` is the bash layout's
own output over a fixed fixture, 504 cases, captured immediately before that code
was cut and replayed on every test run.

## The picker

**Since 2026-09-02 the picker is drawn by `taimux`, not by fzf**, and the fzf
path is gone rather than kept behind a flag. Same rows, same keys, same colours:
the layout was ported byte for byte and the proof of that is in the repo, see
below.

What it fixes, beyond one child for the whole session instead of fzf plus a
reload per keystroke, a preview per cursor move and a re-exec of this script
inside each of those:

- **A paste can no longer walk out through the picker.** fzf read a pasted line
  break as Enter, so the picker accepted on the paste's first line and the rest
  landed in the agent behind the popup. Bracketed paste arrives here as one
  event carrying its own text: its first line joins the query, the rest is
  dropped, and there is nothing left to guard against. The `Ctrl-t` default and
  the paste drain both existed for that bug, and both are gone: search is on
  from the start.
- **The mode is a variable.** fzf kept no state, so the bash picker stored its
  mode in the border label and read it back by matching words in the text,
  carried the mode and search flag through every reload as quoted arguments, and
  needed `--track --id-nth=2` so a reload did not drop the cursor.
- **The refresh timer loses its idle gate.** fzf needed one because a reload
  blocked its input loop and swallowed arrow keys mid-navigation. A tick here is
  a redraw, and a typed query survives it.
- **Rows are fitted to the popup**, which the picker can measure directly rather
  than guessing at `tput cols` less fzf's chrome before fzf is up to report it.

The row layout is ported rather than redesigned, and held to the same bar as
every other stage: the same bytes into both implementations, byte-identical out.
440 of 440 combinations over a 37-row live fixture (11 widths, 4 cursor positions,
5 state filters, both version modes), plus 24 of 24 for the search and
cached-title paths.

**That bar is now in the repo rather than in a transcript.**
`tests/golden/rows.expected` is the bash layout's own output over
`tests/golden/rows.tsv`, captured immediately before the fzf code was deleted:
504 cases, and it cannot be regenerated. The suite replays them through
`taimux rows` and demands byte equality, so the layout has a definition that is
not the code implementing it.

Nothing is left in bash. The tmux plumbing, the restart and resurrect work, the
transcript indexer and the ssh federation are all Rust now, and the picker
assembles its own rows, local panes merged with every discovered host's. What
bash still does here is the parts that are not the tool: the tmux plugin entry
point, the release downloader, this test harness and the demo.

## Development

Tasks are automated with [`just`](https://github.com/casey/just):

```sh
just                   # list recipes
just build             # build it; everything else needs this first
just unit              # the crate's own tests: parsing, layout, the ladder, the guards
just test              # integration: the binary, in fixtures
just lint              # fmt + clippy, and shellcheck on what shell is left
just check             # all of it (run before committing)
just snapshot          # leak-free demo snapshot
just build-static      # the musl artefact a release carries
just install-release   # install the latest release here, as any host would
just ship <host>       # push the WORKING-TREE build to a host, for testing
```

Commit messages are [Conventional
Commits](https://www.conventionalcommits.org/), and not only as a convention:
release-please reads them to decide the next version, so `feat:`, `fix:`,
`perf:` and `refactor:` cut a release and `docs:`, `test:`, `ci:` and `chore:`
ride along in the next one.

## History

taimux began in June 2026 as a bash prototype: 3479 lines of shell that scanned
tmux panes, read their screens and drove an `fzf` picker. It worked, and it was
too slow in the one place that mattered. The turn-boundary hook alone ran five
times per turn per session, and `bash` plus `awk` plus their subshells cost more
than the work they did. `taimux list` took 434 ms where the binary takes 1.9 ms,
most of it spent parsing the 4400-line script before doing anything at all.

Over a day in September 2026 it was ported to Rust, one subsystem at a time,
each compared against the shell on live data before the shell version was
deleted. Where deleting would have destroyed the only definition of a behaviour,
the shell's own output was frozen first: `tests/golden/rows.expected` is 504
cases of it, it is compared byte for byte, and it cannot be regenerated. That is
why [Not a shell script](#not-a-shell-script) reads as it does, and why so many
comments in the source name "the bash version" as the specification. The
prototype is gone; what it defined is not.

The name took longer to settle than the rewrite. It was **jumpmux** until it
collided with an unrelated project doing much the same job, and after one
short-lived detour it became **taimux**: the AI sessions in your tmux. The
current repository starts at the rename, which is why its history is shorter
than the project is.

## Prior art

This space is crowded, and the biggest thing in it is
[`herdr`](https://github.com/herdrdev/herdr), "the runtime your coding agents
live on". It keeps terminals in its own background server, marks every pane
working / blocked / idle, gathers several machines into one list, lets agents
prompt each other over a socket API, and runs on macOS, Linux and Windows. If
you want the full product, that is the one to look at.

The difference is not a feature, it is where the thing sits. **herdr owns the
terminal**, with its own panes, splits and prefix keys, so adopting it means
leaving tmux and, on a restart, leaving the processes that were running in it.
**taimux owns nothing.** It is a picker over the tmux you already run: your
config, your plugins, your bindings and your muscle memory are all still there
afterwards, and removing it leaves no trace. That is the entire pitch, and it is
the right trade only if you already have a tmux you like.

Two things follow from sitting on top rather than underneath, and they are the
features herdr has no equivalent for. Whatever pane is already `ssh`'d into
another box *is* the remote configuration, so there is nothing to register. And
because the conversations are just files on disk, taimux can
[search what a session said](#searching-what-a-session-said) and
[list the ones that have ended](#past-sessions), not only the ones still
running.

[`rses`](https://github.com/yazcaleb/rses) asked the other half of the question, and
[past sessions](#past-sessions) and
[the handoff](#carrying-a-conversation-into-another-agent) are its ideas: browse
every tool's conversations in one list, whether or not anything is running them,
and continue one in a different tool. It has no tmux in it at all, which is
exactly why the two fit together rather than competing: it was the answer to
"which conversation was that", and this is that answer inside the picker you
already open. What came across is the shape of the handoff prompt, the tail-read
preview, and the observation that a harness's injected blocks will otherwise
flood a search index. What did not is its Node runtime, and its cap-free listing
is now the default here rather than the exception.

Smaller neighbours worth knowing:
[`tmux-agent`](https://github.com/trentdavies/tmux-agent) (`ta`, Rust, embedded
picker, worktrees) and
[`agent-deck`](https://github.com/asheshgoplani/agent-deck) (full TUI session
manager).

## Uninstall

```sh
rm ~/.local/bin/taimux
rm -rf "${XDG_STATE_HOME:-$HOME/.local/state}/taimux"  # where conversations ran
# then remove the "# taimux" block from ~/.tmux.conf.local (Oh My Tmux) or
# ~/.tmux.conf (plain tmux)
```

Installed as a plugin, drop the `set -g @plugin 'pdecat/taimux'` line and let
the manager remove the checkout (`prefix + alt-u` on tpm and tpack). There is no
config block to clean up, and a `~/.local/bin/taimux` symlink is there only if
you ran `taimux install` as well. Either way the keys stay bound in a server
that is already running, until it is restarted or you `unbind` them.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or
  https://www.apache.org/licenses/LICENSE-2.0)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or
  https://opensource.org/licenses/MIT)

at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
