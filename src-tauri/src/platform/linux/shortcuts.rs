use super::keyboard::Input;
use anyhow::{Context, Result, ensure};
use ashpd::{
    desktop::{Session, global_shortcuts::GlobalShortcuts},
    zbus::{
        Proxy,
        zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
    },
};
use futures_util::StreamExt;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    process::Command,
    sync::OnceLock,
    time::Duration,
};
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};
use xkbcommon::xkb;

pub struct Shortcut {
    pub id: String,
    pub label: String,
    pub trigger: String,
}

pub fn normalize(trigger: &str) -> Result<String> {
    if let Some(button) = Input::mouse(trigger.trim()) {
        return Ok(button.name());
    }
    let mut parts = trigger.split('+').map(str::trim).collect::<Vec<_>>();
    let key = parts.pop().unwrap_or_default();
    let sym = symbol(key);
    ensure!(
        sym.raw() != 0,
        "Tecla de atalho inválida; use uma tecla, um nome XKB ou Mouse1–Mouse8"
    );
    let key = xkb::keysym_get_name(lower_symbol(sym));
    let mut modifiers = HashSet::new();
    for part in parts {
        let name = part.to_ascii_uppercase();
        ensure!(
            matches!(name.as_str(), "CTRL" | "ALT" | "SHIFT" | "LOGO"),
            "Use CTRL, ALT, SHIFT ou LOGO como modificadores"
        );
        ensure!(modifiers.insert(name), "Modificador repetido");
    }
    ensure!(
        !(modifiers.len() == 2
            && modifiers.contains("CTRL")
            && modifiers.contains("ALT")
            && (1..=12).any(|number| key == format!("F{number}"))),
        "Ctrl+Alt+F1 a F12 são reservados para trocar de terminal no GNOME"
    );
    let mut canonical = ["CTRL", "ALT", "SHIFT", "LOGO"]
        .into_iter()
        .filter(|modifier| modifiers.contains(*modifier))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    canonical.push(key);
    Ok(canonical.join("+"))
}

fn symbol(key: &str) -> xkb::Keysym {
    let key = match key {
        "Enter" | "↵" => "Return",
        "Espaço" | "␣" => "space",
        key => key,
    };
    if key.chars().count() == 1 {
        return xkb::utf32_to_keysym(key.chars().next().unwrap_or_default() as u32);
    }
    if key.contains('\0') {
        return xkb::Keysym::new(0);
    }
    xkb::keysym_from_name(key, xkb::KEYSYM_CASE_INSENSITIVE)
}

fn lower_symbol(sym: xkb::Keysym) -> xkb::Keysym {
    match char::from_u32(xkb::keysym_to_utf32(sym)) {
        Some(character) if character.is_uppercase() => {
            xkb::utf32_to_keysym(character.to_lowercase().next().unwrap_or(character) as u32)
        }
        _ => sym,
    }
}

fn desktop_layouts() -> &'static (String, String) {
    static LAYOUTS: OnceLock<(String, String)> = OnceLock::new();
    LAYOUTS.get_or_init(|| {
        let Ok(output) = Command::new("gsettings")
            .args(["get", "org.gnome.desktop.input-sources", "sources"])
            .output()
        else {
            return (String::new(), String::new());
        };
        if !output.status.success() {
            return (String::new(), String::new());
        }
        let value = String::from_utf8_lossy(&output.stdout);
        let fields = value.split('\'').skip(1).step_by(2).collect::<Vec<_>>();
        let (layouts, variants): (Vec<_>, Vec<_>) = fields
            .chunks_exact(2)
            .filter(|pair| pair[0] == "xkb")
            .map(|pair| pair[1].split_once('+').unwrap_or((pair[1], "")))
            .unzip();
        (layouts.join(","), variants.join(","))
    })
}

thread_local! {
    static DESKTOP_KEYMAP: Option<xkb::Keymap> = {
        let (layouts, variants) = desktop_layouts();
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        xkb::Keymap::new_from_names(
            &context, "", "", layouts, variants, None, xkb::KEYMAP_COMPILE_NO_FLAGS,
        ).or_else(|| xkb::Keymap::new_from_names(
            &context, "", "", "", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS,
        ))
    };
}

