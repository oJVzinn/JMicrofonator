use anyhow::{Result, bail, ensure};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

pub(super) const VOICE_MOUSE_EVENT: usize = 0x4A4D_4943;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Key(u16),
    Mouse(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Keyboard,
    Pointer,
}

impl Input {
    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_uppercase();
        if let Some(button) = name.strip_prefix("MOUSE") {
            let button = button.parse().ok()?;
            return (1..=5).contains(&button).then_some(Self::Mouse(button));
        }
        let name = name.strip_prefix("KEY_").unwrap_or(&name);
        let key = match name {
            "ESC" | "ESCAPE" => VK_ESCAPE,
            "SPACE" => VK_SPACE,
            "TAB" => VK_TAB,
            "RETURN" | "ENTER" => VK_RETURN,
            "BACKSPACE" => VK_BACK,
            "UP" | "ARROWUP" => VK_UP,
            "DOWN" | "ARROWDOWN" => VK_DOWN,
            "LEFT" | "ARROWLEFT" => VK_LEFT,
            "RIGHT" | "ARROWRIGHT" => VK_RIGHT,
            "PAGE_UP" | "PAGEUP" => VK_PRIOR,
            "PAGE_DOWN" | "PAGEDOWN" => VK_NEXT,
            "HOME" => VK_HOME,
            "END" => VK_END,
            "INSERT" => VK_INSERT,
            "DELETE" => VK_DELETE,
            "CAPS_LOCK" | "CAPSLOCK" => VK_CAPITAL,
            "NUM_LOCK" | "NUMLOCK" => VK_NUMLOCK,
            "SCROLL_LOCK" | "SCROLLLOCK" => VK_SCROLL,
            "PAUSE" => VK_PAUSE,
            "SYSRQ" | "PRINT" => VK_SNAPSHOT,
            "COMPOSE" | "MENU" => VK_APPS,
            "LEFTSHIFT" => VK_LSHIFT,
            "RIGHTSHIFT" => VK_RSHIFT,
            "LEFTCTRL" => VK_LCONTROL,
            "RIGHTCTRL" => VK_RCONTROL,
            "LEFTALT" => VK_LMENU,
            "RIGHTALT" => VK_RMENU,
            "LEFTMETA" => VK_LWIN,
            "RIGHTMETA" => VK_RWIN,
            "GRAVE" => VK_OEM_3,
            "MINUS" => VK_OEM_MINUS,
            "EQUAL" => VK_OEM_PLUS,
            "LEFTBRACE" => VK_OEM_4,
            "RIGHTBRACE" => VK_OEM_6,
            "BACKSLASH" => VK_OEM_5,
            "SEMICOLON" => VK_OEM_1,
            "APOSTROPHE" => VK_OEM_7,
            "COMMA" => VK_OEM_COMMA,
            "DOT" => VK_OEM_PERIOD,
            "SLASH" => VK_OEM_2,
            "102ND" => VK_OEM_102,
            "KPPLUS" | "KP_ADD" => VK_ADD,
            "KPMINUS" | "KP_SUBTRACT" => VK_SUBTRACT,
            "KPASTERISK" | "KP_MULTIPLY" => VK_MULTIPLY,
            "KPSLASH" | "KP_DIVIDE" => VK_DIVIDE,
            "KPDOT" | "KPCOMMA" | "KP_DECIMAL" => VK_DECIMAL,
            "MUTE" => VK_VOLUME_MUTE,
            "VOLUMEDOWN" => VK_VOLUME_DOWN,
            "VOLUMEUP" => VK_VOLUME_UP,
            "PLAYPAUSE" => VK_MEDIA_PLAY_PAUSE,
            "STOPCD" => VK_MEDIA_STOP,
            "NEXTSONG" => VK_MEDIA_NEXT_TRACK,
            "PREVIOUSSONG" => VK_MEDIA_PREV_TRACK,
            _ => match name.as_bytes() {
                [byte] if byte.is_ascii_alphanumeric() => u16::from(*byte),
                _ => {
                    if let Some(n) = name
                        .strip_prefix('F')
                        .and_then(|value| value.parse::<u16>().ok())
                    {
                        if (1..=24).contains(&n) {
                            return Some(Self::Key(VK_F1 + n - 1));
                        }
                    }
                    let n = name
                        .strip_prefix("KP")?
                        .trim_start_matches('_')
                        .parse::<u16>()
                        .ok()?;
                    return (0..=9).contains(&n).then_some(Self::Key(VK_NUMPAD0 + n));
                }
            },
        };
        Some(Self::Key(key))
    }

    pub fn device(self) -> Device {
        match self {
            Self::Key(_) => Device::Keyboard,
            Self::Mouse(_) => Device::Pointer,
        }
    }
}

pub struct VoicePermission;

impl VoicePermission {
    pub fn restore(&self, _input: Input) -> Result<Option<String>> {
        Ok(None)
    }

    pub fn replace(&self, _input: Input, _token: Option<&str>) -> Result<()> {
        Ok(())
    }
}

pub struct Keyboard(Device);

impl Keyboard {
    pub async fn open(
        device: Device,
        _restore_token: Option<&str>,
        _persist: bool,
        _on_closed: impl FnOnce() + Send + 'static,
    ) -> Result<(Self, Option<String>)> {
        // SendInput is scoped to the current interactive desktop.
        Ok((Self(device), None))
    }

    pub fn supports(&self, input: Input) -> bool {
        self.0 == input.device()
    }

    pub async fn send(&self, input: Input, pressed: bool) -> Result<()> {
        ensure!(self.supports(input), "Dispositivo de voz incorreto");
        let event = match input {
            Input::Key(key) => keyboard_event(key, pressed),
            Input::Mouse(button) => mouse_event(button, pressed)?,
        };
        // SAFETY: event holds one initialized INPUT with the union variant
        // selected by its type. The pointer is valid for the duration of SendInput.
        let sent = unsafe { SendInput(1, &event, size_of::<INPUT>() as i32) };
        ensure!(
            sent == 1,
            "O Windows não aceitou o evento de voz. Verifique se o jogo está aberto com o mesmo nível de privilégio"
        );
        Ok(())
    }

    pub async fn close(&self) -> Result<()> {
        Ok(())
    }
}

fn keyboard_event(key: u16, pressed: bool) -> INPUT {
    // SAFETY: MapVirtualKeyW receives only integer keyboard identifiers.
    let scan = unsafe { MapVirtualKeyW(u32::from(key), MAPVK_VK_TO_VSC_EX) };
    let release = if pressed { 0 } else { KEYEVENTF_KEYUP };
    let (virtual_key, scan, flags) = match scan >> 8 {
        0xe0 => (0, scan as u8, KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY),
        0 if scan != 0 => (0, scan as u8, KEYEVENTF_SCANCODE),
        _ => (key, 0, 0),
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: virtual_key,
                wScan: u16::from(scan),
                dwFlags: flags | release,
                ..Default::default()
            },
        },
    }
}

fn mouse_event(button: u8, pressed: bool) -> Result<INPUT> {
    let (down, up, data) = match button {
        1 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
        2 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
        3 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
        4 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
        5 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
        _ => bail!("O Windows não reconhece esse botão de mouse"),
    };
    Ok(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: data,
                dwFlags: if pressed { down } else { up },
                dwExtraInfo: VOICE_MOUSE_EVENT,
                ..Default::default()
            },
        },
    })
}
