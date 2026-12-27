use crate::library::{AudioPacket, ClipDecoder};
use anyhow::{Context as _, Result, bail, ensure};
use libpulse_binding::{
    callbacks::ListResult,
    context::{Context, FlagSet as ContextFlags, State as ContextState, introspect::SourceInfo},
    def::BufferAttr,
    mainloop::standard::{IterateResult, Mainloop},
    sample::{Format, Spec},
    stream::{FlagSet, SeekMode, State, Stream},
};
use serde::Serialize;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, mpsc as async_mpsc, oneshot};

const SINK: &str = "jmicrofonator_sink";
const INPUT: &str = "jmicrofonator";
const TICK: Duration = Duration::from_millis(4);
const PULSE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Serialize)]
pub struct Microphone {
    id: String,
    label: String,
}

enum Command {
    Play(u64, PathBuf, f32, oneshot::Sender<Result<()>>),
    Stop(oneshot::Sender<Result<()>>),
    Mix(Option<String>, oneshot::Sender<Result<()>>),
    Sources(oneshot::Sender<Result<Vec<Microphone>>>),
    Shutdown(oneshot::Sender<()>),
}

#[derive(Clone)]
pub struct Audio {
    commands: mpsc::Sender<Command>,
    errors: Arc<Mutex<async_mpsc::UnboundedReceiver<(u64, String)>>>,
}

impl Audio {
    pub fn spawn() -> Result<Self> {
        let (commands, receiver) = mpsc::channel();
        let (errors, error_rx) = async_mpsc::unbounded_channel();
        thread::Builder::new()
            .name("jmicrofonator-audio".into())
            .spawn(move || worker(receiver, errors))?;
        Ok(Self {
            commands,
            errors: Arc::new(Mutex::new(error_rx)),
        })
    }

    async fn request<T>(
        &self,
        command: impl FnOnce(oneshot::Sender<Result<T>>) -> Command,
    ) -> Result<T> {
        let (tx, rx) = oneshot::channel();
        self.commands
            .send(command(tx))
            .context("Serviço de áudio encerrado")?;
        rx.await.context("Serviço de áudio encerrado")?
    }

    pub async fn play(&self, run: u64, path: PathBuf, volume: f32) -> Result<()> {
        self.request(|reply| Command::Play(run, path, volume, reply))
            .await
    }

    pub async fn stop(&self) -> Result<()> {
        self.request(Command::Stop).await
    }

    pub async fn set_microphone(&self, id: Option<String>) -> Result<()> {
        self.request(|reply| Command::Mix(id, reply)).await
    }

    pub async fn sources(&self) -> Result<Vec<Microphone>> {
        self.request(Command::Sources).await
    }

    pub async fn failure(&self) -> Option<(u64, String)> {
        self.errors.lock().await.recv().await
    }

    pub async fn shutdown(&self) {
        let (tx, rx) = oneshot::channel();
        if self.commands.send(Command::Shutdown(tx)).is_ok() {
            let _ = rx.await;
        }
    }
}

struct Pulse {
    context: Context,
    mainloop: Mainloop,
    modules: Vec<u32>,
    microphone: Option<(String, u32)>,
    active: Option<Loop>,
}

impl Pulse {
    fn connect() -> Result<Self> {
        let mainloop = Mainloop::new().context("Não foi possível iniciar o loop PulseAudio")?;
        let mut context =
            Context::new(&mainloop, "JMicrofonator").context("Contexto PulseAudio indisponível")?;
        context.connect(None, ContextFlags::NOAUTOSPAWN, None)?;
        let mut pulse = Self {
            context,
            mainloop,
            modules: Vec::new(),
            microphone: None,
            active: None,
        };
        pulse.wait(|p| (p.context.get_state() == ContextState::Ready).then_some(()))?;
        let sink = pulse.load("module-null-sink", &format!(
            "sink_name={SINK} sink_properties=device.description=JMicrofonator_Clipes rate=48000 channels=2 channel_map=front-left,front-right"
        ))?;
        pulse.modules.push(sink);
        let source = pulse.load("module-remap-source", &format!(
            "master={SINK}.monitor source_name={INPUT} source_properties=device.description=JMicrofonator"
        ))?;
        pulse.modules.push(source);
        Ok(pulse)
    }

    fn iterate(&mut self) -> Result<()> {
        ensure!(
            matches!(self.mainloop.iterate(false), IterateResult::Success(_)),
            "Loop PulseAudio encerrado"
        );
        ensure!(
            self.context.get_state().is_good(),
            "Conexão com PipeWire/PulseAudio perdida"
        );
        Ok(())
    }

