//! The per-session state machine. Pure: time is passed in, so every rule is unit tested.
//!
//! Explicit signals (hook events, OSC notifications, bells, the user typing) move the
//! state at once. Heuristics (window title spinners, output activity) only fill the gaps:
//! a session with hooks installed ignores output activity, since hooks say more.

use std::time::{Duration, Instant};

use super::AgentKind;

/// Output must keep flowing this long (with no typing) before it counts as work.
pub const BURST_MIN: Duration = Duration::from_millis(1000);
/// A gap longer than this ends an output burst.
pub const BURST_GAP: Duration = Duration::from_millis(1500);
/// Typing echoes output: activity this soon after a key press is the user's, not the agent's.
pub const INPUT_QUIET: Duration = Duration::from_millis(1000);
/// Silence after activity-detected work that marks the turn finished.
pub const QUIET_DONE: Duration = Duration::from_millis(3000);
/// A `Working` heartbeat (background work after the turn ended) holds the session in
/// `Working` this long. Senders repeat it every ~15 s; when it stops coming without a
/// `Stop`, the heuristics take over again.
pub const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(45);
/// Subagents that outlive their turn are given up on after this long without any hook.
pub const SUBAGENT_STALE: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentState {
    Idle,
    Working,
    NeedsInput,
    NeedsPermission,
    Done,
    Error,
}

impl AgentState {
    pub fn label(self) -> &'static str {
        match self {
            AgentState::Idle => "Idle",
            AgentState::Working => "Working",
            AgentState::NeedsInput => "Waiting for input",
            AgentState::NeedsPermission => "Needs permission",
            AgentState::Done => "Done",
            AgentState::Error => "Error",
        }
    }

    /// States the user should look at (notifications, Ctrl+Shift+A).
    pub fn needs_attention(self) -> bool {
        matches!(self, AgentState::NeedsInput | AgentState::NeedsPermission | AgentState::Done | AgentState::Error)
    }

    /// Sort key: most urgent first.
    pub fn urgency(self) -> u8 {
        match self {
            AgentState::NeedsPermission => 0,
            AgentState::NeedsInput => 1,
            AgentState::Error => 2,
            AgentState::Done => 3,
            AgentState::Working => 4,
            AgentState::Idle => 5,
        }
    }
}

/// What a hook (or Codex' `notify`) reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookKind {
    SessionStart,
    PromptSubmit,
    /// Claude's Notification hook: a permission prompt, or idle waiting for input.
    Notification {
        permission: bool,
    },
    /// The agent asked the user something and waits for the answer (never a guess).
    Question,
    Stop,
    SubagentStart,
    SubagentStop,
    ToolActivity,
    /// `Working`: the turn is over but work of the conversation still runs.
    Heartbeat,
    SessionEnd,
    /// Codex `agent-turn-complete`.
    TurnComplete,
}

impl HookKind {
    /// Maps a hook event name (Claude's `hook_event_name`, our CLI argument, Codex' `type`).
    pub fn parse(event: &str, notification_type: Option<&str>, message: Option<&str>) -> Option<Self> {
        let e = event.to_ascii_lowercase().replace(['-', '_'], "");
        Some(match e.as_str() {
            "sessionstart" => HookKind::SessionStart,
            "userpromptsubmit" | "promptsubmit" => HookKind::PromptSubmit,
            "notification" => return notification_kind(notification_type, message),
            "permissionrequest" => HookKind::Notification { permission: true },
            "stop" => HookKind::Stop,
            "subagentstart" => HookKind::SubagentStart,
            "subagentstop" => HookKind::SubagentStop,
            "pretooluse" | "posttooluse" | "posttoolusefailure" => HookKind::ToolActivity,
            "working" => HookKind::Heartbeat,
            "sessionend" => HookKind::SessionEnd,
            "agentturncomplete" | "turncomplete" => HookKind::TurnComplete,
            _ => return None,
        })
    }
}

/// What a `Notification` asks for, from its `notification_type`: a permission, an approval
/// or a yes/no confirmation (`permission_prompt`, `approval`, `confirm`), a question
/// (`question`, Claude's `elicitation_dialog`), or the agent idling at its prompt
/// (`idle_prompt`). Other types (`auth_success`, future ones) are not a wait: ignored.
/// Without a type the text decides.
fn notification_kind(notification_type: Option<&str>, message: Option<&str>) -> Option<HookKind> {
    let Some(t) = notification_type else { return Some(HookKind::Notification { permission: is_permission(message) }) };
    let t = t.to_ascii_lowercase();
    if ["permission", "approval", "confirm"].iter().any(|w| t.contains(w)) {
        Some(HookKind::Notification { permission: true })
    } else if matches!(t.as_str(), "question" | "elicitation_dialog") {
        Some(HookKind::Question)
    } else if t.contains("idle") {
        Some(HookKind::Notification { permission: false })
    } else {
        None
    }
}

