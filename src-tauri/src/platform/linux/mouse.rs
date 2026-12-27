use super::keyboard::Input;
use anyhow::{Context, Result, ensure};
use evdev::{Device, EventStream, EventSummary, KeyCode};
use serde::Serialize;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const GRANT_HELPER: &str = "/usr/libexec/jmicrofonator-mouse-access";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MouseDevice {
    pub id: String,
    #[serde(rename = "available")]
    readable: bool,
    persistent: bool,
    persistence_available: bool,
}

fn paths() -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for directory in ["/dev/input/by-id", "/dev/input/by-path"] {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        let mut aliases = entries
            .flatten()
            .map(|entry| entry.path())
            .collect::<Vec<_>>();
        aliases.sort();
        for path in aliases {
            if !path.to_string_lossy().ends_with("-event-mouse") {
                continue;
            }
            let Ok(target) = path.canonicalize() else {
                continue;
            };
            if target.parent() != Some(Path::new("/dev/input"))
                || !target
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("event"))
            {
                continue;
            }
            if seen.insert(target) {
                found.push(path);
            }
        }
    }
    found
}

pub fn devices() -> Vec<MouseDevice> {
    let uid = nix::unistd::getuid();
    let rule = fs::read_to_string(format!(
        "/etc/udev/rules.d/99-jmicrofonator-mouse-{uid}.rules"
    ))
    .ok();
    let persistent_path = rule
        .as_deref()
        .and_then(|rule| rule.lines().next())
        .and_then(|header| header.strip_prefix("# JMicrofonator: "));
    let persistence_available = Path::new(GRANT_HELPER).is_file();
    paths()
        .into_iter()
        .map(|path| {
            let readable = fs::File::open(&path).is_ok();
            let id = path.to_string_lossy().into_owned();
            MouseDevice {
                persistent: persistent_path == Some(&id),
                id,
                readable,
                persistence_available,
            }
        })
        .collect()
}

pub fn grant_read(id: &str) -> Result<()> {
    let path = mouse_path(id)?;
    let mut command = Command::new("/usr/bin/pkexec");
    command.arg("--disable-internal-agent");
    if Path::new(GRANT_HELPER).is_file() {
        command.arg(GRANT_HELPER).arg(&path);
    } else if fs::File::open(&path).is_ok() {
        return Ok(());
    } else {
        let uid = nix::unistd::getuid();
        command
            .args(["/usr/bin/setfacl", "-m"])
            .arg(format!("u:{uid}:r--"))
            .arg("--")
            .arg(&path);
    }
    let request = command
        .output()
        .context("Não foi possível abrir a autorização administrativa do Ubuntu")?;
    ensure!(
        request.status.code() != Some(126),
        "Permissão de leitura cancelada"
    );
    ensure!(
        request.status.success(),
        "Não foi possível conceder leitura ao mouse: {}",
        String::from_utf8_lossy(&request.stderr).trim()
    );
    fs::File::open(&path).context("A leitura do dispositivo continua indisponível")?;
    Ok(())
}

fn mouse_path(id: &str) -> Result<PathBuf> {
    paths()
        .into_iter()
        .find(|path| path == Path::new(id))
        .context("Mouse selecionado indisponível")
}

pub struct Mouse {
    stream: EventStream,
    pub buttons: Vec<String>,
    down: HashSet<KeyCode>,
}

impl Mouse {
    pub fn open(id: &str) -> Result<Self> {
        let path = mouse_path(id)?;
        let file = fs::File::open(&path).with_context(|| {
            format!("Não foi possível ler o mouse {id}. Use Permitir leitura em Configurações")
        })?;
        let device = Device::from_fd(file.into()).context("Dispositivo de mouse inválido")?;
        let keys = device
            .supported_keys()
            .context("Dispositivo não possui botões de mouse")?;
        let buttons = (0x110..=0x117)
            .filter(|code| keys.contains(KeyCode(*code)))
            .map(|code| Input::Mouse(code).name())
            .collect::<Vec<_>>();
        ensure!(
            !buttons.is_empty(),
            "Dispositivo não possui botões de mouse"
        );
        let down = device
            .get_key_state()?
            .iter()
            .filter(|key| (0x110..=0x117).contains(&key.0))
            .collect();
        Ok(Self {
            stream: device.into_event_stream()?,
            buttons,
            down,
        })
    }

    pub async fn next_press(&mut self) -> Result<String> {
        loop {
            let event = self
                .stream
                .next_event()
                .await
                .context("Leitura do mouse interrompida")?;
            let EventSummary::Key(_, key, value) = event.destructure() else {
                continue;
            };
            if !(0x110..=0x117).contains(&key.0) {
                continue;
            }
            if value == 0 {
                self.down.remove(&key);
            } else if value == 1 && self.down.insert(key) {
                return Ok(Input::Mouse(key.0).name());
            }
        }
    }
}
