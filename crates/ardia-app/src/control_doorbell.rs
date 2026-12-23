use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::Duration;

use parking_lot::Mutex;

use crate::control_approvals::StoredApproval;
use crate::control_peer::{ControlPeer, HALF_HOUR_SECONDS, PeerToken, Policy};
use crate::coordinator::AppCoordinator;

mod coordinator;
use crate::platform::doorbell_prompt as prompt;
mod queue;
mod refusal;
mod transport;
#[cfg(unix)]
mod unix;

pub use prompt::{dismiss, present};
use queue::SHOWN_NAME_LIMIT;
pub use queue::{PromptQueue, PromptResult, PromptStep, Question, prompt_text};
pub use refusal::{Refused, refusal, refusal_line};
pub use transport::PeerSource;
use transport::{IpcTransport, PeerHandle, SystemPeers};
#[cfg(unix)]
pub use transport::{peer_hung_up, peer_left};

pub const ASK_SECONDS: f64 = 60.0;
pub const MAX_WAITING: usize = 8;
pub const QUIET_AFTER_REFUSAL: f64 = 30.0;
pub const REFUSED_TOOL_SECONDS: f64 = 60.0;
pub const TICK: Duration = Duration::from_secs(1);
pub const APPROVALS_RECHECK: Duration = Duration::from_secs(15);
pub const TITLE: &str = "A program wants to control Ardia";
pub const WHAT_IT_CAN_DO: &str = "It could open, read and change your tabs and pages, with your logins, as the ardia command can.";
pub const ONLY_ONCE: &str =
    "Ardia can't recognize this program next time, so it can only be allowed once.";
