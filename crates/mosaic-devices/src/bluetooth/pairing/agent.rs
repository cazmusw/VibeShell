use super::*;

pub(super) struct Agent(pub(super) Arc<Attempt>);
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
pub(super) enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
    Canceled(String),
}

impl Agent {
    async fn request(
        &self,
        header: &Header<'_>,
        device: &ObjectPath<'_>,
        kind: Kind,
        code: String,
    ) -> Result<String, AgentError> {
        self.0.verify(header, device)?;
        let (send, receive) = async_channel::bounded(1);
        self.0.new_prompt(kind, code, Some(send))?;
        match receive.recv().await {
            Ok(Some(text)) => Ok(text),
            Ok(None) => Err(AgentError::Rejected("user rejected pairing".into())),
            Err(_) => Err(AgentError::Canceled("pairing stopped".into())),
        }
    }

    fn display(
        &self,
        header: &Header<'_>,
        device: &ObjectPath<'_>,
        code: String,
    ) -> Result<(), AgentError> {
        self.0.verify(header, device)?;
        self.0.new_prompt(Kind::Display, code, None)
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    async fn request_confirmation(
        &self,
        device: ObjectPath<'_>,
        passkey: u32,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        if passkey > 999_999 {
            return Err(AgentError::Rejected("invalid passkey".into()));
        }
        self.request(&header, &device, Kind::Confirm, format!("{passkey:06}"))
            .await
            .map(|_| ())
    }

    fn request_authorization(&self, _device: ObjectPath<'_>) -> Result<(), AgentError> {
        Err(AgentError::Rejected(
            "incoming pairing is outside this agent's scope".into(),
        ))
    }

    async fn request_pin_code(
        &self,
        device: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<String, AgentError> {
        self.request(&header, &device, Kind::Pin, String::new())
            .await
    }

    async fn request_passkey(
        &self,
        device: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<u32, AgentError> {
        self.request(&header, &device, Kind::Passkey, String::new())
            .await?
            .parse()
            .map_err(|_| AgentError::Rejected("invalid passkey".into()))
    }

    fn display_pin_code(
        &self,
        device: ObjectPath<'_>,
        pincode: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        if pincode.len() != 6 || !pincode.bytes().all(|b| b.is_ascii_digit()) {
            return Err(AgentError::Rejected("invalid display PIN".into()));
        }
        self.display(&header, &device, pincode.into())
    }

    fn display_passkey(
        &self,
        device: ObjectPath<'_>,
        passkey: u32,
        _entered: u16,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        if passkey > 999_999 {
            return Err(AgentError::Rejected("invalid passkey".into()));
        }
        self.display(&header, &device, format!("{passkey:06}"))
    }

    fn authorize_service(&self, _device: ObjectPath<'_>, _uuid: &str) -> Result<(), AgentError> {
        Err(AgentError::Rejected(
            "this agent is scoped to explicit pairing".into(),
        ))
    }

    fn release(&self, #[zbus(header)] header: Header<'_>) {
        if self.0.issued_by(&header) {
            self.0.clear_prompt();
        }
    }

    fn cancel(&self, #[zbus(header)] header: Header<'_>) {
        if self.0.issued_by(&header) {
            self.0.clear_prompt();
        }
    }
}
