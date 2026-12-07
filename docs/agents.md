# Agent status reporting

Tether follows AI agent CLIs running in its local terminals (tab badges, the Agents
panel, notifications). Heuristics (process tree, window title, output, bells) work with
no setup; exact states come from messages the agent sends to Tether over a local pipe.

Two kinds of senders use the same wire format:

- **Hooks** (Claude Code, Codex): the agent runs `tether hook <agent> [event]`, which
  writes the message. Installed from Settings → AI agents.
- **Native reporters** (Prisma Code): the agent writes the messages itself. Nothing is
  installed. This document is the contract for them; the implementation is
  `src/agents/ipc.rs` (transport), `src/agents/hook.rs` (`IpcMessage`),
  `src/agents/state.rs` (`HookKind::parse`, `Tracker`) and `src/agents/hub.rs`.

## Transport

Every local terminal Tether starts has three environment variables:

| Variable | Value |
| --- | --- |
| `TETHER_SESSION` | The terminal's tag: 1 to 64 ASCII letters / digits. |
| `TETHER_IPC` | The endpoint. Windows: a named pipe, `\\.\pipe\tether-<pid>-<32 hex>`. macOS / Linux: the path of a unix stream socket. |
| `TETHER_EXE` | The Tether executable (for `"$TETHER_EXE" hook ...`). |

Report only when both `TETHER_SESSION` and `TETHER_IPC` are set; otherwise do nothing.

For each event: connect to `TETHER_IPC`, write the event as **one JSON object on one
line, UTF-8, terminated by `\n`**, then close the connection.

- Node: `const s = net.connect(process.env.TETHER_IPC, () => s.end(line + '\n'))`, with
  an `error` listener that ignores the error. Nothing is ever sent back: do not wait for
  a reply.
- The trailing `\n` is required. Do not rely on closing the connection to end the line.
- One connection lives at most **2 seconds** and may carry at most **64 KiB**. Whatever
  arrives later or beyond that is dropped without an error. So: one short connection
  per event. Several lines written at once into one short connection are accepted and
  applied in order; a connection kept open for the session is not.
- The Windows pipe is duplex, byte mode, owner-only, local clients only. A client may
  open it read/write (Node does) or write-only. If every instance is busy for a moment
  the open fails with `ERROR_PIPE_BUSY` (231): retry for a short while (libuv / Node
  already wait by themselves).
- Reporting must never block or fail the agent: bound it (a few hundred milliseconds),
  ignore every error, never print.
- Alternative with the same result: run `"$TETHER_EXE" hook prisma <Event>` with the
  JSON on stdin (keys `message`, `notification_type`, `cwd`, `session_id`, `tool_name`).

## Message

```json
{"v":1,"session":"<TETHER_SESSION>","agent":"prisma","event":"UserPromptSubmit","message":"restart lobby-2","cwd":"D:/work/network","agent_session":"pf-7c1e"}
```

| Field | Required | Meaning |
| --- | --- | --- |
| `v` | yes | `1`. Other versions are dropped. |
| `session` | yes | `TETHER_SESSION`, unchanged. A message for an unknown terminal is dropped. |
| `agent` | yes | The agent id: `prisma` (also `claude`, `codex`, ...). At most 128 bytes. |
| `event` | yes | An event name from the table below. At most 128 bytes. Case, `-` and `_` are ignored when matching. |
| `notification_type` | with `Notification` | See below. At most 128 bytes. |
| `message` | no | Text for the panel and notifications. Send at most 200 characters; Tether flattens whitespace and cuts at 300. |
| `cwd` | no | The session's working folder (names the project). At most 1024 bytes, else ignored. |
| `agent_session` | no | The agent's own session id (Prisma: `pf-...`). At most 128 bytes. |
| `tool` | no | Tool name, with `PreToolUse` / `PostToolUse`. At most 128 bytes. |

Unknown fields are ignored. A line that is not valid JSON, lacks a required field, or
breaks a required field's limit is dropped; an optional field over its limit is ignored
and the rest of the message still counts.

## Events

States shown by Tether: **Idle**, **Working**, **Needs permission** / **Waiting for
input** (both mean "waiting for the user" and raise the attention badge, the top-bar
counter, a toast or a desktop notification), **Done** (the "finished" badge and
notification; it settles to Idle once seen), **Error** (the shell exited with an error).

