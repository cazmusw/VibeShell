use std::{
    io,
    sync::{Arc, Mutex, atomic::Ordering, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

mod codec;
mod model;
mod plan;
mod pulse;

pub use codec::parse_snapshot;
pub use model::{AudioCard, AudioChoice, AudioState, Device, Playback};
use model::{NORMAL_VOLUME, StereoOrder};
use plan::valid_action;
use pulse::Pulse;

pub use mosaic_ipc::{SERVICES_BUS as BUS, SERVICES_PATH as PATH};

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.mosaic.Error1")]
pub enum AudioError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Unavailable(String),
    InvalidArgument(String),
    Conflict(String),
    Timeout(String),
    Failed(String),
}

type ResultReply = mpsc::SyncSender<Result<(), AudioError>>;
enum Message {
    Event,
    Action {
        revision: u64,
        action: String,
        device: String,
        value: u32,
        deadline: Instant,
        reply: ResultReply,
    },
}

#[derive(Clone)]
pub struct AudioService {
    state: Arc<Mutex<AudioState>>,
    tx: async_channel::Sender<Message>,
}

impl AudioService {
    pub fn new(epoch: u64) -> (Self, impl FnOnce(zbus::blocking::Connection) -> Runtime) {
        let state = Arc::new(Mutex::new(AudioState {
            revision: epoch,
            ..AudioState::default()
        }));
        let (tx, rx) = async_channel::bounded(8);
        let service = Self {
            state: state.clone(),
            tx: tx.clone(),
        };
        let start = move |connection| {
            let worker_tx = tx.clone();
            let worker = thread::spawn(move || run(&connection, &state, &worker_tx, &rx));
            Runtime {
                tx,
                worker: Some(worker),
            }
        };
        (service, start)
    }

    pub fn snapshot(&self) -> String {
        toml::to_string(&*self.state.lock().unwrap()).unwrap_or_default()
    }

    pub fn apply(
        &self,
        revision: u64,
        action: &str,
        device: &str,
        value: u32,
    ) -> Result<(), AudioError> {
        if !valid_action(action, device, value) {
            return Err(AudioError::InvalidArgument("invalid audio action".into()));
        }
        if !self.state.lock().unwrap().available {
            return Err(AudioError::Unavailable(
                "audio server is unavailable".into(),
            ));
        }
        let (reply, result) = mpsc::sync_channel(1);
        let timeout = Duration::from_secs(4);
        self.tx
            .try_send(Message::Action {
                revision,
                action: action.into(),
                device: device.into(),
                value,
                deadline: Instant::now() + Duration::from_millis(3300),
                reply,
            })
            .map_err(|_| AudioError::Failed("audio queue unavailable or full".into()))?;
        result
            .recv_timeout(timeout)
            .map_err(|_| AudioError::Timeout("audio deadline exceeded".into()))?
    }
}

pub struct Runtime {
    tx: async_channel::Sender<Message>,
    worker: Option<JoinHandle<()>>,
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.tx.close();
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

fn publish(
    connection: &zbus::blocking::Connection,
    state: &Mutex<AudioState>,
    mut next: AudioState,
) {
    let mut current = state.lock().unwrap();
    next.revision = current.revision;
    if next == *current {
        return;
    }
    next.revision += 1;
    *current = next;
    drop(current);
    let _ = connection.emit_signal(None::<&str>, PATH, BUS, "AudioChanged", &());
}

fn run(
    connection: &zbus::blocking::Connection,
    state: &Mutex<AudioState>,
    tx: &async_channel::Sender<Message>,
    rx: &async_channel::Receiver<Message>,
) {
    let Some(pulse) = Pulse::new() else { return };
    let mut delay = 1;
    let refresh_deadline = || Instant::now() + Duration::from_secs(3);
    while !rx.is_closed() {
        if let Ok(subscriber) = pulse.subscribe(tx.clone())
            && let Ok(snapshot) = pulse.snapshot(refresh_deadline())
        {
            publish(connection, state, snapshot);
            delay = 1;
            while !rx.is_closed() && !subscriber.flags.dead.load(Ordering::Acquire) {
                if subscriber.flags.dirty.swap(false, Ordering::AcqRel) {
                    thread::sleep(Duration::from_millis(65));
                    // One refresh for all events received during the debounce.
                    subscriber.flags.dirty.store(false, Ordering::Release);
                    match pulse.snapshot(refresh_deadline()) {
                        Ok(snapshot) => publish(connection, state, snapshot),
                        Err(_) => break,
                    }
                }
                match rx.recv_blocking() {
                    Ok(Message::Event) => (),
                    Ok(Message::Action {
                        revision,
                        action,
                        device,
                        value,
                        deadline,
                        reply,
                    }) => {
                        let result = match pulse.snapshot(deadline) {
                            Ok(snapshot) => {
                                publish(connection, state, snapshot);
                                let current = state.lock().unwrap().clone();
                                let result = pulse
                                    .apply(&current, revision, &action, &device, value, deadline);
                                if result.is_ok() {
                                    if let Ok(snapshot) = pulse.snapshot(deadline) {
                                        publish(connection, state, snapshot);
                                    } else {
                                        subscriber.flags.dirty.store(true, Ordering::Release);
                                    }
                                }
                                result
                            }
                            Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                                Err(AudioError::Timeout("audio state query timed out".into()))
                            }
                            Err(_) => {
                                publish(connection, state, AudioState::default());
                                Err(AudioError::Unavailable("audio state unavailable".into()))
                            }
                        };
                        let _ = reply.send(result);
                    }
                    Err(_) => break,
                }
            }
        }
        publish(connection, state, AudioState::default());
        if !rx.is_closed() {
            thread::park_timeout(Duration::from_secs(delay));
            delay = (delay * 2).min(30);
        }
    }
}
