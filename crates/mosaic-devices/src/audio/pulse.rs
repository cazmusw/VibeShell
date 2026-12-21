use super::{AudioError, AudioState, Message, parse_snapshot, plan::plan_action};
use std::{
    io::{self, BufRead, BufReader, Read},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const COMMAND_LIMIT: Duration = Duration::from_millis(700);

pub(super) struct Pulse {
    program: &'static str,
    server: String,
}
impl Pulse {
    pub(super) fn new() -> Option<Self> {
        let server = std::env::var("PULSE_SERVER")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("XDG_RUNTIME_DIR")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .map(|path| format!("unix:{path}/pulse/native"))
            })?;
        Some(Self {
            program: option_env!("MOSAIC_PACTL").unwrap_or("pactl"),
            server,
        })
    }

    fn execute(&self, args: &[&str], deadline: Instant) -> io::Result<String> {
        let limit = deadline
            .saturating_duration_since(Instant::now())
            .min(COMMAND_LIMIT);
        if limit.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut command = vec!["--server", &self.server, "--format=json"];
        command.extend_from_slice(args);
        mosaic_platform::process::capture_command(
            Command::new(self.program).args(command).env("LC_ALL", "C"),
            limit,
        )
    }

    pub(super) fn snapshot(&self, deadline: Instant) -> io::Result<AudioState> {
        parse_snapshot(
            &self.execute(&["info"], deadline)?,
            &self.execute(&["list", "sinks"], deadline)?,
            &self.execute(&["list", "sources"], deadline)?,
            &self.execute(&["list", "sink-inputs"], deadline)?,
            &self
                .execute(&["list", "cards"], deadline)
                .unwrap_or_default(),
        )
        .map_err(io::Error::other)
    }

    pub(super) fn apply(
        &self,
        state: &AudioState,
        revision: u64,
        action: &str,
        name: &str,
        value: u32,
        deadline: Instant,
    ) -> Result<(), AudioError> {
        let argv = plan_action(state, revision, action, name, value)?;
        let argv: Vec<_> = argv.iter().map(String::as_str).collect();
        self.execute(&argv, deadline).map(|_| ()).map_err(|error| {
            if error.kind() == io::ErrorKind::TimedOut {
                AudioError::Timeout("audio command timed out".into())
            } else {
                AudioError::Failed("audio server rejected the operation".into())
            }
        })
    }

    pub(super) fn subscribe(&self, tx: async_channel::Sender<Message>) -> io::Result<Subscriber> {
        let mut child = Command::new(option_env!("MOSAIC_SETPRIV").unwrap_or("setpriv"))
            .args([
                "--pdeathsig",
                "TERM",
                "--",
                self.program,
                "--server",
                &self.server,
                "subscribe",
            ])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().unwrap();
        let flags = Arc::new(Flags::default());
        let signal = flags.clone();
        let reader = thread::spawn(move || {
            let mut stream = BufReader::new(stdout);
            let mut line = Vec::with_capacity(160);
            loop {
                line.clear();
                match (&mut stream).take(512).read_until(b'\n', &mut line) {
                    Ok(n) if n > 0 && line.ends_with(b"\n") => {
                        if [
                            &b" on sink "[..],
                            b" on source ",
                            b" on server ",
                            b" on sink-input ",
                            b" on card ",
                        ]
                        .iter()
                        .any(|event| line.windows(event.len()).any(|part| part == *event))
                            && !signal.dirty.swap(true, Ordering::AcqRel)
                        {
                            let _ = tx.try_send(Message::Event);
                        }
                    }
                    _ => break,
                }
            }
            signal.dead.store(true, Ordering::Release);
            let _ = tx.try_send(Message::Event);
        });
        Ok(Subscriber {
            child,
            flags,
            reader: Some(reader),
        })
    }
}

#[derive(Default)]
pub(super) struct Flags {
    pub(super) dirty: AtomicBool,
    pub(super) dead: AtomicBool,
}
pub(super) struct Subscriber {
    child: Child,
    pub(super) flags: Arc<Flags>,
    reader: Option<JoinHandle<()>>,
}
impl Drop for Subscriber {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}
