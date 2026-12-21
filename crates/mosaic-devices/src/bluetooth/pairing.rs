mod procedure;

mod agent;

use agent::AgentError;

use super::{DEVICE, Service};
use mosaic_ipc::ApiError;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use zbus::{message::Header, zvariant::ObjectPath};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Confirm,
    Pin,
    Passkey,
    Display,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Confirm => "confirm",
            Self::Pin => "pin",
            Self::Passkey => "passkey",
            Self::Display => "display",
        }
    }

    fn accepts(self, text: &str) -> bool {
        match self {
            Self::Confirm => text.is_empty(),
            Self::Pin => {
                (1..=16).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric())
            }
            Self::Passkey => {
                (1..=6).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit())
            }
            Self::Display => false,
        }
    }
}

struct Prompt {
    id: u64,
    kind: Kind,
    code: String,
    answer: Option<async_channel::Sender<Option<String>>>,
}

#[derive(Default)]
struct AgentState {
    next_prompt: u64,
    prompt: Option<Prompt>,
}

pub(super) struct Attempt {
    token: u64,
    requester: String,
    daemon: String,
    target: String,
    state: Mutex<AgentState>,
    cancel: async_channel::Sender<()>,
    active: AtomicBool,
}

impl Attempt {
    fn issued_by(&self, header: &Header<'_>) -> bool {
        header
            .sender()
            .is_some_and(|name| name.as_str() == self.daemon)
    }

    fn verify(&self, header: &Header<'_>, device: &ObjectPath<'_>) -> Result<(), AgentError> {
        if self.issued_by(header)
            && device.as_str() == self.target
            && self.active.load(Ordering::Acquire)
            && !self.cancel.is_closed()
        {
            Ok(())
        } else {
            Err(AgentError::Rejected("unexpected pairing request".into()))
        }
    }

    fn clear_prompt(&self) {
        self.state.lock().unwrap().prompt.take();
    }

    fn new_prompt(
        &self,
        kind: Kind,
        code: String,
        answer: Option<async_channel::Sender<Option<String>>>,
    ) -> Result<(), AgentError> {
        let mut state = self.state.lock().unwrap();
        if self.cancel.is_closed() {
            return Err(AgentError::Canceled("pairing was cancelled".into()));
        }
        if let Some(prompt) = state.prompt.as_ref() {
            if prompt.answer.is_some() {
                return Err(AgentError::Rejected("another prompt is pending".into()));
            }
            if prompt.kind == kind && prompt.code == code {
                return Ok(());
            }
        }
        state.next_prompt += 1;
        state.prompt = Some(Prompt {
            id: state.next_prompt,
            kind,
            code,
            answer,
        });
        Ok(())
    }
}

impl Service {

    fn pairing_for(&self, requester: &str, token: u64) -> Option<Arc<Attempt>> {
        self.pairing
            .lock()
            .unwrap()
            .as_ref()
            .filter(|attempt| {
                attempt.token == token
                    && attempt.requester == requester
                    && !attempt.cancel.is_closed()
            })
            .cloned()
    }

    pub fn pairing_prompt(&self, requester: &str, token: u64) -> (u64, String, String) {
        self.pairing_for(requester, token)
            .and_then(|attempt| {
                let state = attempt.state.lock().unwrap();
                state
                    .prompt
                    .as_ref()
                    .map(|prompt| (prompt.id, prompt.kind.name().into(), prompt.code.clone()))
            })
            .unwrap_or_default()
    }

    pub fn respond_pairing(
        &self,
        requester: &str,
        token: u64,
        id: u64,
        accept: bool,
        text: &str,
    ) -> Result<(), ApiError> {
        let attempt = self
            .pairing_for(requester, token)
            .ok_or_else(prompt_changed)?;
        let mut state = attempt.state.lock().unwrap();
        if attempt.cancel.is_closed() {
            return Err(prompt_changed());
        }
        let prompt = state
            .prompt
            .as_ref()
            .filter(|prompt| prompt.id == id && prompt.answer.is_some())
            .ok_or_else(prompt_changed)?;
        if accept && !prompt.kind.accepts(text) {
            return Err(ApiError::InvalidArgument(
                "invalid Bluetooth pairing input".into(),
            ));
        }
        let prompt = state.prompt.take().unwrap();
        prompt
            .answer
            .unwrap()
            .try_send(accept.then(|| text.to_owned()))
            .map_err(|_| prompt_changed())
    }

    pub fn cancel_pairing(&self, requester: &str, token: u64) {
        if let Some(attempt) = self.pairing_for(requester, token) {
            attempt.cancel.close();
            attempt.clear_prompt();
        }
    }
}

fn prompt_changed() -> ApiError {
    ApiError::Conflict("Bluetooth pairing prompt changed".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_agent_requires_explicit_opt_in() {
        assert!(!Service::default().pairing_enabled);
        assert!(Service::with_pairing(true).pairing_enabled);
    }

    #[test]
    fn pairing_input_matches_bluez_constraints() {
        assert!(Kind::Pin.accepts("0123Ab"));
        assert!(!Kind::Pin.accepts(""));
        assert!(!Kind::Pin.accepts("a b"));
        assert!(!Kind::Pin.accepts("12345678901234567"));
        assert!(Kind::Passkey.accepts("000042"));
        assert!(!Kind::Passkey.accepts("1000000"));
        assert!(!Kind::Passkey.accepts("+42"));
        assert!(!Kind::Confirm.accepts("unexpected"));
        assert!(!Kind::Display.accepts(""));
    }
}