pub const REMEMBER_CHOICES: &[(&str, Outcome)] = &[
    ("Allow Once", Outcome::Once),
    ("Allow for 30 Minutes", Outcome::HalfHour),
    ("Always Allow", Outcome::Always),
    ("Don't Allow", Outcome::Deny),
];
pub const ONCE_CHOICES: &[(&str, Outcome)] = &[
    ("Allow Once", Outcome::Once),
    ("Don't Allow", Outcome::Deny),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Once,
    HalfHour,
    Always,
    Deny,
    Unshown,
    Timeout,
    Left,
    Stopped,
    Full,
    Quiet,
    Replaced,
    Busy,
    Unanswered { why: Unanswered, seconds_left: u32 },
    ToolPaused { seconds_left: u32 },
    Unsaved,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unanswered {
    Timeout,
    Replaced,
    Busy,
    WindowClosed,
}

impl Unanswered {
    pub const fn paused(self) -> Outcome {
        Outcome::Unanswered {
            why: self,
            seconds_left: QUIET_AFTER_REFUSAL as u32,
        }
    }
}

pub fn doorbell_outcome_field(outcome: Outcome) -> Option<&'static str> {
    Some(match outcome {
        Outcome::Once => "cli_socket_doorbell_once",
        Outcome::HalfHour => "cli_socket_doorbell_half_hour",
        Outcome::Always => "cli_socket_doorbell_always",
        Outcome::Deny => "cli_socket_doorbell_deny",
        Outcome::Unshown => "cli_socket_doorbell_unshown",
        Outcome::Timeout => "cli_socket_doorbell_timeout",
        Outcome::Left => "cli_socket_doorbell_left",
        Outcome::Stopped => "cli_socket_doorbell_stopped",
        Outcome::Unsaved => "cli_socket_doorbell_unsaved",
        Outcome::Full
        | Outcome::Quiet
        | Outcome::Replaced
        | Outcome::Busy
        | Outcome::Unanswered { .. }
        | Outcome::ToolPaused { .. }
        | Outcome::Off => return None,
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grant {
    pub key: Option<String>,
    pub until: Option<f64>,
    pub instance: bool,
    pub launch_only: bool,
}

#[derive(Clone, Debug)]
struct Ask {
    id: u64,
    key: Option<String>,
    process: String,
    peer: ControlPeer,
    token: PeerToken,
    deadline: f64,
    connections: BTreeSet<u64>,
    asked_under: crate::counted::Carried,
}

fn pause_name(key: Option<&str>, process: &str) -> String {
    key.map_or_else(|| format!("process:{process}"), str::to_owned)
}

fn tool_of(key: Option<&str>, peer: &ControlPeer) -> Option<String> {
    let path = peer.path.as_deref().filter(|_| key.is_none())?;
    Some(format!("tool:{}:{path}", peer.name()))
}

impl Ask {
    fn pause_name(&self) -> String {
        pause_name(self.key.as_deref(), &self.process)
    }

    fn tool(&self) -> Option<String> {
        tool_of(self.key.as_deref(), &self.peer)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    pub ask: u64,
    pub outcome: Outcome,
    pub admit: bool,
    pub grant: Grant,
    pub connections: Vec<u64>,
    pub(crate) counted_under: crate::counted::Carried,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ring {
    Refused(Outcome),
    Joined(u64),
    Asked(Question),
}

#[derive(Debug, Default)]
pub struct Doorbell {
    asks: BTreeMap<u64, Ask>,
    waiting: HashMap<u64, u64>,
    quiet: HashMap<String, (f64, Outcome)>,
    replaced: HashSet<String>,
    refused_tools: HashMap<String, (f64, String)>,
    next: u64,
}

impl Doorbell {
    pub fn ring(
        &mut self,
        connection: u64,
        peer: &ControlPeer,
        key: Option<String>,
        token: PeerToken,
        now: f64,
    ) -> Ring {
        self.quiet.retain(|_, (until, _)| *until > now);
        self.refused_tools
            .retain(|_, (at, _)| now - *at < REFUSED_TOOL_SECONDS);
        let process = token.process();
        let paused = self
            .quiet
            .get(&pause_name(key.as_deref(), &process))
            .or_else(|| self.quiet.get(&tool_of(key.as_deref(), peer)?));
        if let Some(&(until, ended)) = paused {
            return Ring::Refused(still_paused(ended, seconds_until(until, now)));
        }
        if self.waiting.len() >= MAX_WAITING {
            return Ring::Refused(Outcome::Full);
        }
        if let Some(shared) = self
            .asks
            .values_mut()
            .find(|a| a.process == process && a.key == key && &a.peer == peer)
        {
            shared.connections.insert(connection);
            self.waiting.insert(connection, shared.id);
            return Ring::Joined(shared.id);
        }
        self.next += 1;
        let ask = Ask {
            id: self.next,
            key,
            process,
            peer: peer.clone(),
            token,
            deadline: now + ASK_SECONDS,
            connections: BTreeSet::from([connection]),
            asked_under: crate::counted::carried(),
        };
        let question = Question::of(&ask);
        self.waiting.insert(connection, ask.id);
        self.asks.insert(ask.id, ask);
        Ring::Asked(question)
    }

    pub fn leave(&mut self, connection: u64) {
        if let Some(id) = self.waiting.remove(&connection)
            && let Some(ask) = self.asks.get_mut(&id)
        {
            ask.connections.remove(&connection);
        }
    }

    pub fn waiting_count(&self) -> usize {
        self.waiting.len()
    }

    pub fn open_asks(&self) -> Vec<u64> {
        self.asks.keys().copied().collect()
    }

    pub fn answer(
        &mut self,
        id: u64,
        outcome: Outcome,
        now: f64,
        alive: impl Fn(&PeerToken) -> bool,
        save: impl FnOnce(StoredApproval) -> bool,
    ) -> (bool, Vec<Ended>) {
        let mut out = Vec::new();
        let answerable = matches!(
            outcome,
            Outcome::Once
                | Outcome::HalfHour
                | Outcome::Always
                | Outcome::Deny
                | Outcome::Unshown
                | Outcome::Replaced
                | Outcome::Busy
                | Outcome::Unanswered { .. }
        );
        let Some(ask) = self.asks.get(&id).cloned().filter(|_| answerable) else {
            return (false, out);
        };
        if ask.connections.is_empty() || !alive(&ask.token) {
            out.extend(self.end(id, Outcome::Left, false, Grant::default()));
            return (false, out);
        }
        if ask.deadline <= now {
            out.extend(self.end(id, Outcome::Timeout, false, Grant::default()));
            self.pause(ask.pause_name(), Outcome::Timeout, now, &mut out);
            return (false, out);
        }
        match outcome {
            Outcome::Deny => {
                out.extend(self.end(id, Outcome::Deny, false, Grant::default()));
                self.pause(ask.pause_name(), Outcome::Deny, now, &mut out);
                self.note_refused_tool(&ask, now, &mut out);
                return (true, out);
            }
            Outcome::Unshown => {
                out.extend(self.end(id, Outcome::Unshown, false, Grant::default()));
                return (true, out);
            }
            Outcome::Replaced | Outcome::Busy => {
                if self.replaced.insert(ask.pause_name()) {
                    out.extend(self.end(id, outcome, false, Grant::default()));
                } else {
                    let why = if outcome == Outcome::Busy {
                        Unanswered::Busy
                    } else {
                        Unanswered::Replaced
                    };
                    self.pause(ask.pause_name(), why.paused(), now, &mut out);
                }
                return (true, out);
            }
            Outcome::Unanswered { .. } => {
                self.pause(ask.pause_name(), outcome, now, &mut out);
                return (true, out);
            }
            Outcome::Once => {
                if let Some(tool) = ask.tool() {
                    self.refused_tools.remove(&tool);
                }
                out.extend(self.end(id, Outcome::Once, true, Grant::default()));
                return (true, out);
            }
            _ => {}
        }
        let until = (outcome == Outcome::HalfHour).then_some(now + HALF_HOUR_SECONDS);
        let saved = ask
            .key
            .as_deref()
            .filter(|key| save(ask.peer.approval(key, now, until)));
        let Some(key) = saved else {
            out.extend(self.end(id, Outcome::Unsaved, true, Grant::default()));
            return (true, out);
        };
        let grant = Grant {
            key: Some(key.to_owned()),
            until,
            ..Grant::default()
        };
        out.extend(self.end(id, outcome, true, grant.clone()));
        let others: Vec<u64> = self
            .asks
            .values()
            .filter(|a| a.key.as_deref() == Some(key))
            .map(|a| a.id)
            .collect();
        for other in others {
            let live = self
                .asks
                .get(&other)
                .is_some_and(|a| a.deadline > now && !a.connections.is_empty() && alive(&a.token));
            if live {
                out.extend(self.end(other, outcome, true, grant.clone()));
            } else if self.asks.get(&other).is_some_and(|a| a.deadline <= now) {
                out.extend(self.end(other, Outcome::Timeout, false, Grant::default()));
            } else {
                out.extend(self.end(other, Outcome::Left, false, Grant::default()));
            }
        }
        (true, out)
    }

    pub fn approval_for(
        &self,
        id: u64,
        outcome: Outcome,
        now: f64,
        alive: impl Fn(&PeerToken) -> bool,
    ) -> Option<StoredApproval> {
        if !matches!(outcome, Outcome::HalfHour | Outcome::Always) {
            return None;
        }
        let ask = self
            .asks
            .get(&id)
            .filter(|a| a.deadline > now && !a.connections.is_empty() && alive(&a.token))?;
        let key = ask.key.as_deref()?;
        let until = (outcome == Outcome::HalfHour).then_some(now + HALF_HOUR_SECONDS);
        Some(ask.peer.approval(key, now, until))
    }

    pub fn check(&mut self, now: f64, alive: impl Fn(&PeerToken) -> bool) -> Vec<Ended> {
        let mut out = Vec::new();
        let asks: Vec<Ask> = self.asks.values().cloned().collect();
        for ask in asks {
            if !self.asks.contains_key(&ask.id) {
                continue;
            }
            if ask.connections.is_empty() || !alive(&ask.token) {
                out.extend(self.end(ask.id, Outcome::Left, false, Grant::default()));
            } else if ask.deadline <= now {
                out.extend(self.end(ask.id, Outcome::Timeout, false, Grant::default()));
                self.pause(ask.pause_name(), Outcome::Timeout, now, &mut out);
            }
        }
        out
    }

    pub fn stop(&mut self) -> Vec<Ended> {
        #[expect(
            clippy::needless_collect,
            reason = "the ids are copied so self.end can mutate the asks"
        )]
        let ids: Vec<u64> = self.asks.keys().copied().collect();
        let out = ids
            .into_iter()
            .filter_map(|id| self.end(id, Outcome::Stopped, false, Grant::default()))
            .collect();
        self.waiting.clear();
        self.quiet.clear();
        self.replaced.clear();
        self.refused_tools.clear();
        out
    }

    fn note_refused_tool(&mut self, ask: &Ask, now: f64, out: &mut Vec<Ended>) {
        let Some(tool) = ask.tool() else {
            return;
        };
        let refused_another = self
            .refused_tools
            .remove(&tool)
            .is_some_and(|(at, process)| process != ask.process && now - at < REFUSED_TOOL_SECONDS);
        if refused_another {
            let seconds_left = QUIET_AFTER_REFUSAL as u32;
            self.pause(tool, Outcome::ToolPaused { seconds_left }, now, out);
        } else {
            self.refused_tools.insert(tool, (now, ask.process.clone()));
        }
    }

    fn pause(&mut self, name: String, outcome: Outcome, now: f64, out: &mut Vec<Ended>) {
        let same: Vec<u64> = self
            .asks
            .values()
            .filter(|a| a.pause_name() == name || a.tool().as_ref() == Some(&name))
            .map(|a| a.id)
            .collect();
        self.quiet
            .insert(name, (now + QUIET_AFTER_REFUSAL, outcome));
        for id in same {
            out.extend(self.end(id, outcome, false, Grant::default()));
        }
    }

    fn end(&mut self, id: u64, outcome: Outcome, admit: bool, grant: Grant) -> Option<Ended> {
        let ask = self.asks.remove(&id)?;
        if !matches!(
            outcome,
            Outcome::Replaced | Outcome::Busy | Outcome::Left | Outcome::Unshown
        ) {
            self.replaced.remove(&ask.pause_name());
        }
        let counted_under = if ends_by_itself(outcome) {
            ask.asked_under.clone()
        } else {
            crate::counted::carried()
        };
        let connections: Vec<u64> = ask
            .connections
            .into_iter()
            .filter(|c| self.waiting.remove(c).is_some())
            .collect();
        Some(Ended {
            ask: id,
            outcome,
            admit,
            grant,
            connections,
            counted_under,
        })
    }
}

fn seconds_until(until: f64, now: f64) -> u32 {
    (until - now).min(QUIET_AFTER_REFUSAL).ceil() as u32
}

fn still_paused(ended: Outcome, seconds_left: u32) -> Outcome {
    match ended {
        Outcome::Timeout => Outcome::Unanswered {
            why: Unanswered::Timeout,
            seconds_left,
        },
        Outcome::Unanswered { why, .. } => Outcome::Unanswered { why, seconds_left },
        Outcome::ToolPaused { .. } => Outcome::ToolPaused { seconds_left },
        _ => Outcome::Quiet,
    }
}

fn ends_by_itself(outcome: Outcome) -> bool {
    matches!(
        outcome,
        Outcome::Timeout
            | Outcome::Left
            | Outcome::Unshown
            | Outcome::Replaced
            | Outcome::Busy
            | Outcome::Unanswered { .. }
    )
}

pub enum Admission {
    Open(Grant),
    Refused(Outcome),
}

#[derive(Default)]
struct GateState {
    doorbell: Doorbell,
    senders: HashMap<u64, std::sync::mpsc::SyncSender<Admission>>,
    waiting_peers: HashMap<u64, PeerHandle>,
    live: HashMap<u64, LiveConnection>,
    prompts: PromptQueue,
}

impl GateState {
    fn retire_key(&mut self, key: &str, revoking: &mut Vec<String>) {
        for (&conn, live) in &mut self.live {
            if !live.grant.instance && live.grant.key.as_deref() == Some(key) {
                live.retire();
                if std::mem::take(&mut live.issued_token) {
                    revoking.push(token_grant_for_connection(conn));
                }
            }
        }
    }
}

struct LiveConnection {
    grant: Grant,
    issued_token: bool,
    retired: bool,
    peer: Option<PeerHandle>,
}

impl LiveConnection {
    fn new(grant: Grant, peer: PeerHandle) -> Self {
        Self {
            grant,
            peer: Some(peer),
            issued_token: false,
            retired: false,
        }
    }

    fn remote(grant: Grant) -> Self {
        Self {
            grant,
            peer: None,
            issued_token: false,
            retired: false,
        }
    }

    fn retire(&mut self) {
        self.retired = true;
        if let Some(peer) = &self.peer {
            peer.hang_up();
        }
    }
}

pub struct ControlGate {
    policy: Mutex<Option<Arc<Policy>>>,
    peers: Mutex<Arc<dyn PeerSource>>,
    state: Mutex<GateState>,
    recheck_armed: AtomicBool,
    served_programs: AtomicBool,
    approvals_seen_ms: AtomicU64,
    approvals_changing: Mutex<()>,
}

impl Default for ControlGate {
    fn default() -> Self {
        Self {
            policy: Mutex::new(None),
            peers: Mutex::new(Arc::new(SystemPeers)),
            state: Mutex::new(GateState::default()),
            recheck_armed: AtomicBool::new(false),
            served_programs: AtomicBool::new(false),
            approvals_seen_ms: AtomicU64::new(0),
            approvals_changing: Mutex::new(()),
        }
    }
}

impl std::fmt::Debug for ControlGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlGate").finish_non_exhaustive()
    }
}

pub(crate) fn now_seconds() -> f64 {
    ardia_state::store::now_ms() as f64 / 1000.0
}

fn approval_untils(approvals: &serde_json::Value) -> impl Iterator<Item = Option<f64>> + '_ {
    approvals
        .get("approvals")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .map(|a| a.get("until").and_then(serde_json::Value::as_f64))
}

#[derive(Clone, Debug, PartialEq)]
pub enum TokenScope {
    Server,
    Grant { id: String, until: Option<f64> },
}

pub fn token_grant_for_connection(connection: u64) -> String {
    format!("c{connection}")
}

pub fn token_scope(
    instance: bool,
    _key: Option<&str>,
    until: Option<f64>,
    connection: u64,
) -> TokenScope {
    if instance {
        TokenScope::Server
    } else {
        TokenScope::Grant {
            id: token_grant_for_connection(connection),
            until,
        }
    }
}

pub fn timed_approvals(approvals: &serde_json::Value) -> bool {
    approval_untils(approvals).any(|until| until.is_some())
}

pub fn expired_approvals(approvals: &serde_json::Value, now_ms: f64) -> bool {
    approval_untils(approvals).any(|until| until.is_some_and(|until| until <= now_ms))
}

pub fn shown_window_unavailable(background: bool, policy: &Policy) -> bool {
    background && !policy.shown_in_background
}

#[cfg(test)]
pub(crate) mod tests;
