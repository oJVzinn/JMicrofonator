use super::keyboard::Input;
use anyhow::{Context, Result, bail, ensure};
use std::{
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tokio::sync::mpsc as async_mpsc;
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
    },
    WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_HOTKEY},
};

const HOTKEY_ID: i32 = 1;

pub struct Hotkey {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn parse(accelerator: &str, voice: Input) -> Result<(u32, u16)> {
    let mut parts = accelerator.rsplit('+').map(str::trim);
    let Some(Input::Key(key)) = parts.next().and_then(Input::parse) else {
        bail!("Use uma tecla para o atalho global, como CTRL+SHIFT+F8");
    };
    ensure!(
        voice != Input::Key(key),
        "O controle de voz não pode ser o atalho global"
    );
    let mut flags = MOD_NOREPEAT;
    for part in parts {
        let modifier = match part.to_ascii_uppercase().as_str() {
            "CTRL" => MOD_CONTROL,
            "ALT" => MOD_ALT,
            "SHIFT" => MOD_SHIFT,
            "LOGO" | "WIN" => MOD_WIN,
            _ => bail!("Modificador desconhecido: {part}"),
        };
        ensure!(flags & modifier == 0, "Modificador repetido: {part}");
        flags |= modifier;
    }
    Ok((flags, key))
}

impl Hotkey {
    pub fn register(
        accelerator: &str,
        voice: Input,
    ) -> Result<(Self, async_mpsc::UnboundedReceiver<()>)> {
        let (flags, key) = parse(accelerator, voice)?;
        let (ready, registered) = mpsc::sync_channel(1);
        let (events, receiver) = async_mpsc::unbounded_channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let thread = thread::Builder::new()
            .name("jmicrofonator-win-hotkey".into())
            .spawn(move || {
                // SAFETY: Using a null window handle registers on this thread;
                // registration, message handling and unregistration all stay here.
                if unsafe { RegisterHotKey(null_mut(), HOTKEY_ID, flags, u32::from(key)) } == 0 {
                    let _ = ready.send(Err(std::io::Error::last_os_error()));
                    return;
                }
                if ready.send(Ok(())).is_ok() {
                    let mut message = MSG::default();
                    while !stopping.load(Ordering::Acquire) {
                        // SAFETY: message points to an initialized MSG on the registering thread.
                        if unsafe {
                            PeekMessageW(&mut message, null_mut(), WM_HOTKEY, WM_HOTKEY, PM_REMOVE)
                        } != 0
                        {
                            if events.send(()).is_err() {
                                break;
                            }
                        } else {
                            thread::park_timeout(Duration::from_millis(8));
                        }
                    }
                }
                // SAFETY: the id belongs to this thread and was registered above.
                unsafe { UnregisterHotKey(null_mut(), HOTKEY_ID) };
            })?;
        registered
            .recv()
            .context("O serviço de atalhos não respondeu")?
            .context("O Windows recusou o atalho; escolha uma combinação livre")?;
        Ok((
            Self {
                stop,
                thread: Some(thread),
            },
            receiver,
        ))
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_F8;

    #[test]
    fn translates_chords_with_no_autorepeat_and_checks_voice_conflicts() {
        let voice = Input::parse("V").unwrap();
        assert_eq!(
            parse("CTRL+SHIFT+F8", voice).unwrap(),
            (MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT, VK_F8)
        );
        assert!(parse("CTRL+V", voice).is_err());
        assert!(parse("CTRL+CTRL+F8", voice).is_err());
        assert!(parse("Mouse4", voice).is_err());
    }
}
