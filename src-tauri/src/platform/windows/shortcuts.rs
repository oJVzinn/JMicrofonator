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
        VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN,
    },
    WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_HOTKEY},
};

pub struct Hotkey {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn chord(accelerator: &str) -> Result<(u32, u16)> {
    let mut parts = accelerator.rsplit('+').map(str::trim);
    let Some(Input::Key(key)) = parts.next().and_then(Input::parse) else {
        bail!("Use uma tecla para o atalho global, como CTRL+SHIFT+F8");
    };
    ensure!(
        modifier_flag(key) == 0,
        "Combine o modificador com outra tecla"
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

fn modifier_flag(key: u16) -> u32 {
    match key {
        VK_LCONTROL | VK_RCONTROL => MOD_CONTROL,
        VK_LMENU | VK_RMENU => MOD_ALT,
        VK_LSHIFT | VK_RSHIFT => MOD_SHIFT,
        VK_LWIN | VK_RWIN => MOD_WIN,
        _ => 0,
    }
}

pub fn conflicts(accelerator: &str, voice: Input) -> bool {
    if matches!(voice, Input::Mouse(_)) {
        return Input::parse(accelerator) == Some(voice);
    }
    match (chord(accelerator), voice) {
        (Ok((flags, key)), Input::Key(voice)) => key == voice || flags & modifier_flag(voice) != 0,
        _ => false,
    }
}

fn parse(accelerator: &str, voice: Input) -> Result<(u32, u16)> {
    let binding = chord(accelerator)?;
    ensure!(
        !conflicts(accelerator, voice),
        "O controle de voz não pode ser usado nos atalhos"
    );
    Ok(binding)
}

impl Hotkey {
    pub fn register(
        accelerator: &str,
        voice: Input,
    ) -> Result<(Self, async_mpsc::UnboundedReceiver<()>)> {
        let binding = parse(accelerator, voice)?;
        let (worker, receiver, mut registrations) = Self::start(vec![(binding, ())])?;
        registrations
            .remove(0)
            .context("O Windows recusou o atalho; escolha uma combinação livre")?;
        Ok((worker, receiver))
    }

    fn start<T: Clone + Send + 'static>(
        bindings: Vec<((u32, u16), T)>,
    ) -> Result<(
        Self,
        async_mpsc::UnboundedReceiver<T>,
        Vec<std::io::Result<()>>,
    )> {
        ensure!(bindings.len() <= 0xbfff, "Atalhos demais para o Windows");
        let (ready, registered) = mpsc::sync_channel(1);
        let (events, receiver) = async_mpsc::unbounded_channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let thread = thread::Builder::new()
            .name("jmicrofonator-win-hotkey".into())
            .spawn(move || {
                let mut results = Vec::with_capacity(bindings.len());
                let mut active = Vec::with_capacity(bindings.len());
                for (index, ((flags, key), _)) in bindings.iter().enumerate() {
                    let id = (index + 1) as i32;
                    // SAFETY: Registration with a null window belongs to this thread.
                    if unsafe { RegisterHotKey(null_mut(), id, *flags, u32::from(*key)) } == 0 {
                        results.push(Err(std::io::Error::last_os_error()));
                    } else {
                        active.push(id);
                        results.push(Ok(()));
                    }
                }
                if ready.send(results).is_ok() {
                    let mut message = MSG::default();
                    while !stopping.load(Ordering::Acquire) {
                        // SAFETY: message points to an initialized MSG on the registering thread.
                        if unsafe {
                            PeekMessageW(&mut message, null_mut(), WM_HOTKEY, WM_HOTKEY, PM_REMOVE)
                        } != 0
                        {
                            if let Some((_, event)) = message
                                .wParam
                                .checked_sub(1)
                                .and_then(|index| bindings.get(index))
                            {
                                if events.send(event.clone()).is_err() {
                                    break;
                                }
                            }
                        } else {
                            thread::park_timeout(Duration::from_millis(8));
                        }
                    }
                }
                for id in active {
                    // SAFETY: Each id was successfully registered on this thread.
                    unsafe { UnregisterHotKey(null_mut(), id) };
                }
            })?;
        let results = registered
            .recv()
            .context("O serviço de atalhos não respondeu")?;
        Ok((
            Self {
                stop,
                thread: Some(thread),
            },
            receiver,
            results,
        ))
    }
}

#[cfg(feature = "desktop")]
mod desktop {
    use super::*;
    use std::collections::{BTreeMap, HashSet};

    pub struct Shortcut {
        pub id: String,
        pub label: String,
        pub trigger: String,
    }

    #[derive(Clone)]
    pub enum Event {
        Press(String),
    }

    pub struct Shortcuts {
        _worker: Hotkey,
        pub accepted: BTreeMap<String, String>,
        pub refused: Vec<String>,
    }

    pub fn normalize(trigger: &str) -> Result<String> {
        if let Some(Input::Mouse(button)) = Input::parse(trigger) {
            return Ok(format!("Mouse{button}"));
        }
        let (flags, _) = chord(trigger)?;
        let mut parts = Vec::new();
        for (flag, name) in [
            (MOD_CONTROL, "CTRL"),
            (MOD_ALT, "ALT"),
            (MOD_SHIFT, "SHIFT"),
            (MOD_WIN, "LOGO"),
        ] {
            if flags & flag != 0 {
                parts.push(name.into());
            }
        }
        let key = trigger
            .rsplit('+')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_uppercase();
        parts.push(key.strip_prefix("KEY_").unwrap_or(&key).to_owned());
        Ok(parts.join("+"))
    }

    pub fn same(first: &str, second: &str) -> bool {
        if let Some(mouse @ Input::Mouse(_)) = Input::parse(first) {
            return Input::parse(second) == Some(mouse);
        }
        chord(first).is_ok_and(|binding| chord(second).is_ok_and(|other| binding == other))
    }

    impl Shortcuts {
        pub async fn register(
            preferences: Vec<Shortcut>,
        ) -> Result<(Self, async_mpsc::UnboundedReceiver<Event>)> {
            tokio::task::spawn_blocking(move || {
                let mut seen = HashSet::new();
                let mut entries = Vec::new();
                let mut bindings = Vec::new();
                let mut refused = Vec::new();
                for entry in preferences {
                    let binding = chord(&entry.trigger)?;
                    if seen.insert(binding) {
                        bindings.push((binding, Event::Press(entry.id.clone())));
                        entries.push(entry);
                    } else {
                        refused.push(entry.label);
                    }
                }
                let (worker, events, registrations) = Hotkey::start(bindings)?;
                let mut accepted = BTreeMap::new();
                for (entry, result) in entries.into_iter().zip(registrations) {
                    if result.is_ok() {
                        accepted.insert(entry.id, entry.trigger);
                    } else {
                        refused.push(entry.label);
                    }
                }
                Ok((
                    Self {
                        _worker: worker,
                        accepted,
                        refused,
                    },
                    events,
                ))
            })
            .await?
        }
    }
}

#[cfg(feature = "desktop")]
pub use desktop::{Event, Shortcut, Shortcuts, normalize, same};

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
        assert_eq!(
            parse("SHIFT+CTRL+KEY_F8", voice).unwrap(),
            (MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT, VK_F8)
        );
        assert!(conflicts(
            "SHIFT+F8",
            Input::parse("KEY_RIGHTSHIFT").unwrap()
        ));
        assert_eq!(Input::parse("KEY_V"), Some(voice));
    }
}
