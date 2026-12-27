use crate::library::{AudioPacket, ClipDecoder};
use anyhow::{Context, Result, bail, ensure};
use cpal::{
    Device, DeviceDescription, DeviceId, FromSample, SampleFormat, SizedSample, Stream,
    StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
#[cfg(feature = "desktop")]
mod microphone;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};
use tokio::sync::{Mutex as AsyncMutex, mpsc as async_mpsc, oneshot};

type Frame = [f32; 2];
type Queue = Arc<Mutex<VecDeque<Frame>>>;
type PlaybackErrors = async_mpsc::UnboundedSender<(u64, String)>;
type ErrorReceiver = Arc<AsyncMutex<async_mpsc::UnboundedReceiver<(u64, String)>>>;

const TICK: Duration = Duration::from_millis(3);
const STREAM_TIMEOUT: Duration = Duration::from_secs(2);

pub fn outputs() -> Result<Vec<(DeviceId, String)>> {
    let host = cpal::host_from_id(cpal::HostId::Wasapi)?;
    let mut outputs = Vec::new();
    for device in host.output_devices()? {
        if let (Ok(id), Ok(description)) = (device.id(), device.description()) {
            outputs.push((id, label(&description).into()));
        }
    }
    Ok(outputs)
}

fn label(description: &DeviceDescription) -> &str {
    description
        .extended()
        .first()
        .map_or(description.name(), String::as_str)
}

#[cfg(feature = "desktop")]
pub use microphone::inputs;

#[cfg(feature = "desktop")]
fn virtual_output() -> Result<Option<Device>> {
    let host = cpal::host_from_id(cpal::HostId::Wasapi)?;
    Ok(host.output_devices()?.find(|device| {
        device.description().is_ok_and(|description| {
            let name = label(&description).to_ascii_lowercase();
            name.starts_with("cable input")
                && (name.contains("vb-audio virtual cable") || name == "cable input")
        })
    }))
}

fn endpoint(id: &DeviceId) -> Result<Device> {
    let host = cpal::host_from_id(cpal::HostId::Wasapi)?;
    host.device_by_id(id)
        .filter(DeviceTrait::supports_output)
        .context(
            "A saída WASAPI selecionada está indisponível. Confira se o dispositivo está ativo",
        )
}

enum Command {
    Play(u64, PathBuf, f32, oneshot::Sender<Result<()>>),
    #[cfg(feature = "desktop")]
    Configure(
        Option<DeviceId>,
        Option<DeviceId>,
        oneshot::Sender<Result<()>>,
    ),
    Stop(oneshot::Sender<Result<()>>),
    Shutdown(oneshot::Sender<()>),
}

#[derive(Clone)]
pub struct Audio {
    commands: mpsc::Sender<Command>,
    errors: ErrorReceiver,
}

impl Audio {
    pub fn spawn(id: DeviceId) -> Result<Self> {
        endpoint(&id)?;
        Self::start(Some(id))
    }

    #[cfg(feature = "desktop")]
    pub fn unconfigured(report: impl Fn(String) + Send + Sync + 'static) -> Result<Self> {
        Self::start_with_report(None, Arc::new(report))
    }

    fn start(id: Option<DeviceId>) -> Result<Self> {
        Self::start_with_report(id, Arc::new(|_| {}))
    }

    fn start_with_report(
        id: Option<DeviceId>,
        report: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Result<Self> {
        let (commands, receiver) = mpsc::channel();
        let (errors, error_rx) = async_mpsc::unbounded_channel();
        thread::Builder::new()
            .name("jmicrofonator-wasapi".into())
            .spawn(move || worker(id, receiver, errors, report))?;
        Ok(Self {
            commands,
            errors: Arc::new(AsyncMutex::new(error_rx)),
        })
    }

    async fn request(
        &self,
        request: impl FnOnce(oneshot::Sender<Result<()>>) -> Command,
    ) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.commands
            .send(request(tx))
            .context("Serviço WASAPI encerrado")?;
        rx.await.context("Serviço WASAPI encerrado")?
    }

    pub async fn play(&self, run: u64, path: PathBuf, volume: f32) -> Result<()> {
        self.request(|reply| Command::Play(run, path, volume, reply))
            .await
    }

    #[cfg(feature = "desktop")]
    pub async fn configure(&self, output: Option<&str>, microphone: Option<&str>) -> Result<()> {
        let output = output.map(str::parse).transpose()?;
        let microphone = microphone.map(str::parse).transpose()?;
        self.request(|reply| Command::Configure(output, microphone, reply))
            .await
    }

