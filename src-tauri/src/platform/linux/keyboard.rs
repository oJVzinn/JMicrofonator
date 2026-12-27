use anyhow::{Context, Result, ensure};
use ashpd::desktop::{
    PersistMode, Session,
    remote_desktop::{DeviceType, KeyState, RemoteDesktop},
};
use evdev::KeyCode;
use futures_util::StreamExt;
use std::{sync::Arc, time::Duration};
use tokio::{sync::oneshot, task::JoinHandle, time::timeout};

const LEGACY_KEYS: &[(&str, u16)] = &[
    ("A", 30),
    ("B", 48),
    ("C", 46),
    ("D", 32),
    ("E", 18),
    ("F", 33),
    ("G", 34),
    ("H", 35),
    ("I", 23),
    ("J", 36),
    ("K", 37),
    ("L", 38),
    ("M", 50),
    ("N", 49),
    ("O", 24),
    ("P", 25),
    ("Q", 16),
    ("R", 19),
    ("S", 31),
    ("T", 20),
    ("U", 22),
    ("V", 47),
    ("W", 17),
    ("X", 45),
    ("Y", 21),
    ("Z", 44),
    ("0", 11),
    ("1", 2),
    ("2", 3),
    ("3", 4),
    ("4", 5),
    ("5", 6),
    ("6", 7),
    ("7", 8),
    ("8", 9),
    ("9", 10),
    ("F1", 59),
    ("F2", 60),
    ("F3", 61),
    ("F4", 62),
    ("F5", 63),
    ("F6", 64),
    ("F7", 65),
    ("F8", 66),
    ("F9", 67),
    ("F10", 68),
    ("F11", 87),
    ("F12", 88),
    ("Space", 57),
    ("Tab", 15),
    ("Return", 28),
    ("Caps_Lock", 58),
    ("Insert", 110),
    ("Delete", 111),
    ("Home", 102),
    ("End", 107),
    ("Page_Up", 104),
    ("Page_Down", 109),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    Key(KeyCode),
    Mouse(u16),
}

impl Input {
    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim();
        if let Some(button) = Self::mouse(name) {
            return Some(button);
        }
        let key = LEGACY_KEYS
            .iter()
            .find(|(legacy, _)| legacy.eq_ignore_ascii_case(name))
            .map(|(_, code)| KeyCode(*code))
            .or_else(|| {
                let key = name.to_ascii_uppercase();
                key.starts_with("KEY_").then(|| key.parse().ok()).flatten()
            })?;
        Some(Self::Key(key))
    }

    pub fn mouse(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        let number = name.strip_prefix("mouse")?.parse::<u16>().ok()?;
        (1..=8)
            .contains(&number)
            .then(|| Self::Mouse(0x10f + number))
    }

    pub fn name(self) -> String {
        match self {
            Self::Key(code) => format!("{code:?}"),
            Self::Mouse(code) => format!("Mouse{}", code - 0x10f),
        }
    }

    pub fn device(self) -> DeviceType {
        match self {
            Self::Key(_) => DeviceType::Keyboard,
            Self::Mouse(_) => DeviceType::Pointer,
        }
    }
}

type DesktopSession = Session<'static, RemoteDesktop<'static>>;

pub struct Keyboard {
    desktop: RemoteDesktop<'static>,
    session: Arc<DesktopSession>,
    watch: JoinHandle<()>,
    device: DeviceType,
}

impl Keyboard {
    pub async fn open(
        device: DeviceType,
        on_closed: impl FnOnce() + Send + 'static,
    ) -> Result<Self> {
        let desktop = RemoteDesktop::new()
            .await
            .context("Portal de controle indisponível")?;
        ensure!(
            desktop.available_device_types().await?.contains(device),
            "O portal não oferece o dispositivo solicitado"
        );
        let session = Arc::new(desktop.create_session().await?);
        let watched = session.clone();
        let (tx, rx) = oneshot::channel();
        let watch = tokio::spawn(async move {
            match watched.receive_closed().await {
                Ok(stream) => {
                    let _ = tx.send(Ok(()));
                    futures_util::pin_mut!(stream);
                    stream.next().await;
                    on_closed();
                }
                Err(error) => {
                    let _ = tx.send(Err(error));
                }
            }
        });
        let keyboard = Self {
            desktop,
            session,
            watch,
            device,
        };
        let result = async {
            rx.await??;
            keyboard
                .desktop
                .select_devices(&keyboard.session, device.into(), None, PersistMode::DoNot)
                .await?
                .response()?;
            let selected = keyboard
                .desktop
                .start(&keyboard.session, None)
                .await?
                .response()?;
            ensure!(
                selected.devices().contains(device),
                "O acesso ao dispositivo não foi concedido"
            );
            Ok(())
        }
        .await;
        if let Err(error) = result {
            let _ = keyboard.close().await;
            return Err(error);
        }
        Ok(keyboard)
    }

    pub fn supports(&self, input: Input) -> bool {
        self.device == input.device()
    }

    pub async fn send(&self, input: Input, pressed: bool) -> Result<()> {
        ensure!(
            self.supports(input),
            "Autorize o dispositivo de voz selecionado"
        );
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        timeout(Duration::from_secs(2), async {
            match input {
                Input::Key(code) => {
                    self.desktop
                        .notify_keyboard_keycode(&self.session, i32::from(code.0), state)
                        .await
                }
                Input::Mouse(code) => {
                    self.desktop
                        .notify_pointer_button(&self.session, i32::from(code), state)
                        .await
                }
            }
        })
        .await
        .context("O portal não respondeu ao evento do dispositivo de voz")??;
        Ok(())
    }

    pub async fn close(&self) -> Result<()> {
        self.watch.abort();
        timeout(Duration::from_secs(2), self.session.close()).await??;
        Ok(())
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        self.watch.abort();
    }
}