fn is_permission(message: Option<&str>) -> bool {
    message.is_some_and(|m| {
        let m = m.to_ascii_lowercase();
        m.contains("permission") || m.contains("approve") || m.contains("allow ")
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Hook {
        kind: HookKind,
        message: Option<String>,
    },
    /// An OSC 9 / OSC 777 desktop notification printed by the program.
    Notify(String),
    Bell,
    /// The user typed into the terminal.
    Input,
    /// The shell ended; `Some(code)` when it reported one.
    Exited(Option<u32>),
}

/// What the hub sees of the terminal each frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Observation {
    /// From the window title: `Some(true)` = a busy spinner, `Some(false)` = the idle mark.
    pub title_busy: Option<bool>,
    /// When the terminal last printed anything.
    pub last_output: Option<Instant>,
    /// True when the agent process has active child processes (subagents, shells, scripts,
    /// tools) or significant CPU work in its process tree.
    pub subprocs_busy: bool,
}

/// `(from, to)` whenever the state changes.
pub type Transition = (AgentState, AgentState);

#[derive(Debug, Clone)]
pub struct Tracker {
    pub state: AgentState,
    /// When `state` was entered.
    pub since: Instant,
    /// Hook events have arrived for this session, including completion-only notify.
    pub hooked: bool,
    /// Full lifecycle hooks suppress heuristics; Codex notify only reports completion.
    lifecycle_hooks: bool,
    /// Last notification / prompt / message, for the agents panel.
    pub message: Option<String>,
    /// `message` came from terminal output (OSC 9/777/99), not from the agent's hooks.
    pub message_from_terminal: bool,
    last_input: Option<Instant>,
    burst_start: Option<Instant>,
    prev_output: Option<Instant>,
    prev_title_busy: Option<bool>,
    /// The current `Working` came from output activity (so silence can end it).
    by_activity: bool,
    /// The current `Working` is held open by active child processes (shells/scripts/subagents).
    by_subprocs: bool,
    /// Whether child processes (shells/scripts/subagents) are currently running under the agent.
    subprocs_busy: bool,
    /// Count of subagents currently active from `SubagentStart`..`SubagentStop`.
    active_subagents: u32,
    /// The agent reports its own state ([`AgentKind::reports_natively`]): while its
    /// reports are fresh, the process tree and the window title are not consulted.
    native: bool,
    /// A native agent's heartbeats stopped without a `Stop`: heuristics are back.
    stale: bool,
    /// A prompt was submitted and its `Stop` has not come yet.
    turn_open: bool,
    /// The last `Working` heartbeat.
    heartbeat: Option<Instant>,
    /// The last hook event of any kind.
    last_hook: Option<Instant>,
    /// The current waiting state is a question / permission the agent's hooks reported.
    asked: bool,
    /// The current `Working` began when the user answered such a question.
    resumed: bool,
}

impl Tracker {
    pub fn new(now: Instant) -> Self {
        Self {
            state: AgentState::Idle,
            since: now,
            hooked: false,
            lifecycle_hooks: false,
            message: None,
            message_from_terminal: false,
            last_input: None,
            burst_start: None,
            prev_output: None,
            prev_title_busy: None,
            by_activity: false,
            by_subprocs: false,
            subprocs_busy: false,
            active_subagents: 0,
            native: false,
            stale: false,
            turn_open: false,
            heartbeat: None,
            last_hook: None,
            asked: false,
            resumed: false,
        }
    }

    /// Marks the session's agent as one that reports its own state.
    pub fn set_native(&mut self, native: bool) {
        self.native = native;
    }

    /// A question or permission reported by hooks is still unanswered.
    fn ask_pending(&self) -> bool {
        self.asked && matches!(self.state, AgentState::NeedsInput | AgentState::NeedsPermission)
    }

    /// Work goes on behind the current state: an open turn, subagents, or background
    /// work the agent keeps reporting.
    fn work_behind(&self, now: Instant) -> bool {
        self.turn_open || self.active_subagents > 0 || self.heartbeat.is_some_and(|h| now.saturating_duration_since(h) < HEARTBEAT_TIMEOUT)
    }

    /// A `Working` heartbeat: the turn itself is over, background work goes on.
    fn beat(&mut self, now: Instant) {
        self.heartbeat = Some(now);
        self.turn_open = false;
    }

    /// `Working` that ends by itself: once nothing runs and the terminal is quiet, it is done.
    fn soften(&mut self) {
        self.by_subprocs = true;
    }

    fn set(&mut self, to: AgentState, now: Instant) -> Option<Transition> {
        self.by_activity = false;
        self.by_subprocs = false;
        self.asked = false;
        self.resumed = false;
        if self.state == to {
            return None;
        }
        let from = std::mem::replace(&mut self.state, to);
        self.since = now;
        Some((from, to))
    }

    pub fn apply(&mut self, event: Event, now: Instant) -> Option<Transition> {
        match event {
            Event::Input => {
                self.last_input = Some(now);
                // Typing answers whatever was asked: the attention is dealt with. When the
                // question came in the middle of work, the work goes on (a long tool run
                // after its permission is not "idle").
                if self.ask_pending() && self.work_behind(now) {
                    let t = self.set(AgentState::Working, now);
                    self.resumed = true;
                    t
                } else if self.state.needs_attention() {
                    self.set(AgentState::Idle, now)
                } else {
                    None
                }
            }
            Event::Bell => match self.state {
                // Child scripts and shells often ring `\x07` while Claude is working; never
                // let a bell interrupt a hooked turn, an active spinner, or running subprocesses.
                AgentState::Idle if !self.subprocs_busy && self.active_subagents == 0 => self.set(AgentState::NeedsInput, now),
                AgentState::Working if !self.hooked && !self.subprocs_busy && self.active_subagents == 0 && self.prev_title_busy != Some(true) => {
                    self.set(AgentState::NeedsInput, now)
                }
                _ => None,
            },
            Event::Notify(text) => {
                let lower = text.to_ascii_lowercase();
                let to = if is_permission(Some(&text)) {
                    AgentState::NeedsPermission
                } else if ["complete", "finished", "done"].iter().any(|w| lower.contains(w)) {
                    AgentState::Done
                } else {
                    AgentState::NeedsInput
                };
                // Ignore non-permission terminal notifications while child processes or subagents are still running.
                if to != AgentState::NeedsPermission
                    && self.state == AgentState::Working
                    && (self.subprocs_busy || self.active_subagents > 0 || self.prev_title_busy == Some(true))
                {
                    return None;
                }
                self.message = Some(text);
                self.message_from_terminal = true;
                self.set(to, now)
            }
            Event::Hook { kind, message } => {
                self.hooked = !matches!(kind, HookKind::SessionEnd);
                match kind {
                    HookKind::SessionEnd => self.lifecycle_hooks = false,
                    HookKind::TurnComplete => {}
                    _ => self.lifecycle_hooks = true,
                }
                self.last_hook = Some(now);
                self.stale = false;
                // Reports about background work never hide a question still on screen.
                if self.ask_pending() && matches!(kind, HookKind::Heartbeat | HookKind::SubagentStart | HookKind::SubagentStop) {
                    match kind {
                        HookKind::Heartbeat => self.beat(now),
                        HookKind::SubagentStart => self.active_subagents = self.active_subagents.saturating_add(1),
                        _ => self.active_subagents = self.active_subagents.saturating_sub(1),
                    }
                    return None;
                }
                if let Some(m) = message.filter(|m| !m.trim().is_empty()) {
                    self.message = Some(m);
                    self.message_from_terminal = false;
                }
                match kind {
                    HookKind::SessionStart | HookKind::SessionEnd => {
                        self.active_subagents = 0;
                        self.turn_open = false;
                        self.heartbeat = None;
                        self.set(AgentState::Idle, now)
                    }
                    HookKind::PromptSubmit => {
                        if self.turn_open {
                            // The last turn never stopped (interrupted): its subagents went with it.
                            self.active_subagents = 0;
                        }
                        self.turn_open = true;
                        self.heartbeat = None;
                        self.set(AgentState::Working, now)
                    }
                    HookKind::ToolActivity => {
                        // Any report of work keeps a running heartbeat fresh.
                        if self.heartbeat.is_some() {
                            self.heartbeat = Some(now);
                        }
                        self.set(AgentState::Working, now)
                    }
                    HookKind::Heartbeat => {
                        self.beat(now);
                        self.set(AgentState::Working, now)
                    }
                    HookKind::SubagentStart => {
                        self.active_subagents = self.active_subagents.saturating_add(1);
                        self.set(AgentState::Working, now)
                    }
                    HookKind::Notification { permission: true } => {
                        let t = self.set(AgentState::NeedsPermission, now);
                        self.asked = true;
                        t
                    }
                    HookKind::Question => {
                        let t = self.set(AgentState::NeedsInput, now);
                        self.asked = true;
                        t
                    }
                    HookKind::Notification { permission: false } => {
                        // Do not mark as NeedsInput if subagents, child scripts, or the spinner are still active.
                        if self.subprocs_busy || self.active_subagents > 0 || self.prev_title_busy == Some(true) {
                            return None;
                        }
                        // The agent itself says it sits at its prompt: no turn is open.
                        self.turn_open = false;
                        self.set(AgentState::NeedsInput, now)
                    }
                    HookKind::Stop | HookKind::TurnComplete => {
                        self.turn_open = false;
                        self.heartbeat = None;
                        if self.native {
                            // It stops only when nothing of the conversation runs any more.
                            self.active_subagents = 0;
                            return self.set(AgentState::Done, now);
                        }
                        if kind == HookKind::Stop && self.active_subagents > 0 {
                            // Background subagents outlive the turn: their work is still work.
                            return self.set(AgentState::Working, now);
                        }
                        self.active_subagents = 0;
                        if self.subprocs_busy {
                            let t = self.set(AgentState::Working, now);
                            self.soften();
                            return t;
                        }
                        self.set(AgentState::Done, now)
                    }
                    HookKind::SubagentStop => {
                        self.active_subagents = self.active_subagents.saturating_sub(1);
                        if self.native {
                            return None;
                        }
                        match self.state {
                            // The last subagent that outlived its turn: done, unless the
                            // parent picks its result up (then its own `Stop` follows).
                            AgentState::Working if !self.turn_open && self.active_subagents == 0 => {
                                self.soften();
                                None
                            }
                            // A subagent finished while the session was marked Done or
                            // NeedsInput: the parent usually continues with its result.
                            AgentState::Done | AgentState::NeedsInput => {
                                let t = self.set(AgentState::Working, now);
                                self.soften();
                                t
                            }
                            _ => None,
                        }
                    }
                }
            }
            Event::Exited(code) => {
                self.active_subagents = 0;
                self.turn_open = false;
                self.heartbeat = None;
                match code {
                    Some(0) => self.set(AgentState::Done, now),
                    _ => self.set(AgentState::Error, now),
                }
            }
        }
    }

    /// The user has seen what the session wanted (opened it, "Mark as read"): an
    /// attention state settles to idle.
    pub fn acknowledge(&mut self, now: Instant) -> Option<Transition> {
        if self.state.needs_attention() { self.set(AgentState::Idle, now) } else { None }
    }

    /// Applies the heuristics to what the terminal shows now.
    pub fn observe(&mut self, obs: Observation, now: Instant) -> Option<Transition> {
        self.expire_holds(now);
        let obs = if self.native && self.lifecycle_hooks && !self.stale { Observation { title_busy: None, subprocs_busy: false, ..obs } } else { obs };
        self.subprocs_busy = obs.subprocs_busy;
        if let Some(t) = obs.last_output
            && self.prev_output != Some(t)
        {
            if self.prev_output.is_none_or(|p| t.saturating_duration_since(p) > BURST_GAP) {
                self.burst_start = Some(t);
            }
            self.prev_output = Some(t);
        }
        // While child processes (shells, scripts, subagents) are running under the agent,
        // keep the activity clock warm and keep the session in `Working` (unless awaiting permission).
        if obs.subprocs_busy {
            self.prev_output = Some(now);
            if self.state != AgentState::Working && self.state != AgentState::NeedsPermission && !self.ask_pending() {
                let t = self.set(AgentState::Working, now);
                self.by_subprocs = true;
                return t;
            }
        }
        let prev_busy = std::mem::replace(&mut self.prev_title_busy, obs.title_busy);
        match obs.title_busy {
            // Whenever the braille spinner is spinning in the title, the agent is working
            // (even if it was previously marked Done or NeedsInput).
            Some(true) if self.state != AgentState::Working && self.state != AgentState::NeedsPermission && !self.ask_pending() => {
                return self.set(AgentState::Working, now);
            }
            // Only let `✳` (title_busy == Some(false)) mark Done when hooks are NOT active
            // and no child processes or subagents are still running.
            Some(false)
                if prev_busy == Some(true)
                    && self.state == AgentState::Working
                    && !self.lifecycle_hooks
                    && !obs.subprocs_busy
                    && self.active_subagents == 0 =>
            {
                return self.set(AgentState::Done, now);
            }
            _ => {}
        }
        if self.state == AgentState::Working
            && self.by_subprocs
            && !obs.subprocs_busy
            && self.active_subagents == 0
            && obs.title_busy != Some(true)
            && self.quiet_for(now) >= QUIET_DONE
        {
            return self.set(AgentState::Done, now);
        }
        // Work resumed by an answer, but the agent's title has shown its idle mark since:
        // the turn was cancelled instead (no `Stop` comes after an interrupt).
        if self.state == AgentState::Working
            && self.resumed
            && obs.title_busy == Some(false)
            && !obs.subprocs_busy
            && self.active_subagents == 0
            && now.saturating_duration_since(self.since) >= QUIET_DONE
        {
            self.turn_open = false;
            return self.set(AgentState::Idle, now);
        }
        // The title speaks for programs that set one; hooks speak for hooked sessions.
        if self.lifecycle_hooks || obs.title_busy == Some(true) {
            return None;
        }
        if obs.title_busy.is_some() && !self.output_is_work(now) {
            return None;
        }
        match self.state {
            AgentState::Idle | AgentState::Done | AgentState::NeedsInput if self.output_is_work(now) => {
                let t = self.set(AgentState::Working, now);
                self.by_activity = true;
                t
            }
            AgentState::Working if self.by_activity && !obs.subprocs_busy && self.active_subagents == 0 && self.quiet_for(now) >= QUIET_DONE => {
                self.set(AgentState::Done, now)
            }
            _ => None,
        }
    }

    /// Holds that keep a finished turn in `Working` do not last forever: when the reports
    /// behind them stop coming, the session falls back to the heuristics (and ends once
    /// nothing runs and the terminal is quiet).
    fn expire_holds(&mut self, now: Instant) {
        if self.state != AgentState::Working || self.turn_open {
            return;
        }
        if self.heartbeat.is_some_and(|h| now.saturating_duration_since(h) >= HEARTBEAT_TIMEOUT) {
            self.heartbeat = None;
            self.stale = true;
            self.soften();
        }
        if self.active_subagents > 0 && self.last_hook.is_some_and(|h| now.saturating_duration_since(h) >= SUBAGENT_STALE) {
            self.active_subagents = 0;
            self.soften();
        }
    }

    /// When a hold may expire or a resumed turn may turn out cancelled.
    fn hold_recheck(&self, now: Instant) -> Option<Duration> {
        if self.state != AgentState::Working {
            return None;
        }
        let left = |from: Instant, limit: Duration| limit.saturating_sub(now.saturating_duration_since(from));
        let heartbeat = self.heartbeat.filter(|_| !self.turn_open).map(|h| left(h, HEARTBEAT_TIMEOUT));
        let subagents = self.last_hook.filter(|_| !self.turn_open && self.active_subagents > 0).map(|h| left(h, SUBAGENT_STALE));
        let resumed = Some(left(self.since, QUIET_DONE)).filter(|d| self.resumed && !d.is_zero());
        [heartbeat, subagents, resumed].into_iter().flatten().min()
    }

    fn quiet_for(&self, now: Instant) -> Duration {
        self.prev_output.map_or(Duration::MAX, |t| now.saturating_duration_since(t))
    }

    fn output_is_work(&self, now: Instant) -> bool {
        let (Some(start), Some(last)) = (self.burst_start, self.prev_output) else { return false };
        let typing = self.last_input.is_some_and(|i| now.saturating_duration_since(i) < INPUT_QUIET || i >= start);
        !typing && self.quiet_for(now) < BURST_GAP && last.saturating_duration_since(start) >= BURST_MIN
    }

    /// How soon `observe` should run again even if nothing is printed (a silence can
    /// end a turn). `None` when only new output or events can change anything.
    pub fn recheck_in(&self, now: Instant) -> Option<Duration> {
        let floor = Duration::from_millis(100);
        let hold = self.hold_recheck(now).map(|d| d.max(floor));
        [hold, self.heuristic_recheck(now)].into_iter().flatten().min()
    }

    fn heuristic_recheck(&self, now: Instant) -> Option<Duration> {
        if self.lifecycle_hooks && !self.by_subprocs {
            return None;
        }
        match self.state {
            AgentState::Working if (self.by_activity || self.by_subprocs) && !self.subprocs_busy => {
                Some(QUIET_DONE.saturating_sub(self.quiet_for(now)).max(Duration::from_millis(100)))
            }
            AgentState::Idle if self.quiet_for(now) < BURST_GAP => Some(Duration::from_millis(250)),
            _ => None,
        }
    }
}

/// Reads a busy / idle hint from a window title. Claude Code prefixes its title with a
/// braille spinner frame while it works and with `✳` when it waits; other CLIs that
/// animate a braille spinner count as busy too.
pub fn title_activity(kind: Option<AgentKind>, title: &str) -> Option<bool> {
    let first = title.trim_start().chars().next()?;
    if ('\u{2801}'..='\u{28FF}').contains(&first) {
        return Some(true);
    }
    (kind == Some(AgentKind::Claude) && first == '✳').then_some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Streams output every 100 ms over `[from, to)` and observes each step.
    fn stream(t: &mut Tracker, start: Instant, from: u64, to: u64) -> Vec<Transition> {
        let mut out = Vec::new();
        let mut at = from;
        while at < to {
            let now = start + ms(at);
            out.extend(t.observe(Observation { title_busy: None, last_output: Some(now), subprocs_busy: false }, now));
            at += 100;
        }
        out
    }

    fn quiet(t: &mut Tracker, start: Instant, at: u64) -> Option<Transition> {
        let last = t.prev_output;
        t.observe(Observation { title_busy: None, last_output: last, subprocs_busy: false }, start + ms(at))
    }

    #[test]
    fn codex_completion_does_not_disable_tracking_the_next_turn() {
        let start = Instant::now();
        let mut t = Tracker::new(start);
        stream(&mut t, start, 0, 1500);
        assert_eq!(t.state, AgentState::Working);
        t.apply(Event::Hook { kind: HookKind::TurnComplete, message: Some("First answer".into()) }, start + ms(1600));
        assert!(t.hooked);
        assert_eq!(t.state, AgentState::Done);
        t.apply(Event::Input, start + ms(4000));
        assert_eq!(t.state, AgentState::Idle);
        assert_eq!(stream(&mut t, start, 6000, 7500), vec![(AgentState::Idle, AgentState::Working)]);
        t.apply(Event::Hook { kind: HookKind::TurnComplete, message: Some("Second answer".into()) }, start + ms(7600));
        assert_eq!(t.state, AgentState::Done);
        assert_eq!(t.message.as_deref(), Some("Second answer"));
        t.apply(Event::Notify("Approval needed: allow command?".into()), start + ms(9000));
        assert_eq!(t.state, AgentState::NeedsPermission);
    }

    #[test]
    fn sustained_output_is_work_and_silence_finishes_it() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        let changes = stream(&mut t, t0, 0, 1500);
        assert_eq!(changes, vec![(AgentState::Idle, AgentState::Working)]);
        assert_eq!(quiet(&mut t, t0, 3000), None, "a short pause is still work");
        assert!(t.recheck_in(t0 + ms(3000)).is_some());
        assert_eq!(quiet(&mut t, t0, 4500), Some((AgentState::Working, AgentState::Done)));
        assert_eq!(t.recheck_in(t0 + ms(4500)), None);
    }

    #[test]
    fn short_bursts_and_typing_echo_are_not_work() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        assert!(stream(&mut t, t0, 0, 600).is_empty(), "a redraw is not work");
        // The user types for two seconds: echo is not the agent working.
        let mut at = 5000;
        while at < 7000 {
            t.apply(Event::Input, t0 + ms(at));
            assert!(stream(&mut t, t0, at, at + 100).is_empty());
            at += 100;
        }
        assert_eq!(t.state, AgentState::Idle);
    }

    #[test]
    fn claude_title_spinner_drives_working_and_done() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        let busy = |b| Observation { title_busy: Some(b), last_output: Some(t0), subprocs_busy: false };
        assert_eq!(t.observe(busy(false), t0), None);
        assert_eq!(t.observe(busy(true), t0 + ms(10)), Some((AgentState::Idle, AgentState::Working)));
        assert_eq!(t.observe(busy(true), t0 + ms(20)), None);
        assert_eq!(t.observe(busy(false), t0 + ms(30)), Some((AgentState::Working, AgentState::Done)));
        // If spinner resumes after Done, it returns to Working!
        assert_eq!(t.observe(busy(true), t0 + ms(40)), Some((AgentState::Done, AgentState::Working)));
        assert_eq!(title_activity(Some(AgentKind::Claude), "⠐ Fix the build"), Some(true));
        assert_eq!(title_activity(Some(AgentKind::Claude), "✳ Fix the build"), Some(false));
        assert_eq!(title_activity(Some(AgentKind::Codex), "✳ x"), None);
        assert_eq!(title_activity(None, "pwsh"), None);
        assert_eq!(title_activity(None, ""), None);
    }

    #[test]
    fn subagents_and_running_scripts_keep_claude_working() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        let hook = |kind| Event::Hook { kind, message: None };
        t.apply(hook(HookKind::PromptSubmit), t0);
        assert_eq!(t.state, AgentState::Working);

        // Title reverting to `✳` (Some(false)) or a child script ringing Bell while hooked
        // or while subprocs_busy is true must NOT end the Working state.
        let obs_script = Observation { title_busy: Some(false), last_output: Some(t0), subprocs_busy: true };
        assert_eq!(t.observe(obs_script, t0 + ms(2000)), None);
        assert_eq!(t.apply(Event::Bell, t0 + ms(2500)), None);
        assert_eq!(t.apply(hook(HookKind::Notification { permission: false }), t0 + ms(3000)), None);
        assert_eq!(t.state, AgentState::Working);

        // Even if Stop arrives while a background subagent/script is still running, it stays Working.
        assert_eq!(t.apply(hook(HookKind::Stop), t0 + ms(4000)), None);
        assert_eq!(t.state, AgentState::Working);

        // Once the child script/subagent finishes and QUIET_DONE elapses, it settles to Done.
        let obs_idle = Observation { title_busy: Some(false), last_output: Some(t0 + ms(4000)), subprocs_busy: false };
        assert_eq!(t.observe(obs_idle, t0 + ms(4500)), None);
        assert_eq!(t.observe(obs_idle, t0 + ms(8000)), Some((AgentState::Working, AgentState::Done)));
    }

    #[test]
    fn hooks_are_authoritative() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        let hook = |kind, message: Option<&str>| Event::Hook { kind, message: message.map(String::from) };
        assert_eq!(t.apply(hook(HookKind::SessionStart, None), t0), None);
        assert!(t.hooked);
        assert_eq!(t.apply(hook(HookKind::PromptSubmit, Some("fix it")), t0), Some((AgentState::Idle, AgentState::Working)));
        assert_eq!(t.message.as_deref(), Some("fix it"));
        // Activity heuristics are off once hooked: silence does not end the turn.
        stream(&mut t, t0, 0, 1500);
        assert_eq!(quiet(&mut t, t0, 9000), None);
        let perm = hook(HookKind::Notification { permission: true }, Some("Claude needs your permission to use Bash"));
        assert_eq!(t.apply(perm, t0 + ms(9000)), Some((AgentState::Working, AgentState::NeedsPermission)));
        assert_eq!(t.since, t0 + ms(9000));
        // The permission is answered in the middle of the turn: the turn goes on.
        assert_eq!(t.apply(Event::Input, t0 + ms(9500)), Some((AgentState::NeedsPermission, AgentState::Working)));
        assert_eq!(t.apply(hook(HookKind::SubagentStop, None), t0 + ms(9600)), None);
        assert_eq!(t.apply(hook(HookKind::Stop, None), t0 + ms(9700)), Some((AgentState::Working, AgentState::Done)));
        assert_eq!(t.apply(hook(HookKind::SessionEnd, None), t0 + ms(9800)), Some((AgentState::Done, AgentState::Idle)));
        assert!(!t.hooked);
    }

    #[test]
    fn bells_notifications_and_exits() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        assert_eq!(t.apply(Event::Bell, t0), Some((AgentState::Idle, AgentState::NeedsInput)));
        assert_eq!(t.apply(Event::Bell, t0), None);
        assert_eq!(t.apply(Event::Notify("Claude needs your permission to use Edit".into()), t0), Some((AgentState::NeedsInput, AgentState::NeedsPermission)));
        assert_eq!(t.apply(Event::Notify("Task complete".into()), t0), Some((AgentState::NeedsPermission, AgentState::Done)));
        assert_eq!(t.apply(Event::Notify("Claude is waiting for your input".into()), t0), Some((AgentState::Done, AgentState::NeedsInput)));
        assert_eq!(t.apply(Event::Exited(Some(1)), t0), Some((AgentState::NeedsInput, AgentState::Error)));
        assert_eq!(t.apply(Event::Exited(Some(0)), t0), Some((AgentState::Error, AgentState::Done)));
    }

    #[test]
    fn hook_names_parse() {
        assert_eq!(HookKind::parse("UserPromptSubmit", None, None), Some(HookKind::PromptSubmit));
        assert_eq!(HookKind::parse("Notification", Some("permission_prompt"), None), Some(HookKind::Notification { permission: true }));
        assert_eq!(HookKind::parse("Notification", Some("idle_prompt"), Some("permission")), Some(HookKind::Notification { permission: false }));
        assert_eq!(HookKind::parse("Notification", None, Some("Claude needs your permission")), Some(HookKind::Notification { permission: true }));
        assert_eq!(HookKind::parse("agent-turn-complete", None, None), Some(HookKind::TurnComplete));
        assert_eq!(HookKind::parse("PreToolUse", None, None), Some(HookKind::ToolActivity));
        assert_eq!(HookKind::parse("PostToolUse", None, None), Some(HookKind::ToolActivity));
        assert_eq!(HookKind::parse("Working", None, None), Some(HookKind::Heartbeat));
        for t in ["permission_prompt", "approval", "confirm"] {
            assert_eq!(HookKind::parse("Notification", Some(t), None), Some(HookKind::Notification { permission: true }), "{t}");
        }
        assert_eq!(HookKind::parse("Notification", Some("question"), None), Some(HookKind::Question));
        assert_eq!(HookKind::parse("Notification", Some("elicitation_dialog"), None), Some(HookKind::Question));
        // Not a wait (and types added later): ignored instead of guessed.
        assert_eq!(HookKind::parse("Notification", Some("auth_success"), Some("permission")), None);
        assert_eq!(HookKind::parse("Notification", Some("something_new"), None), None);
        assert_eq!(HookKind::parse("SomethingNew", None, None), None);
    }

    #[test]
    fn acknowledging_clears_attention_only() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        t.apply(Event::Hook { kind: HookKind::PromptSubmit, message: None }, t0);
        assert_eq!(t.acknowledge(t0), None, "work is not dismissed");
        t.apply(Event::Hook { kind: HookKind::Stop, message: None }, t0);
        assert_eq!(t.acknowledge(t0), Some((AgentState::Done, AgentState::Idle)));
    }

    #[test]
    fn urgency_orders_attention_first() {
        let mut v = [AgentState::Idle, AgentState::Done, AgentState::Working, AgentState::NeedsPermission, AgentState::NeedsInput];
        v.sort_by_key(|s| s.urgency());
        assert_eq!(v[0], AgentState::NeedsPermission);
        assert_eq!(v[4], AgentState::Idle);
        assert!(AgentState::Done.needs_attention() && !AgentState::Working.needs_attention());
    }

    fn hook(kind: HookKind, message: Option<&str>) -> Event {
        Event::Hook { kind, message: message.map(String::from) }
    }

    fn native(t0: Instant) -> Tracker {
        let mut t = Tracker::new(t0);
        t.set_native(true);
        t
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// What the terminal of a busy machine shows: child processes, a spinner title, output.
    fn noisy(now: Instant) -> Observation {
        Observation { title_busy: Some(true), last_output: Some(now), subprocs_busy: true }
    }

    fn still(t0: Instant) -> Observation {
        Observation { title_busy: None, last_output: Some(t0), subprocs_busy: false }
    }

    #[test]
    fn native_agent_turn_from_start_to_done() {
        let t0 = Instant::now();
        let mut t = native(t0);
        assert_eq!(t.apply(hook(HookKind::SessionStart, None), t0), None);
        assert_eq!((t.state, t.hooked), (AgentState::Idle, true));
        // Its own reports decide: a busy process tree or title does not start work.
        assert_eq!(t.observe(noisy(t0 + secs(1)), t0 + secs(1)), None);
        assert_eq!(t.apply(hook(HookKind::PromptSubmit, Some("deploy the lobby")), t0 + secs(2)), Some((AgentState::Idle, AgentState::Working)));
        assert_eq!(t.message.as_deref(), Some("deploy the lobby"));
        assert_eq!(t.apply(hook(HookKind::ToolActivity, None), t0 + secs(3)), None);
        // A long silent turn stays working: no timeout applies while the turn is open.
        assert_eq!(t.observe(still(t0), t0 + secs(1200)), None);
        assert_eq!(t.recheck_in(t0 + secs(1200)), None);
        assert_eq!(t.apply(hook(HookKind::SubagentStop, Some("sub-session finished")), t0 + secs(1201)), None);
        assert_eq!(t.state, AgentState::Working);
        // Stop means nothing runs any more, whatever the process tree looks like.
        assert_eq!(t.observe(noisy(t0 + secs(1202)), t0 + secs(1202)), None);
        assert_eq!(t.apply(hook(HookKind::Stop, Some("Deployed.")), t0 + secs(1203)), Some((AgentState::Working, AgentState::Done)));
        assert_eq!(t.observe(noisy(t0 + secs(1204)), t0 + secs(1204)), None);
        assert_eq!(t.state, AgentState::Done);
        assert_eq!(t.apply(hook(HookKind::SubagentStop, None), t0 + secs(1205)), None, "ignored for state");
        assert_eq!(t.acknowledge(t0 + secs(1206)), Some((AgentState::Done, AgentState::Idle)));
        assert_eq!(t.apply(hook(HookKind::SessionEnd, None), t0 + secs(1207)), None);
        assert!(!t.hooked);
    }

    #[test]
    fn native_agent_waits_for_the_user_in_every_asking_state() {
        let t0 = Instant::now();
        for (kind, state) in [
            (HookKind::parse("Notification", Some("permission_prompt"), None).unwrap(), AgentState::NeedsPermission),
            (HookKind::parse("Notification", Some("approval"), None).unwrap(), AgentState::NeedsPermission),
            (HookKind::parse("Notification", Some("confirm"), None).unwrap(), AgentState::NeedsPermission),
            (HookKind::parse("Notification", Some("question"), None).unwrap(), AgentState::NeedsInput),
        ] {
            let mut t = native(t0);
            t.apply(hook(HookKind::PromptSubmit, None), t0);
            assert_eq!(t.apply(hook(kind, Some("Restart production?")), t0 + secs(1)), Some((AgentState::Working, state)));
            assert!(state.needs_attention());
            assert_eq!(t.message.as_deref(), Some("Restart production?"));
            // Background reports and a busy terminal do not hide the question...
            assert_eq!(t.apply(hook(HookKind::Heartbeat, Some("2 sub-sessions running")), t0 + secs(2)), None);
            assert_eq!(t.apply(hook(HookKind::SubagentStop, None), t0 + secs(3)), None);
            assert_eq!(t.observe(noisy(t0 + secs(4)), t0 + secs(4)), None);
            assert_eq!((t.state, t.message.as_deref()), (state, Some("Restart production?")));
            // ...the answer does, and the turn goes on.
            assert_eq!(t.apply(Event::Input, t0 + secs(5)), Some((state, AgentState::Working)));
            assert_eq!(t.apply(hook(HookKind::Stop, None), t0 + secs(6)), Some((AgentState::Working, AgentState::Done)));
        }
        // Answered elsewhere (no key typed here): the next turn event ends the wait.
        let mut t = native(t0);
        t.apply(hook(HookKind::PromptSubmit, None), t0);
        t.apply(hook(HookKind::Notification { permission: true }, Some("Approve the proposal")), t0);
        assert_eq!(t.apply(hook(HookKind::ToolActivity, None), t0 + secs(1)), Some((AgentState::NeedsPermission, AgentState::Working)));
        // A question with no work behind it: answering leaves the agent idle.
        let mut t = native(t0);
        t.apply(hook(HookKind::Question, Some("Which server?")), t0);
        assert_eq!(t.apply(Event::Input, t0 + secs(1)), Some((AgentState::NeedsInput, AgentState::Idle)));
    }

    #[test]
    fn heartbeats_keep_background_work_working_until_stop() {
        let t0 = Instant::now();
        let mut t = native(t0);
        t.apply(hook(HookKind::PromptSubmit, None), t0);
        // The reply is out, sub-sessions and a code job still run: heartbeats, no Stop.
        for i in 0..20 {
            let now = t0 + secs(10 + i * 15);
            assert_eq!(t.apply(hook(HookKind::Heartbeat, Some("2 sub-sessions running")), now), None);
            assert_eq!(t.observe(still(t0), now + secs(14)), None);
            assert_eq!(t.state, AgentState::Working);
            assert!(t.recheck_in(now + secs(14)).is_some_and(|d| d <= HEARTBEAT_TIMEOUT), "the timeout is scheduled");
        }
        assert_eq!(t.message.as_deref(), Some("2 sub-sessions running"));
        assert_eq!(t.apply(hook(HookKind::Stop, Some("All done.")), t0 + secs(400)), Some((AgentState::Working, AgentState::Done)));
        assert_eq!(t.observe(still(t0), t0 + secs(500)), None, "no stale heartbeat left behind");
        // New background work after a finished turn counts again.
        assert_eq!(t.apply(hook(HookKind::Heartbeat, Some("code job building")), t0 + secs(600)), Some((AgentState::Done, AgentState::Working)));
    }

    #[test]
    fn lost_heartbeats_fall_back_to_the_heuristics() {
        let t0 = Instant::now();
        let mut t = native(t0);
        t.apply(hook(HookKind::Stop, None), t0);
        t.apply(hook(HookKind::Heartbeat, Some("code job building")), t0 + secs(1));
        assert_eq!(t.state, AgentState::Working);
        assert_eq!(t.observe(still(t0), t0 + secs(45)), None, "44 s without a heartbeat is still fresh");
        // Nothing for 45 s: a quiet terminal with no child processes is done...
        assert_eq!(t.observe(still(t0), t0 + secs(46)), Some((AgentState::Working, AgentState::Done)));

        // ...while one that still runs something stays working until that ends.
        let mut t = native(t0);
        t.apply(hook(HookKind::Heartbeat, None), t0);
        let busy = |now| Observation { title_busy: None, last_output: Some(now), subprocs_busy: true };
        assert_eq!(t.observe(busy(t0 + secs(50)), t0 + secs(50)), None);
        assert_eq!(t.state, AgentState::Working);
        assert!(t.recheck_in(t0 + secs(50)).is_none(), "nothing to wait for while children run");
        let idle = Observation { title_busy: None, last_output: Some(t0 + secs(50)), subprocs_busy: false };
        assert_eq!(t.observe(idle, t0 + secs(51)), None);
        assert_eq!(t.observe(idle, t0 + secs(54)), Some((AgentState::Working, AgentState::Done)));

        // A heartbeat that comes back makes the reports authoritative again.
        let mut t = native(t0);
        t.apply(hook(HookKind::Heartbeat, None), t0);
        assert_eq!(t.observe(busy(t0 + secs(50)), t0 + secs(50)), None);
        t.apply(hook(HookKind::Heartbeat, None), t0 + secs(60));
        assert_eq!(t.observe(still(t0), t0 + secs(70)), None);
        assert_eq!(t.state, AgentState::Working);
    }

    #[test]
    fn claude_background_subagents_outlive_the_turn() {
        let t0 = Instant::now();
        let idle_title = |at| Observation { title_busy: Some(false), last_output: Some(at), subprocs_busy: false };
        let mut t = Tracker::new(t0);
        t.apply(hook(HookKind::PromptSubmit, None), t0);
        t.apply(hook(HookKind::SubagentStart, None), t0 + secs(1));
        t.apply(hook(HookKind::SubagentStart, None), t0 + secs(1));
        // The main turn ends while both still run: not done yet.
        assert_eq!(t.apply(hook(HookKind::Stop, None), t0 + secs(5)), None);
        assert_eq!(t.observe(idle_title(t0 + secs(5)), t0 + secs(120)), None);
        assert_eq!(t.apply(hook(HookKind::SubagentStop, None), t0 + secs(130)), None);
        assert_eq!(t.observe(idle_title(t0 + secs(5)), t0 + secs(200)), None);
        assert_eq!(t.state, AgentState::Working, "one is still running");
        // The last one ends; the parent stays quiet: done.
        assert_eq!(t.apply(hook(HookKind::SubagentStop, None), t0 + secs(210)), None);
        assert_eq!(t.observe(idle_title(t0 + secs(209)), t0 + secs(211)), None, "the parent may pick the result up");
        assert_eq!(t.observe(idle_title(t0 + secs(209)), t0 + secs(214)), Some((AgentState::Working, AgentState::Done)));

        // Same, but the parent continues with the result: its own Stop ends the work.
        let mut t = Tracker::new(t0);
        t.apply(hook(HookKind::PromptSubmit, None), t0);
        t.apply(hook(HookKind::SubagentStart, None), t0 + secs(1));
        t.apply(hook(HookKind::Stop, None), t0 + secs(5));
        t.apply(hook(HookKind::SubagentStop, None), t0 + secs(60));
        let spinning = Observation { title_busy: Some(true), last_output: Some(t0 + secs(60)), subprocs_busy: false };
        assert_eq!(t.observe(spinning, t0 + secs(90)), None);
        assert_eq!(t.state, AgentState::Working);
        assert_eq!(t.apply(hook(HookKind::Stop, None), t0 + secs(95)), Some((AgentState::Working, AgentState::Done)));
    }

    #[test]
    fn claude_subagent_counts_do_not_get_stuck() {
        let t0 = Instant::now();
        // A subagent inside the turn: the turn's Stop is done.
        let mut t = Tracker::new(t0);
        t.apply(hook(HookKind::PromptSubmit, None), t0);
        t.apply(hook(HookKind::SubagentStart, None), t0);
        assert_eq!(t.apply(hook(HookKind::SubagentStop, None), t0 + secs(9)), None);
        assert_eq!(t.apply(hook(HookKind::Stop, None), t0 + secs(10)), Some((AgentState::Working, AgentState::Done)));
        // An interrupted turn never reports its subagent's end: the next turn starts clean.
        let mut t = Tracker::new(t0);
        t.apply(hook(HookKind::PromptSubmit, None), t0);
        t.apply(hook(HookKind::SubagentStart, None), t0);
        t.apply(hook(HookKind::PromptSubmit, None), t0 + secs(30));
        assert_eq!(t.apply(hook(HookKind::Stop, None), t0 + secs(40)), Some((AgentState::Working, AgentState::Done)));
        // A background subagent whose end is never reported is given up on.
        let mut t = Tracker::new(t0);
        t.apply(hook(HookKind::PromptSubmit, None), t0);
        t.apply(hook(HookKind::SubagentStart, None), t0);
        assert_eq!(t.apply(hook(HookKind::Stop, None), t0 + secs(10)), None);
        let quiet = Observation { title_busy: Some(false), last_output: Some(t0), subprocs_busy: false };
        assert_eq!(t.observe(quiet, t0 + secs(10) + SUBAGENT_STALE - secs(1)), None);
        assert!(t.recheck_in(t0 + secs(10) + SUBAGENT_STALE - secs(1)).is_some());
        assert_eq!(t.observe(quiet, t0 + secs(10) + SUBAGENT_STALE), Some((AgentState::Working, AgentState::Done)));
    }

    #[test]
    fn answering_a_permission_keeps_a_long_tool_run_working() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        t.apply(hook(HookKind::PromptSubmit, None), t0);
        t.apply(hook(HookKind::Notification { permission: true }, Some("Claude needs your permission to use Bash")), t0 + secs(1));
        assert_eq!(t.apply(Event::Input, t0 + secs(2)), Some((AgentState::NeedsPermission, AgentState::Working)));
        // The tool runs for minutes: the spinner title, or no title at all, is work.
        let spinning = Observation { title_busy: Some(true), last_output: Some(t0 + secs(2)), subprocs_busy: false };
        assert_eq!(t.observe(spinning, t0 + secs(300)), None);
        assert_eq!(t.observe(still(t0), t0 + secs(600)), None);
        assert_eq!(t.state, AgentState::Working);
        assert_eq!(t.apply(hook(HookKind::Stop, None), t0 + secs(601)), Some((AgentState::Working, AgentState::Done)));

        // Declined with Esc: no Stop comes, the title goes back to the idle mark.
        let mut t = Tracker::new(t0);
        t.apply(hook(HookKind::PromptSubmit, None), t0);
        t.apply(hook(HookKind::Notification { permission: true }, None), t0 + secs(1));
        t.apply(Event::Input, t0 + secs(2));
        let idle_title = Observation { title_busy: Some(false), last_output: Some(t0 + secs(2)), subprocs_busy: false };
        assert_eq!(t.observe(idle_title, t0 + secs(3)), None);
        assert!(t.recheck_in(t0 + secs(3)).is_some());
        assert_eq!(t.observe(idle_title, t0 + secs(6)), Some((AgentState::Working, AgentState::Idle)));
        // Typing after a finished turn still just clears the badge.
        t.apply(hook(HookKind::Stop, None), t0 + secs(7));
        assert_eq!(t.apply(Event::Input, t0 + secs(8)), Some((AgentState::Done, AgentState::Idle)));
    }

    #[test]
    fn a_question_is_not_overridden_by_a_busy_terminal() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        t.apply(hook(HookKind::PromptSubmit, None), t0);
        assert_eq!(t.apply(hook(HookKind::Question, Some("Which branch?")), t0 + secs(1)), Some((AgentState::Working, AgentState::NeedsInput)));
        assert_eq!(t.observe(noisy(t0 + secs(2)), t0 + secs(2)), None);
        assert_eq!(t.apply(hook(HookKind::SubagentStop, None), t0 + secs(3)), None);
        assert_eq!(t.state, AgentState::NeedsInput);
    }
}
