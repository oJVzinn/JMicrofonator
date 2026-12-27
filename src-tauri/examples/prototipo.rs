#[cfg(target_os = "linux")]
use anyhow::{Context, Result};
#[cfg(target_os = "linux")]
use jmicrofonator::{
    platform::linux::audio::Audio,
    platform::linux::shortcuts::{Event, Shortcut, Shortcuts},
    playback::{Player, VoiceSettings},
};
#[cfg(target_os = "linux")]
use std::path::PathBuf;

#[cfg(target_os = "linux")]
#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let input = args
        .next()
        .context("Informe um WAV, MP3, FLAC ou Ogg local, ou use --somente-atalho")?;
    let shortcut = Shortcut {
        id: "prototipo".into(),
        label: "JMicrofonator: clipe de teste".into(),
        trigger: "CTRL+SHIFT+F8".into(),
    };
    let audio_only = args.next().as_deref() == Some("--somente-audio");
    if !audio_only {
        ashpd::register_host_app("io.github.jmicrofonator.JMicrofonator".try_into()?)
            .await
            .context("Confira a instalação do arquivo .desktop do portal")?;
    }
    if input == "--somente-atalho" {
        let (session, mut events) = Shortcuts::register(&[shortcut]).await?;
        eprintln!("Atalhos aceitos: {:?}", session.accepted);
        loop {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => break,
                event = events.recv() => match event {
                    None | Some(Event::Closed) => break,
                    Some(event) => eprintln!("{event:?}"),
                }
            }
        }
        return session.close().await;
    }
    let path = PathBuf::from(input);
    let audio = Audio::spawn()?;
    audio.set_microphone(None).await?;
    if audio_only {
        audio.play(1, path, 1.).await?;
        return tokio::select! {
            result = tokio::signal::ctrl_c() => { audio.shutdown().await; Ok(result?) }
            error = audio.failure() => { audio.shutdown().await; anyhow::bail!("{error:?}") },
        };
    }
    let voice = VoiceSettings {
        key: "V".into(),
        delay_ms: 150,
    };
    let player = Player::new(audio, |state| eprintln!("{state:?}"));
    if let Err(error) = player
        .authorize(
            jmicrofonator::platform::linux::keyboard::Input::parse("V").unwrap(),
            None,
            false,
        )
        .await
    {
        player.shutdown().await;
        return Err(error);
    }
    let (shortcuts, mut events) = match Shortcuts::register(&[shortcut]).await {
        Ok(session) => session,
        Err(error) => {
            player.shutdown().await;
            return Err(error);
        }
    };
    eprintln!(
        "Atalhos aceitos: {:?}. Volte ao CS2. Ctrl+C encerra.",
        shortcuts.accepted
    );
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            event = events.recv() => {
                match event {
                    Some(Event::Press(id)) => {
                        if let Err(error) = player.toggle(id, path.clone(), 1., voice.clone(), 0).await {
                            eprintln!("{error:#}");
                        }
                    }
                    Some(Event::Changed(active)) => eprintln!("Atalhos: {active:?}"),
                    Some(Event::Closed) | None => break,
                }
            }
        }
    }
    player.shutdown().await;
    shortcuts.close().await?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!(
        "Este protótipo usa PipeWire e os portais do Linux. No Windows, use prototipo_windows."
    );
}