    fn wait<T>(&mut self, mut ready: impl FnMut(&Self) -> Option<T>) -> Result<T> {
        let deadline = Instant::now() + PULSE_TIMEOUT;
        loop {
            self.iterate()?;
            if let Some(result) = ready(self) {
                return Ok(result);
            }
            ensure!(
                Instant::now() < deadline,
                "PipeWire/PulseAudio não respondeu"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn load(&mut self, module: &str, args: &str) -> Result<u32> {
        let result = Rc::new(Cell::new(None));
        let callback = result.clone();
        let mut operation = self
            .context
            .introspect()
            .load_module(module, args, move |id| callback.set(Some(id)));
        let id = self
            .wait(|_| result.get())
            .inspect_err(|_| operation.cancel())?;
        ensure!(
            id != u32::MAX,
            "Não foi possível carregar {module}; verifique o PipeWire e se já existe uma instância"
        );
        Ok(id)
    }

    fn unload(&mut self, id: u32) -> Result<()> {
        ensure!(
            self.context.get_state() == ContextState::Ready,
            "Conexão com PipeWire perdida"
        );
        let result = Rc::new(Cell::new(None));
        let callback = result.clone();
        let mut operation = self
            .context
            .introspect()
            .unload_module(id, move |ok| callback.set(Some(ok)));
        let ok = self
            .wait(|_| result.get())
            .inspect_err(|_| operation.cancel())?;
        ensure!(ok, "Não foi possível remover módulo de áudio {id}");
        Ok(())
    }

    fn microphones(&mut self) -> Result<Vec<Microphone>> {
        let microphones = Rc::new(RefCell::new(Vec::new()));
        let items = microphones.clone();
        let result = Rc::new(Cell::new(None));
        let callback = result.clone();
        let mut operation =
            self.context
                .introspect()
                .get_source_info_list(move |entry| match entry {
                    ListResult::Item(info) => {
                        if let Some(device) = physical(info) {
                            items.borrow_mut().push(device);
                        }
                    }
                    ListResult::End => callback.set(Some(true)),
                    ListResult::Error => callback.set(Some(false)),
                });
        let ok = self
            .wait(|_| result.get())
            .inspect_err(|_| operation.cancel())?;
        ensure!(ok, "Não foi possível listar microfones");
        Ok(microphones.take())
    }

    fn mix(&mut self, id: Option<&str>) -> Result<()> {
        if id == self.microphone.as_ref().map(|(id, _)| id.as_str()) {
            return Ok(());
        }
        if let Some(id) = id {
            ensure!(
                !id.is_empty()
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
                    && self.microphones()?.iter().any(|device| device.id == id),
                "Microfone físico indisponível"
            );
        }
        if let Some((_, module)) = &self.microphone {
            self.unload(*module)?;
            self.microphone = None;
        }
        if let Some(id) = id {
            let module = self.load("module-loopback", &format!(
                "source={id} sink={SINK} source_dont_move=true sink_dont_move=true latency_msec=30"
            ))?;
            self.microphone = Some((id.into(), module));
        }
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        let Some(playback) = self.active.take() else {
            return Ok(());
        };
        let mut stream = playback.stream;
        let was_ready = stream.get_state() == State::Ready;
        let flushed = if was_ready {
            let result = Rc::new(Cell::new(None));
            let callback = result.clone();
            let mut operation = stream.flush(Some(Box::new(move |ok| callback.set(Some(ok)))));
            self.wait(|_| result.get())
                .inspect_err(|_| operation.cancel())
        } else {
            Ok(true)
        };
        let disconnected = stream.disconnect();
        if was_ready {
            disconnected?;
        }
        ensure!(flushed?, "Não foi possível descartar o buffer de áudio");
        Ok(())
    }

    fn play(&mut self, run: u64, path: PathBuf, volume: f32) -> Result<()> {
        self.stop()?;
        let mut decoder = ClipDecoder::open(&path)?;
        let packet = decoder.next()?.context("Clipe sem áudio")?;
        let spec = Spec {
            format: Format::F32le,
            channels: 2,
            rate: packet.rate,
        };
        ensure!(spec.is_valid(), "Taxa de amostragem não suportada");
        let mut stream = Stream::new(&mut self.context, "Clipe em loop", &spec, None)
            .context("Stream PulseAudio indisponível")?;
        let bytes_ms = spec.rate * 8 / 1000;
        stream.connect_playback(
            Some(SINK),
            Some(&BufferAttr {
                maxlength: bytes_ms * 220,
                tlength: bytes_ms * 120,
                prebuf: bytes_ms * 55,
                minreq: bytes_ms * 20,
                fragsize: u32::MAX,
            }),
            FlagSet::DONT_MOVE,
            None,
            None,
        )?;
        self.active = Some(Loop {
            run,
            path,
            volume,
            decoder,
            packet,
            offset: 0,
            stream,
            started: Instant::now(),
            packets: 1,
            repeat_packet: false,
        });
        Ok(())
    }
}

impl Drop for Pulse {
    fn drop(&mut self) {
        let _ = self.stop();
        if let Some((_, id)) = self.microphone.take() {
            let _ = self.unload(id);
        }
        while let Some(id) = self.modules.pop() {
            let _ = self.unload(id);
        }
    }
}

fn physical(info: &SourceInfo<'_>) -> Option<Microphone> {
    let id = info.name.as_deref()?;
    (info.monitor_of_sink.is_none() && id != INPUT && info.card.is_some()).then(|| Microphone {
        id: id.into(),
        label: info.description.as_deref().unwrap_or(id).into(),
    })
}

struct Loop {
    run: u64,
    path: PathBuf,
    volume: f32,
    decoder: ClipDecoder,
    packet: AudioPacket,
    offset: usize,
    stream: Stream,
    started: Instant,
    packets: usize,
    repeat_packet: bool,
}

impl Loop {
    fn feed(&mut self) -> Result<()> {
        let stream = &mut self.stream;
        match stream.get_state() {
            State::Ready => {}
            State::Creating if self.started.elapsed() < PULSE_TIMEOUT => return Ok(()),
            _ => bail!("A saída virtual não está disponível"),
        }
        ensure!(
            stream.get_device_name().as_deref() == Some(SINK),
            "O clipe não foi conectado à saída virtual"
        );
        let room = stream
            .writable_size()
            .context("Buffer PulseAudio indisponível")?
            / 8
            * 2;
        if room == 0 {
            return Ok(());
        }
        if self.offset == self.packet.stereo.len() && !self.repeat_packet {
            let packet = match self.decoder.next()? {
                Some(packet) => {
                    self.packets += 1;
                    Some(packet)
                }
                None if self.packets == 1 => {
                    self.repeat_packet = true;
                    None
                }
                None => {
                    self.decoder = ClipDecoder::open(&self.path)?;
                    self.packets = 1;
                    Some(
                        self.decoder
                            .next()?
                            .context("Clipe sem áudio na repetição")?,
                    )
                }
            };
            if let Some(packet) = packet {
                ensure!(
                    packet.rate == self.packet.rate,
                    "A taxa de amostragem do clipe mudou"
                );
                self.packet = packet;
            }
            self.offset = 0;
        }
        let count = if self.repeat_packet {
            room.min(4096)
        } else {
            room.min(4096).min(self.packet.stereo.len() - self.offset)
        };
        let mut bytes = Vec::with_capacity(count * 4);
        for _ in 0..count {
            let value = self.packet.stereo[self.offset];
            bytes.extend_from_slice(&(value * self.volume).clamp(-1., 1.).to_le_bytes());
            self.offset += 1;
            if self.repeat_packet && self.offset == self.packet.stereo.len() {
                self.offset = 0;
            }
        }
        stream.write_copy(&bytes, 0, SeekMode::Relative)?;
        Ok(())
    }
}

fn worker(rx: mpsc::Receiver<Command>, errors: async_mpsc::UnboundedSender<(u64, String)>) {
    let mut pulse = None;
    let mut microphone = None;
    loop {
        match rx.recv_timeout(TICK) {
            Ok(Command::Shutdown(reply)) => {
                drop(pulse.take());
                let _ = reply.send(());
                return;
            }
            Ok(command) => match command {
                Command::Stop(reply) => {
                    let _ = reply.send(pulse.as_mut().map_or(Ok(()), Pulse::stop));
                }
                Command::Play(run, path, volume, reply) => {
                    let result = device(&mut pulse, microphone.as_deref())
                        .and_then(|p| p.play(run, path, volume));
                    let _ = reply.send(result);
                }
                Command::Mix(id, reply) => {
                    let result = device(&mut pulse, None).and_then(|p| p.mix(id.as_deref()));
                    if result.is_ok() {
                        microphone = id;
                    }
                    let _ = reply.send(result);
                }
                Command::Sources(reply) => {
                    let result =
                        device(&mut pulse, microphone.as_deref()).and_then(Pulse::microphones);
                    let _ = reply.send(result);
                }
                Command::Shutdown(_) => unreachable!(),
            },
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if let Some(p) = pulse.as_mut() {
            if let Err(error) = p.iterate() {
                if let Some(active) = p.active.as_ref() {
                    let _ = errors.send((active.run, format!("{error:#}")));
                }
                pulse = None;
            } else if let Some(active) = p.active.as_mut() {
                // Short packets (e.g. a tiny WAV) must still fill the Pulse prebuffer.
                for _ in 0..8 {
                    if let Err(error) = active.feed() {
                        let _ = errors.send((active.run, format!("{error:#}")));
                        let _ = p.stop();
                        break;
                    }
                }
            }
        }
    }
}

fn device<'a>(pulse: &'a mut Option<Pulse>, microphone: Option<&str>) -> Result<&'a mut Pulse> {
    if pulse.is_none() {
        let mut connected = Pulse::connect()?;
        connected.mix(microphone)?;
        *pulse = Some(connected);
    }
    Ok(pulse.as_mut().expect("Pulse inicializado"))
}
