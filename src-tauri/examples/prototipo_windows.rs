#[cfg(target_os = "windows")]
use anyhow::{Context, Result, ensure};
#[cfg(target_os = "windows")]
use jmicrofonator::{
    platform::windows::{
        audio::{self, Audio},
        keyboard::Input,
        shortcuts::Hotkey,
    },
    playback::{Player, VoiceSettings},
};
#[cfg(target_os = "windows")]
use std::path::PathBuf;

#[cfg(target_os = "windows")]
#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next().context(
        "Use --listar-saidas ou informe: <ID WASAPI> <clipe> [atalho global] [controle de voz]",
    )?;
    if first == "--listar-saidas" {
        for (id, name) in audio::outputs()? {
            println!("{id}\t{name}");
        }
        return Ok(());
    }
    let id = first
        .to_str()
        .context("Identificador WASAPI inválido")?
        .parse()?;
    let path = PathBuf::from(
        args.next()
            .context("Informe o caminho de um WAV, MP3, FLAC ou Ogg Vorbis")?,
    );
    ensure!(
        jmicrofonator::library::ClipDecoder::open(&path)?
            .next()?
            .is_some(),
        "Clipe sem áudio"
    );
    let accelerator = args
        .next()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "CTRL+SHIFT+F8".into());
    let voice = args
        .next()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "V".into());
    ensure!(args.next().is_none(), "Argumentos extras");
    let input =
        Input::parse(&voice).context("Controle de voz inválido; use uma tecla ou Mouse1–Mouse5")?;
    let audio = Audio::spawn(id)?;
    let (hotkey, mut events) = Hotkey::register(&accelerator, input)?;
    let player = Player::new(audio, |state| eprintln!("{state:?}"));
    if let Err(error) = player.authorize(input, None, false).await {
        player.shutdown().await;
        return Err(error);
    }
    let settings = VoiceSettings {
        key: voice,
        delay_ms: 150,
    };
    let mut console_close = tokio::signal::windows::ctrl_close()?;
    eprintln!("Atalho: {accelerator}. Toque para iniciar ou parar. Ctrl+C encerra.");
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = console_close.recv() => break,
            event = events.recv() => {
                if event.is_none() { break; }
                if let Err(error) = player.toggle("teste".into(), path.clone(), 1., settings.clone(), 0).await {
                    eprintln!("{error:#}");
                }
            }
        }
    }
    drop(hotkey);
    player.shutdown().await;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("Este protótipo usa as APIs nativas do Windows.");
}