pub fn conflicts(description: &str, voice: Input) -> bool {
    if let Input::Mouse(_) = voice {
        return Input::mouse(description) == Some(voice);
    }
    let Input::Key(code) = voice else {
        return false;
    };
    DESKTOP_KEYMAP.with(|keymap| {
        let Some(keymap) = keymap else {
            return false;
        };
        let keycode = xkb::Keycode::new(u32::from(code.0) + 8);
        let original = (0..keymap.num_layouts_for_key(keycode))
            .flat_map(|layout| {
                (0..keymap.num_levels_for_key(keycode, layout))
                    .flat_map(move |level| keymap.key_get_syms_by_level(keycode, layout, level))
            })
            .map(|sym| lower_symbol(*sym))
            .collect::<Vec<_>>();
        description
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '↵' | '␣')))
            .any(|token| {
                let sym = lower_symbol(symbol(token));
                sym.raw() != 0 && original.contains(&sym)
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserves_gnome_virtual_terminal_accelerators() {
        assert!(normalize("alt+ctrl+F8").is_err());
        assert!(normalize("CTRL+ALT+F12").is_err());
        assert_eq!(normalize("SHIFT+CTRL+f8").unwrap(), "CTRL+SHIFT+F8");
    }

    #[test]
    fn maps_mouse_and_extended_keys_and_rejects_voice_collisions() {
        assert_eq!(normalize("mouse5").unwrap(), "Mouse5");
        assert!(normalize("CTRL+Mouse5").is_err());
        assert_eq!(normalize("ALT+KP_1").unwrap(), "ALT+KP_1");
        assert_eq!(normalize("XF86AudioMute").unwrap(), "XF86AudioMute");
        assert_eq!(Input::parse("V"), Input::parse("KEY_V"));
        assert!(conflicts(
            "Pressione <Alt>v",
            Input::parse("KEY_V").unwrap()
        ));
        assert!(conflicts("Mouse4", Input::parse("Mouse4").unwrap()));
        assert!(!conflicts("Mouse5", Input::parse("Mouse4").unwrap()));
    }
}

type Properties = HashMap<String, OwnedValue>;
type PortalShortcuts = Vec<(String, Properties)>;

fn assigned(entries: PortalShortcuts, ids: &HashMap<String, String>) -> BTreeMap<String, String> {
    entries
        .into_iter()
        .filter_map(|(id, mut properties)| {
            let clip = ids.get(&id)?;
            let label = String::try_from(properties.remove("trigger_description")?).ok()?;
            (!label.trim().is_empty()).then(|| (clip.clone(), label))
        })
        .collect()
}

#[derive(Debug)]
pub enum Event {
    Press(String),
    Changed(BTreeMap<String, String>),
    Closed,
}

pub struct Shortcuts {
    session: Session<'static, GlobalShortcuts<'static>>,
    watch: JoinHandle<()>,
    pub accepted: BTreeMap<String, String>,
}

impl Shortcuts {
    pub async fn register(
        preferences: &[Shortcut],
    ) -> Result<(Self, mpsc::UnboundedReceiver<Event>)> {
        let portal = GlobalShortcuts::new()
            .await
            .context("Portal GlobalShortcuts indisponível")?;
        let session = portal
            .create_session()
            .await
            .context("Não foi possível criar a sessão de atalhos")?;
        let result = Self::bind(&portal, &session, preferences).await;
        match result {
            Ok((accepted, watch, rx)) => Ok((
                Self {
                    session,
                    watch,
                    accepted,
                },
                rx,
            )),
            Err(error) => {
                let _ = timeout(Duration::from_secs(2), session.close()).await;
                Err(error)
            }
        }
    }

    async fn bind(
        portal: &GlobalShortcuts<'static>,
        session: &Session<'static, GlobalShortcuts<'static>>,
        preferences: &[Shortcut],
    ) -> Result<(
        BTreeMap<String, String>,
        JoinHandle<()>,
        mpsc::UnboundedReceiver<Event>,
    )> {
        let mut ids = HashMap::new();
        let requested = preferences
            .iter()
            .map(|entry| {
                // The GNOME portal can remember the accelerator by ID across sessions.
                let portal_id = format!("{}-{}", entry.id, entry.trigger.replace('+', "_"));
                ids.insert(portal_id.clone(), entry.id.clone());
                (
                    portal_id,
                    HashMap::from([
                        ("description", Value::from(entry.label.as_str())),
                        ("preferred_trigger", Value::from(entry.trigger.as_str())),
                    ]),
                )
            })
            .collect::<Vec<_>>();
        let path = serde_json::to_value(session)?
            .as_str()
            .context("Sessão de atalhos inválida")?
            .to_owned();
        // One stream preserves ordering even when a press and release are already queued.
        let mut signals = portal.receive_all_signals().await?;
        let session_proxy = Proxy::new(
            portal.connection(),
            portal.destination().clone(),
            path.clone(),
            "org.freedesktop.portal.Session",
        )
        .await?;
        let mut closed = session_proxy.receive_signal("Closed").await?;
        // ashpd 0.12 makes trigger_description mandatory during deserialization.
        // GNOME can omit it for individual shortcuts, while accepting others.
        let token = format!("jmicro_{}", uuid::Uuid::new_v4().simple());
        let sender = portal
            .connection()
            .unique_name()
            .context("Conexão com o portal sem nome")?;
        let sender = sender.as_str().trim_start_matches(':').replace('.', "_");
        let expected = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
        let request = Proxy::new(
            portal.connection(),
            portal.destination().clone(),
            expected.clone(),
            "org.freedesktop.portal.Request",
        )
        .await?;
        let mut responses = request.receive_signal("Response").await?;
        let actual: OwnedObjectPath = portal
            .call(
                "BindShortcuts",
                &(
                    session,
                    &requested,
                    "",
                    HashMap::from([("handle_token", Value::from(token.as_str()))]),
                ),
            )
            .await?;
        ensure!(
            actual.as_str() == expected,
            "O portal retornou um caminho de solicitação inesperado"
        );
        let response = tokio::select! {
            response = responses.next() => response.context("Portal não retornou a atribuição dos atalhos")?,
            _ = closed.next() => anyhow::bail!("Sessão de atalhos encerrada durante o registro"),
        };
        let (code, mut results): (u32, Properties) = response.body().deserialize()?;
        ensure!(
            code == 0,
            "Registro de atalhos {} pelo desktop",
            if code == 1 { "cancelado" } else { "recusado" }
        );
        let accepted = if let Some(entries) = results.remove("shortcuts") {
            assigned(PortalShortcuts::try_from(entries)?, &ids)
        } else {
            BTreeMap::new()
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let watch = tokio::spawn(async move {
            let mut down = HashSet::new();
            loop {
                let signal = tokio::select! {
                    _ = closed.next() => break,
                    signal = signals.next() => match signal { Some(signal) => signal, None => break },
                };
                match signal.header().member().map(|member| member.as_str()) {
                    Some("Activated" | "Deactivated") => {
                        let body = signal.body();
                        let Ok((handle, id, _, _)) = body.deserialize::<(
                            ObjectPath<'_>,
                            String,
                            u64,
                            HashMap<String, OwnedValue>,
                        )>() else {
                            continue;
                        };
                        if handle.as_str() != path {
                            continue;
                        }
                        let Some(clip) = ids.get(&id) else {
                            continue;
                        };
                        if signal
                            .header()
                            .member()
                            .is_some_and(|m| m.as_str() == "Deactivated")
                        {
                            down.remove(&id);
                        } else if down.insert(id) && tx.send(Event::Press(clip.clone())).is_err() {
                            return;
                        }
                    }
                    Some("ShortcutsChanged") => {
                        let body = signal.body();
                        type Changed<'a> = (ObjectPath<'a>, PortalShortcuts);
                        let Ok((handle, entries)) = body.deserialize::<Changed<'_>>() else {
                            continue;
                        };
                        if handle.as_str() != path {
                            continue;
                        }
                        if tx.send(Event::Changed(assigned(entries, &ids))).is_err() {
                            return;
                        }
                    }
                    _ => {}
                }
            }
            let _ = tx.send(Event::Closed);
        });
        Ok((accepted, watch, rx))
    }

    pub async fn close(&self) -> Result<()> {
        timeout(Duration::from_secs(2), self.session.close()).await??;
        self.watch.abort();
        Ok(())
    }
}

impl Drop for Shortcuts {
    fn drop(&mut self) {
        self.watch.abort();
    }
}
