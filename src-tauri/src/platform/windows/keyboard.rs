use anyhow::{Result, bail, ensure};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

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
        let key = match name.as_str() {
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
            "KP_ADD" => VK_ADD,
            "KP_SUBTRACT" => VK_SUBTRACT,
            "KP_MULTIPLY" => VK_MULTIPLY,
            "KP_DIVIDE" => VK_DIVIDE,
            "KP_DECIMAL" => VK_DECIMAL,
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
                    let n = name.strip_prefix("KP_")?.parse::<u16>().ok()?;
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
        // The Windows prototype is explicitly started by the user. SendInput is
        // scoped to the current interactive desktop and does not require a portal.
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
                ..Default::default()
            },
        },
    })
}