    pub async fn stop(&self) -> Result<()> {
        self.request(Command::Stop).await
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

fn worker(
    #[allow(unused_mut)] mut id: Option<DeviceId>,
    requests: mpsc::Receiver<Command>,
    errors: PlaybackErrors,
    #[cfg_attr(not(feature = "desktop"), allow(unused_variables))] report: Arc<
        dyn Fn(String) + Send + Sync,
    >,
) {
    let mut active = None;
    #[cfg(feature = "desktop")]
    let mut relay = None;
    loop {
        match requests.recv_timeout(TICK) {
            Ok(Command::Play(run, path, volume, reply)) => {
                drop(active.take());
                let output = resolve_output(id.as_ref())
                    .and_then(|device| Output::start(&device, run, path, volume, errors.clone()));
                let result = output.map(|output| {
                    active = Some(output);
                });
                let _ = reply.send(result);
            }
            #[cfg(feature = "desktop")]
            Ok(Command::Configure(selected, mic, reply)) => {
                let result = (|| {
                    let next = if let Some(mic) = mic {
                        let device = resolve_output(selected.as_ref())?;
                        Some(microphone::Relay::start(&mic, &device, report.clone())?)
                    } else {
                        selected.as_ref().map(endpoint).transpose()?;
                        None
                    };
                    drop(active.take());
                    relay = next;
                    id = selected;
                    Ok(())
                })();
                let _ = reply.send(result);
            }
            Ok(Command::Stop(reply)) => {
                drop(active.take());
                let _ = reply.send(Ok(()));
            }
            Ok(Command::Shutdown(reply)) => {
                drop(active.take());
                let _ = reply.send(());
                return;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        #[cfg(feature = "desktop")]
        if relay.as_ref().is_some_and(microphone::Relay::failed) {
            relay = None;
        }
        if let Some(output) = active.as_mut() {
            if let Err(error) = output.feed() {
                let _ = errors.send((output.run, format!("{error:#}")));
                drop(active.take());
            }
        }
    }
}

fn resolve_output(id: Option<&DeviceId>) -> Result<Device> {
    if let Some(id) = id {
        return endpoint(id);
    }
    #[cfg(feature = "desktop")]
    if let Some(device) = virtual_output()? {
        return Ok(device);
    }
    bail!("Cabo virtual indisponível. Instale o VB-CABLE ou selecione outro cabo em Configurações")
}

struct Output {
    run: u64,
    stream: Stream,
    source: Resampler,
    queue: Queue,
    capacity: usize,
    volume: f32,
}

impl Output {
    fn start(
        device: &Device,
        run: u64,
        path: PathBuf,
        volume: f32,
        errors: PlaybackErrors,
    ) -> Result<Self> {
        let supported = device
            .default_output_config()
            .context("Formato da saída WASAPI indisponível")?;
        let configuration = supported.config();
        let rate = configuration.sample_rate;
        ensure!(
            rate > 0 && rate <= 384_000 && configuration.channels > 0,
            "Formato da saída WASAPI inválido"
        );
        let capacity = (rate / 20).max(1) as usize;
        let queue = Arc::new(Mutex::new(VecDeque::with_capacity(capacity)));
        let source = Resampler::open(path, rate)?;
        let stream = match supported.sample_format() {
            SampleFormat::F32 => {
                open_stream::<f32>(device, &configuration, queue.clone(), run, errors)
            }
            SampleFormat::F64 => {
                open_stream::<f64>(device, &configuration, queue.clone(), run, errors)
            }
            SampleFormat::I16 => {
                open_stream::<i16>(device, &configuration, queue.clone(), run, errors)
            }
            SampleFormat::I24 => {
                open_stream::<cpal::I24>(device, &configuration, queue.clone(), run, errors)
            }
            SampleFormat::I32 => {
                open_stream::<i32>(device, &configuration, queue.clone(), run, errors)
            }
            SampleFormat::U8 => {
                open_stream::<u8>(device, &configuration, queue.clone(), run, errors)
            }
            format => bail!("Formato WASAPI ainda não suportado: {format}"),
        }?;
        let mut output = Self {
            run,
            stream,
            source,
            queue,
            capacity,
            volume,
        };
        output.feed()?;
        output
            .stream
            .play()
            .context("Não foi possível iniciar a saída WASAPI")?;
        Ok(output)
    }

    fn feed(&mut self) -> Result<()> {
        let missing = self.capacity - self.queue.lock().expect("fila de áudio").len();
        let mut frames = Vec::with_capacity(missing);
        for _ in 0..missing {
            let frame = self
                .source
                .next()?
                .map(|sample| (sample * self.volume).clamp(-1., 1.));
            frames.push(frame);
        }
        self.queue.lock().expect("fila de áudio").extend(frames);
        Ok(())
    }
}

fn open_stream<T>(
    device: &Device,
    configuration: &StreamConfig,
    queue: Queue,
    run: u64,
    errors: PlaybackErrors,
) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(configuration.channels);
    Ok(device.build_output_stream(
        configuration,
        move |buffer: &mut [T], _| {
            let mut queue = queue.try_lock().ok();
            for output in buffer.chunks_mut(channels) {
                let [left, right] = queue
                    .as_mut()
                    .and_then(|q| q.pop_front())
                    .unwrap_or_default();
                for (channel, sample) in output.iter_mut().enumerate() {
                    *sample = T::from_sample(match (channels, channel) {
                        (1, 0) => (left + right) * 0.5,
                        (_, 0) => left,
                        (_, 1) => right,
                        _ => 0.,
                    });
                }
            }
        },
        move |error| {
            let _ = errors.send((run, format!("Saída WASAPI interrompida: {error}")));
        },
        Some(STREAM_TIMEOUT),
    )?)
}

struct DecoderLoop {
    path: PathBuf,
    decoder: ClipDecoder,
    packet: AudioPacket,
    offset: usize,
    single_packet: bool,
    first_packet: bool,
}

impl DecoderLoop {
    fn open(path: PathBuf) -> Result<Self> {
        let mut decoder = ClipDecoder::open(&path)?;
        let packet = decoder.next()?.context("Clipe sem áudio")?;
        ensure!(
            packet.rate > 0 && packet.rate <= 384_000,
            "Taxa de amostragem inválida"
        );
        Ok(Self {
            path,
            decoder,
            packet,
            offset: 0,
            single_packet: false,
            first_packet: true,
        })
    }

    fn next(&mut self) -> Result<Frame> {
        if self.offset == self.packet.stereo.len() {
            if !self.single_packet {
                let next = match self.decoder.next()? {
                    Some(packet) => {
                        self.first_packet = false;
                        Some(packet)
                    }
                    None if self.first_packet => {
                        self.single_packet = true;
                        None
                    }
                    None => {
                        self.decoder = ClipDecoder::open(&self.path)?;
                        self.first_packet = true;
                        Some(
                            self.decoder
                                .next()?
                                .context("Clipe sem áudio na repetição")?,
                        )
                    }
                };
                if let Some(packet) = next {
                    ensure!(
                        packet.rate == self.packet.rate,
                        "A taxa de amostragem do clipe mudou"
                    );
                    self.packet = packet;
                }
            }
            self.offset = 0;
        }
        let frame = [
            self.packet.stereo[self.offset],
            self.packet.stereo[self.offset + 1],
        ];
        self.offset += 2;
        Ok(frame)
    }
}

struct Resampler {
    decoder: DecoderLoop,
    source_rate: u64,
    target_rate: u64,
    phase: u64,
    current: Frame,
    following: Frame,
}

impl Resampler {
    fn open(path: PathBuf, target_rate: u32) -> Result<Self> {
        let mut decoder = DecoderLoop::open(path)?;
        let source_rate = u64::from(decoder.packet.rate);
        let current = decoder.next()?;
        let following = decoder.next()?;
        Ok(Self {
            decoder,
            source_rate,
            target_rate: u64::from(target_rate),
            phase: 0,
            current,
            following,
        })
    }

    fn next(&mut self) -> Result<Frame> {
        while self.phase >= self.target_rate {
            self.phase -= self.target_rate;
            self.current = self.following;
            self.following = self.decoder.next()?;
        }
        let fraction = self.phase as f32 / self.target_rate as f32;
        let frame = std::array::from_fn(|i| {
            self.current[i] + (self.following[i] - self.current[i]) * fraction
        });
        self.phase += self.source_rate;
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_stereo_and_repeats_across_the_loop_boundary() -> Result<()> {
        let path = std::env::temp_dir().join(format!("jmicrofonator-{}.wav", uuid::Uuid::new_v4()));
        let wav = b"RIFF\x2c\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\
                    \x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x08\0\0\0\
                    \0\0\0\x40\0\0\0\xc0";
        std::fs::write(&path, wav)?;
        let actual = (|| -> Result<Vec<Frame>> {
            let mut frames = Resampler::open(path.clone(), 16_000)?;
            (0..9).map(|_| frames.next()).collect()
        })();
        std::fs::remove_file(path)?;
        let expected = [0., 0.25, 0.5, 0.25, 0., -0.25, -0.5, -0.25, 0.].map(|sample| [sample; 2]);
        assert_eq!(actual?, expected);
        Ok(())
    }
}
