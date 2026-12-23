use super::transport::{IpcTransport, PeerHandle};
use super::{Outcome, QUIET_AFTER_REFUSAL, SHOWN_NAME_LIMIT, Unanswered, prompt_text};
use crate::control_peer::ControlPeer;

fn wait_of(seconds_left: u32) -> String {
    let unit = if seconds_left == 1 {
        "second"
    } else {
        "seconds"
    };
    format!("{seconds_left} {unit}")
}

fn tool_paused(tool: &str, seconds_left: u32) -> String {
    let wait = wait_of(seconds_left);
    format!(
        "You chose Don't Allow for another program run by {tool}. Ardia can ask again in {wait}."
    )
}

fn unanswered(why: Unanswered, seconds_left: u32) -> String {
    let wait = wait_of(seconds_left);
    match why {
        Unanswered::Timeout => format!(
            "Ardia asked whether this program may control it, and nobody answered in time. Try again in {wait}, and Ardia will ask again."
        ),
        Unanswered::Replaced => format!(
            "Ardia's question about this program closed before anyone answered. Try again in {wait}, and Ardia will ask again."
        ),
        Unanswered::Busy => format!(
            "Ardia is asking something else right now. Try again in {wait}, and Ardia will ask about this program."
        ),
        Unanswered::WindowClosed => {
            format!("Ardia's window closed before anyone answered. Ardia can ask again in {wait}.")
        }
    }
}

pub fn refusal(outcome: Outcome) -> String {
    match outcome {
        Outcome::Timeout => return unanswered(Unanswered::Timeout, QUIET_AFTER_REFUSAL as u32),
        Outcome::Unanswered { why, seconds_left } => return unanswered(why, seconds_left),
        Outcome::ToolPaused { seconds_left } => return tool_paused("the same tool", seconds_left),
        Outcome::Busy => {
            "Ardia is asking something else right now. Try again, and Ardia will ask about this program."
        }
        Outcome::Replaced => {
            "Ardia's question about this program closed before anyone answered. Try again, and Ardia will ask again."
        }
        Outcome::Deny | Outcome::Quiet => {
            "You chose Don't Allow when Ardia asked whether this program may control it."
        }
        Outcome::Unshown => {
            "Ardia has to ask before this program may control it, and nobody can see the question (no Ardia window is on screen, or Ardia runs in the background)."
        }
        Outcome::Full => {
            "Too many programs are connected to Ardia or waiting to be let in. Try again in a minute."
        }
        Outcome::Stopped => "Control was turned off before anyone answered.",
        _ => "Ardia didn't let this program control it.",
    }
    .to_owned()
}

pub fn refusal_line(outcome: Outcome) -> serde_json::Value {
    line_saying(outcome, &refusal(outcome))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Refused {
    pub outcome: Outcome,
    pub program: String,
}

impl From<Outcome> for Refused {
    fn from(outcome: Outcome) -> Self {
        Self {
            outcome,
            program: String::new(),
        }
    }
}

impl Refused {
    pub fn hearing(outcome: Outcome, peer: &ControlPeer) -> Self {
        Self {
            outcome,
            program: prompt_text(&peer.name(), SHOWN_NAME_LIMIT),
        }
    }

    pub fn line(&self) -> serde_json::Value {
        match self.outcome {
            Outcome::ToolPaused { seconds_left } => {
                line_saying(self.outcome, &tool_paused(&self.program, seconds_left))
            }
            outcome => refusal_line(outcome),
        }
    }
}

fn line_saying(outcome: Outcome, message: &str) -> serde_json::Value {
    if outcome == Outcome::Off {
        return serde_json::json!({ "id": null, "error": { "code": "failed", "message": crate::control_protocol::CONTROL_OFF } });
    }
    let code = if outcome == Outcome::Full {
        PeerHandle::FULL_CODE
    } else {
        "refused"
    };
    serde_json::json!({ "id": null, "error": { "code": code, "message": message } })
}