| `event` | Send when | Effect |
| --- | --- | --- |
| `SessionStart` | The TUI started. | Agent present, **Idle**. |
| `SessionEnd` | The TUI exits. | **Idle**; the terminal is a plain shell again. |
| `UserPromptSubmit` | A turn started. `message`: prompt snippet. | **Working**. |
| `PreToolUse`, `PostToolUse` | A tool starts / ended. `tool`: its name. | **Working** (also ends a waiting state, see below). |
| `Notification` | The user must act. `notification_type` says how, `message` is the notification text. | **Waiting for the user.** |
| `Working` | Every ~15 s while the turn is over but work of the conversation still runs (sub-sessions, a code job, a deploy). `message`: short activity (`2 sub-sessions running`). | **Working**. |
| `Stop` | Everything finished: the turn and all background work. `message`: last reply snippet. | **Done**. |
| `SubagentStop` | A sub-session ended. `message`: optional activity text. | State unchanged (work goes on); the text is shown. |

`notification_type` of a `Notification`:

| Value | Meaning | State |
| --- | --- | --- |
| `permission_prompt` | A tool needs permission. | Needs permission |
| `approval` | A proposal waits for approve / discard. | Needs permission |
| `confirm` | A blocking yes / no (restart production). | Needs permission |
| `question` | The model asked the user, with options. | Waiting for input |
| `idle_prompt` | The agent sits at its prompt (Claude Code). | Waiting for input, unless work is still visible |
| anything else | Not a wait. | Ignored |

A `Notification` without `notification_type` is classified from its text (permission
wording → Needs permission, else Waiting for input): always send the type.

Event names Tether does not know are ignored, so newer agents can add events. Any
message with `agent: "prisma"` still tells Tether that Prisma Code runs in that terminal.

### Rules a native reporter can rely on

- **Its reports are definitive.** After a message with `agent: "prisma"`, the terminal
  is a Prisma Code session whatever the process tree shows (the Prisma ORM CLI, a child
  agent), and while its reports are fresh Tether does not guess from the process tree,
  CPU use or the window title. This lasts until `SessionEnd`, or until the process
  monitor sees neither Prisma Code nor any interpreter (`node`, ...) in the terminal.
- **Sub-agent work and waiting on an execution are work.** Send `Stop` only when
  nothing runs. While the main turn is open (`UserPromptSubmit` without `Stop`) the
  state stays Working with no time limit and needs no keep-alive. After the main turn,
  `Working` heartbeats keep it Working; each one (and each tool event) restarts a
  **45 second** timer.
- **Lost heartbeats.** If 45 s pass after the last `Working` with no `Stop`, Tether
  stops trusting the reports and falls back to its heuristics: the session stays
  Working while the process tree is busy or the terminal prints, and becomes Done after
  3 s of quiet with nothing running. The next report makes them authoritative again.
- **Waiting wins over background work.** While a `Notification` is unanswered,
  `Working` and `SubagentStop` do not change the state or replace its text.
- **What ends a waiting state:** the user typing in the terminal (then Working if a
  turn is open or a heartbeat is fresh, else Idle), or the next `UserPromptSubmit`,
  `PreToolUse`, `PostToolUse`, `Stop`, `SessionStart` or `SessionEnd`. If the question
  was answered somewhere else (the web UI), send the event that follows naturally (a
  tool event, or `Stop`). Do not send tool events of parallel work while a prompt is
  still open: they would end the waiting state. Use `Working` for that.
- **A cancelled turn** must also be closed with `Stop` (or `SessionEnd`): nothing else
  ends Working for a native reporter.
- Alerts for the same terminal closer than 2 s apart are merged into one.

## Detection without reports

The process monitor recognises agents from the process name or, for interpreters, from
the script they run. Prisma Code is recognised only by its script path:
`.../.prisma/bin/prisma.mjs`, `.../packages/code/dist/index.js` or
`.../packages/code/dist/prisma.mjs`. The bare name `prisma` and any path containing
`node_modules/prisma/` belong to the Prisma ORM CLI and are never treated as an agent.
A Prisma Code that does not report yet is followed by heuristics like any other agent.

## Claude Code specifics

Installed hooks: `SessionStart`, `UserPromptSubmit`, `Notification`, `Stop`,
`SubagentStart`, `SubagentStop`. `PreToolUse` / `PostToolUse` are understood when the
user adds them, and are not installed (they would run on every tool call).

- A `Stop` while subagents started with `SubagentStart` are still running does not
  finish the session: it stays Working until the last `SubagentStop`, and then becomes
  Done after 3 s of quiet unless the parent continues (its own `Stop` follows).
  A subagent whose end is never reported is given up on after 15 minutes without any
  hook; a turn that was interrupted (a new prompt arrives with no `Stop` in between)
  drops its subagents.
- Answering a permission prompt in the middle of a turn returns to Working, not Idle.
  If the title then shows Claude's idle mark for 3 s with nothing running, the turn was
  cancelled and the session is Idle.
- Settings written before `SubagentStart` was added keep working (and still show as
  installed); uninstalling and installing again adds it.
