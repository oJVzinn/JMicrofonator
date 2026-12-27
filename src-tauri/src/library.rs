use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};
use symphonia::{
    core::{
        audio::SampleBuffer,
        codecs::{CODEC_TYPE_FLAC, CODEC_TYPE_MP3, CODEC_TYPE_VORBIS, Decoder, DecoderOptions},
        errors::Error as DecodeError,
        formats::{FormatOptions, FormatReader},
        io::MediaSourceStream,
        meta::MetadataOptions,
        probe::Hint,
    },
    default::{get_codecs, get_probe},
};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub id: String,
    pub name: String,
    pub volume: f32,
    pub shortcut: String,
    file: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub voice_key: String,
    pub delay_ms: u64,
    pub focus_ms: u64,
    pub microphone: Option<String>,
    pub shortcut_mouse: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_output: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            voice_key: "V".into(),
            delay_ms: 150,
            focus_ms: 2000,
            microphone: None,
            shortcut_mouse: None,
            audio_output: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Catalog {
    version: u32,
    pub clips: Vec<Clip>,
    pub settings: Settings,
}

pub struct Library {
    root: PathBuf,
    _lock: File,
    pub catalog: Catalog,
}

impl Library {
    pub fn open(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(root.join("clips"))?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("catalog.lock"))?;
        lock.try_lock()
            .context("Outra instância está usando a biblioteca")?;
        let catalog = match File::open(root.join("catalog.json")) {
            Ok(file) => serde_json::from_reader(file).context("Catálogo inválido")?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Catalog {
                version: 1,
                clips: Vec::new(),
                settings: Settings::default(),
            },
            Err(error) => return Err(error.into()),
        };
        ensure!(catalog.version == 1, "Versão do catálogo não suportada");
        for clip in &catalog.clips {
            ensure!(
                Uuid::parse_str(&clip.id).is_ok()
                    && Path::new(&clip.file).file_stem().and_then(|s| s.to_str())
                        == Some(clip.id.as_str())
                    && Path::new(&clip.file).components().count() == 1,
                "Caminho de clipe inválido"
            );
        }
        Ok(Self {
            root,
            _lock: lock,
            catalog,
        })
    }

    pub fn path(&self, clip: &Clip) -> PathBuf {
        self.root.join("clips").join(&clip.file)
    }

    pub fn save(&mut self, catalog: Catalog) -> Result<()> {
        let destination = self.root.join("catalog.json");
        let temporary = self.root.join(format!(".catalog-{}.tmp", Uuid::new_v4()));
        let result = (|| -> Result<()> {
            let mut output = BufWriter::new(
                OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&temporary)?,
            );
            serde_json::to_writer_pretty(&mut output, &catalog)?;
            output.flush()?;
            output.get_ref().sync_all()?;
            drop(output);
            fs::rename(&temporary, &destination)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result?;
        self.catalog = catalog;
        #[cfg(unix)]
        File::open(&self.root)?.sync_all()?;
        Ok(())
    }

    pub fn clips_dir(&self) -> PathBuf {
        self.root.join("clips")
    }

    pub fn commit_import(&mut self, clip: Clip) -> Result<()> {
        let mut catalog = self.catalog.clone();
        catalog.clips.push(clip.clone());
        let result = self.save(catalog);
        if result.is_err() && !self.catalog.clips.iter().any(|entry| entry.id == clip.id) {
            let _ = fs::remove_file(self.path(&clip));
        }
        result
    }

    pub fn prepare_import(directory: &Path, source: &Path) -> Result<Clip> {
        let extension = source
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        ensure!(
            matches!(extension.as_str(), "wav" | "mp3" | "flac" | "ogg"),
            "Use WAV, MP3, FLAC ou Ogg Vorbis"
        );
        ensure!(source.metadata()?.is_file(), "Selecione um arquivo regular");
        let id = Uuid::new_v4().to_string();
        let clip = Clip {
            file: format!("{id}.{extension}"),
            id,
            name: source
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            volume: 1.,
            shortcut: String::new(),
        };
        let path = directory.join(&clip.file);
        let mut copy = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)?;
        let result = (|| {
            std::io::copy(&mut File::open(source)?, &mut copy)?;
            let mut decoder = ClipDecoder::open(&path)?;
            ensure!(decoder.next()?.is_some(), "O arquivo não contém áudio");
            while decoder.next()?.is_some() {}
            copy.sync_all()?;
            #[cfg(unix)]
            File::open(directory)?.sync_all()?;
            Ok(clip)
        })();
        if result.is_err() {
            let _ = fs::remove_file(path);
        }
        result
    }
}

pub struct ClipDecoder {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track: u32,
}

pub struct AudioPacket {
    pub rate: u32,
    pub stereo: Vec<f32>,
}

impl ClipDecoder {
    pub fn open(path: &Path) -> Result<Self> {
        let mut hint = Hint::new();
        let extension = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        hint.with_extension(extension);
        let source = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
        let options = FormatOptions {
            enable_gapless: true,
            ..Default::default()
        };
        let reader = get_probe()
            .format(&hint, source, &options, &MetadataOptions::default())?
            .format;
        let track = reader
            .default_track()
            .context("O arquivo não contém uma faixa de áudio")?;
        let codec = track.codec_params.codec;
        ensure!(
            match extension.to_ascii_lowercase().as_str() {
                "ogg" => codec == CODEC_TYPE_VORBIS,
                "mp3" => codec == CODEC_TYPE_MP3,
                "flac" => codec == CODEC_TYPE_FLAC,
                "wav" => symphonia::default::get_codecs()
                    .get_codec(codec)
                    .is_some_and(|descriptor| descriptor.short_name.starts_with("pcm")),
                _ => false,
            },
            "Formato incompatível com a extensão .{extension}"
        );
        let decoder = get_codecs().make(&track.codec_params, &DecoderOptions::default())?;
        let track = track.id;
        Ok(Self {
            reader,
            decoder,
            track,
        })
    }

    pub fn next(&mut self) -> Result<Option<AudioPacket>> {
        loop {
            let packet = match self.reader.next_packet() {
                Ok(packet) => packet,
                Err(DecodeError::IoError(error))
                    if error.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(None);
                }
                Err(error) => return Err(error.into()),
            };
            if packet.track_id() != self.track {
                continue;
            }
            let buffer = self.decoder.decode(&packet)?;
            let spec = *buffer.spec();
            let channels = spec.channels.count();
            if channels == 0 || buffer.capacity() > 262_144 {
                bail!("Configuração de áudio inválida");
            }
            let mut interleaved = SampleBuffer::<f32>::new(buffer.capacity() as u64, spec);
            interleaved.copy_interleaved_ref(buffer);
            if interleaved.samples().is_empty() {
                continue;
            }
            let mut stereo = Vec::with_capacity(interleaved.samples().len() / channels * 2);
            for frame in interleaved.samples().chunks_exact(channels) {
                match frame {
                    [mono] => stereo.extend([*mono, *mono]),
                    [left, right] => stereo.extend([*left, *right]),
                    [left, right, surround @ ..] => {
                        let others = surround.iter().sum::<f32>() / surround.len() as f32 * 0.5;
                        stereo.extend([*left * 0.5 + others, *right * 0.5 + others]);
                    }
                    [] => unreachable!(),
                }
            }
            return Ok(Some(AudioPacket {
                rate: spec.rate,
                stereo,
            }));
        }
    }
}
