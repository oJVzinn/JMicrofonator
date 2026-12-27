use super::{Frame, STREAM_TIMEOUT, label};
use anyhow::{Context, Result, ensure};
use cpal::{
    Device, DeviceDescription, DeviceId, DeviceType, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

fn physical_input(description: &DeviceDescription) -> bool {
    let name = label(description).to_ascii_lowercase();
    description.device_type() != DeviceType::Virtual
        && !name.contains("vb-audio")
        && !name.starts_with("cable output")
}

pub fn inputs() -> Result<Vec<(DeviceId, String)>> {
    let host = cpal::host_from_id(cpal::HostId::Wasapi)?;
    Ok(host
        .input_devices()?
        .filter_map(|device| {
            let description = device.description().ok()?;
            if !physical_input(&description) {
                return None;
            }
            Some((device.id().ok()?, label(&description).into()))
        })
        .collect())
}

pub(super) struct Relay {
    _input: Stream,
    _output: Stream,
    failed: Arc<AtomicBool>,
}

type ErrorHandler = Arc<dyn Fn(cpal::StreamError) + Send + Sync>;

impl Relay {
    pub(super) fn start(
        id: &DeviceId,
        device: &Device,
        report: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Result<Self> {
        let host = cpal::host_from_id(cpal::HostId::Wasapi)?;
        let microphone = host
            .device_by_id(id)
            .filter(|device| {
                device.description().is_ok_and(|description| {
                    description.supports_input() && physical_input(&description)
                })
            })
            .context("O microfone físico selecionado está indisponível")?;
        let input = microphone.default_input_config()?.config();
        let output = device.default_output_config()?.config();
        ensure!(
            [&input, &output].into_iter().all(|config| {
                (1..=384_000).contains(&config.sample_rate) && config.channels > 0
            }),
            "Formato inválido para a mistura do microfone"
        );

        let buffer = Arc::new(Mutex::new(Buffer::new(
            input.sample_rate,
            output.sample_rate,
        )));
        let failed = Arc::new(AtomicBool::new(false));
        let error: ErrorHandler = {
            let failed = failed.clone();
            Arc::new(move |error| {
                if !failed.swap(true, Ordering::AcqRel) {
                    report(format!(
                        "Mistura do microfone interrompida: {error}. Confira os dispositivos e salve as configurações novamente."
                    ));
                }
            })
        };
        // CPAL opens WASAPI shared streams with PCM auto-conversion, so both
        // callbacks can use floats even if the endpoints use integer PCM.
        let capture = capture(&microphone, &input, buffer.clone(), error.clone())
            .context("Não foi possível abrir o microfone. Confira o acesso ao microfone nas configurações de privacidade do Windows")?;
        let render = render(device, &output, buffer, error)
            .context("Não foi possível enviar o microfone ao cabo virtual")?;
        capture.play()?;
        render.play()?;
        // Both render streams use the shared WASAPI engine. Stopping a clip
        // leaves this route open so the game can still hear the physical mic.
        Ok(Self {
            _input: capture,
            _output: render,
            failed,
        })
    }

    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

type SharedBuffer = Arc<Mutex<Buffer>>;

fn capture(
    device: &Device,
    config: &StreamConfig,
    buffer: SharedBuffer,
    error: ErrorHandler,
) -> Result<Stream> {
    let channels = usize::from(config.channels);
    Ok(device.build_input_stream(
        config,
        move |samples: &[f32], _| {
            if let Ok(mut buffer) = buffer.try_lock() {
                for frame in samples.chunks_exact(channels) {
                    buffer.push([frame[0], frame.get(1).copied().unwrap_or(frame[0])]);
                }
            }
        },
        move |err| error(err),
        Some(STREAM_TIMEOUT),
    )?)
}

fn render(
    device: &Device,
    config: &StreamConfig,
    buffer: SharedBuffer,
    error: ErrorHandler,
) -> Result<Stream> {
    let channels = usize::from(config.channels);
    Ok(device.build_output_stream(
        config,
        move |samples: &mut [f32], _| {
            let mut buffer = buffer.try_lock().ok();
            for frame in samples.chunks_mut(channels) {
                let [left, right] = buffer.as_mut().map_or([0.; 2], |buffer| buffer.next());
                for (channel, sample) in frame.iter_mut().enumerate() {
                    *sample = match (channels, channel) {
                        (1, 0) => (left + right) * 0.5,
                        (_, 0) => left,
                        (_, 1) => right,
                        _ => 0.,
                    };
                }
            }
        },
        move |err| error(err),
        Some(STREAM_TIMEOUT),
    )?)
}

struct Buffer {
    frames: VecDeque<Frame>,
    target: usize,
    capacity: usize,
    ratio: f64,
    phase: f64,
    primed: bool,
}

impl Buffer {
    fn new(input_rate: u32, output_rate: u32) -> Self {
        let target = (input_rate as usize / 25).max(2);
        let capacity = target * 4;
        Self {
            frames: VecDeque::with_capacity(capacity),
            target,
            capacity,
            ratio: f64::from(input_rate) / f64::from(output_rate),
            phase: 0.,
            primed: false,
        }
    }

    fn push(&mut self, frame: Frame) {
        if self.frames.len() == self.capacity {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }

    fn next(&mut self) -> Frame {
        if self.frames.len() < 2 {
            self.phase = 0.;
            self.primed = false;
        }
        if !self.primed && self.frames.len() < self.target {
            return [0.; 2];
        }
        self.primed = true;
        let fraction = self.phase as f32;
        let frame = std::array::from_fn(|i| {
            self.frames[0][i] + (self.frames[1][i] - self.frames[0][i]) * fraction
        });
        // Capture and render have separate clocks; correct gradual drift
        // without letting an overrun turn into a growing delay.
        let fill_error = self.frames.len() as f64 / self.target as f64 - 1.;
        self.phase += self.ratio * (1. + (fill_error * 0.005).clamp(-0.01, 0.01));
        let consumed = self.phase as usize;
        self.phase -= consumed as f64;
        self.frames.drain(..consumed.min(self.frames.len()));
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microphone_buffer_resamples_and_recovers_from_underruns() {
        let mut buffer = Buffer::new(100, 200);
        buffer.push([0., 0.]);
        assert_eq!(buffer.next(), [0.; 2]);
        for sample in [0.25, 0.5, 0.75] {
            buffer.push([sample, -sample]);
        }
        assert_eq!(buffer.next(), [0., 0.]);
        assert_eq!(buffer.next(), [0.125, -0.125]);
        for _ in 0..10 {
            buffer.next();
        }
        assert_eq!(buffer.next(), [0.; 2]);
        for _ in 0..buffer.capacity + 10 {
            buffer.push([0.5, -0.5]);
        }
        assert_eq!(buffer.frames.len(), buffer.capacity);
        assert_eq!(buffer.next(), [0.5, -0.5]);
    }
}
