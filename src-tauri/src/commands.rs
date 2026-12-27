#[cfg(target_os = "linux")]
use crate::platform::linux::{
    audio::{Audio, Microphone},
    keyboard::{Input, VoicePermission},
    mouse::{self, Mouse, MouseDevice},
    shortcuts::{self, Event, Shortcut, Shortcuts},
};
#[cfg(target_os = "windows")]
use crate::platform::windows::{
    audio::{self, Audio},
    keyboard::Input,
    shortcuts::{self, Event, Shortcut, Shortcuts},
};
use crate::{
    library::{Catalog, Library, Settings},
    playback::{Player, Status, VoiceSettings},
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, State, WindowEvent,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
#[cfg(target_os = "linux")]
use tokio::sync::OnceCell;
use tokio::sync::{Mutex, broadcast, oneshot};

#[cfg(target_os = "linux")]
const APP_ID: &str = "io.github.jmicrofonator.JMicrofonator";

#[derive(Clone, Default, Serialize)]
struct ShortcutStatus {
    epoch: u64,
    phase: &'static str,
    assigned: BTreeMap<String, String>,
    verified: HashSet<String>,
    blocked: HashSet<String>,
    message: Option<String>,
}

#[derive(Clone, Default, Serialize)]
struct MouseStatus {
    epoch: u64,
    buttons: Vec<String>,
    message: Option<String>,
}

enum Trigger {
    Window,
    Global(u64),
    Mouse(u64),
}

#[derive(Serialize)]
struct Snapshot {
    windows: bool,
    catalog: Catalog,
    playback: Status,
    shortcuts: ShortcutStatus,
    mouse: MouseStatus,
    audio: Result<(), String>,
}

struct Service {
    app: AppHandle,
    library: Arc<StdMutex<Library>>,
    audio: Audio,
    player: Arc<Player>,
    #[cfg(target_os = "linux")]
    voice_permission: VoicePermission,
    operations: Mutex<()>,
    shortcut_status: Mutex<ShortcutStatus>,
    #[cfg(target_os = "linux")]
    portal: OnceCell<()>,
    registration: Mutex<Option<Shortcuts>>,
    mouse_status: Mutex<MouseStatus>,
    mouse_cancel: Mutex<Option<oneshot::Sender<()>>>,
    mouse_capture: broadcast::Sender<String>,
    audio_status: Mutex<Result<(), String>>,
    quitting: AtomicBool,
    exit_ready: AtomicBool,
}

fn human(error: impl std::fmt::Display) -> String {
    format!("{error:#}")
}

fn keyboard_shortcut(trigger: &str) -> bool {
    #[cfg(target_os = "linux")]
    if Input::mouse(trigger).is_some() {
        return false;
    }
    #[cfg(target_os = "windows")]
    if matches!(Input::parse(trigger), Some(Input::Mouse(_))) {
        return false;
    }
    !trigger.is_empty()
}

fn same_shortcut(first: &str, normalized: &str) -> bool {
    #[cfg(target_os = "linux")]
    return shortcuts::normalize(first).is_ok_and(|trigger| trigger == normalized);
    #[cfg(target_os = "windows")]
    return shortcuts::same(first, normalized);
}

impl Service {
    fn catalog(&self) -> Catalog {
        self.library.lock().expect("catálogo").catalog.clone()
    }

    #[cfg(target_os = "linux")]
    async fn registered(&self) -> Result<()> {
        self.portal.get_or_try_init(|| ashpd::register_host_app(APP_ID.try_into().expect("ID do app")))
            .await.context("Não foi possível identificar o JMicrofonator no portal. Confira o arquivo .desktop")?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    async fn authorize_voice(&self, only_restore: bool) -> Result<()> {
        let input =
            Input::parse(&self.catalog().settings.voice_key).context("Controle de voz inválido")?;
        if only_restore && self.voice_permission.restore(input)?.is_none() {
            return Ok(());
        }
        self.registered().await?;
        let current = Input::parse(&self.catalog().settings.voice_key);
        if current.is_some_and(|current| current.device() == input.device()) {
            self.player
                .authorize(input, Some(&self.voice_permission), only_restore)
                .await?;
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    async fn authorize_voice(&self, _only_restore: bool) -> Result<()> {
        let input =
            Input::parse(&self.catalog().settings.voice_key).context("Controle de voz inválido")?;
        self.player.authorize(input, None, false).await
    }

    async fn trigger(&self, selection: String, source: Trigger) -> Result<()> {
        let _operation = self.operations.lock().await;
        ensure!(
            !self.quitting.load(Ordering::Acquire),
            "O aplicativo está encerrando"
        );
        if let Trigger::Mouse(epoch) = source {
            let status = self.mouse_status.lock().await;
            if status.epoch != epoch || !status.buttons.contains(&selection) {
                return Ok(());
            }
            if self
                .app
                .get_webview_window("main")
                .is_some_and(|window| window.is_focused().unwrap_or(false))
            {
                // WebKit can consume side buttons as navigation. Use evdev for
                // those buttons while the capture field has a listener.
                if !matches!(selection.as_str(), "Mouse1" | "Mouse2" | "Mouse3") {
                    let _ = self.mouse_capture.send(selection);
                }
                return Ok(());
            }
        }
        let (clip, settings, path) = {
            let library = self.library.lock().expect("catálogo");
            let clip = library.catalog.clips.iter().find(|clip| match source {
                Trigger::Mouse(_) => same_shortcut(&clip.shortcut, &selection),
                _ => clip.id == selection,
            });
            let Some(clip) = clip else {
                if matches!(source, Trigger::Window) {
                    anyhow::bail!("Clipe não encontrado");
                }
                return Ok(());
            };
            (
                clip.clone(),
                library.catalog.settings.clone(),
                library.path(clip),
            )
        };
        let voice = Input::parse(&settings.voice_key).context("Controle de voz inválido")?;
        if shortcuts::conflicts(&clip.shortcut, voice) && !matches!(source, Trigger::Window) {
            return Ok(());
        }
        if let Trigger::Global(epoch) = source {
            let shortcuts = self.shortcut_status.lock().await;
            if shortcuts.epoch != epoch
                || !shortcuts
                    .assigned
                    .get(&clip.id)
                    .is_some_and(|label| !shortcuts::conflicts(label, voice))
            {
                return Ok(());
            }
        }
        #[cfg(target_os = "windows")]
        {
            if let Err(error) = &*self.audio_status.lock().await {
                anyhow::bail!("{error}");
            }
        }
        self.player
            .toggle(
                clip.id,
                path,
                clip.volume,
                VoiceSettings {
                    key: settings.voice_key,
                    delay_ms: settings.delay_ms,
                },
                if matches!(source, Trigger::Window) {
                    settings.focus_ms
                } else {
                    0
                },
            )
            .await
    }

    #[cfg(target_os = "windows")]
    async fn refresh_windows_mouse(self: &Arc<Self>) {
        use crate::platform::windows::mouse::Mouse;
        let mut cancel = self.mouse_cancel.lock().await;
        if let Some(stop) = cancel.take() {
            let _ = stop.send(());
        }
        let mut status = self.mouse_status.lock().await;
        *status = MouseStatus {
            epoch: status.epoch + 1,
            ..Default::default()
        };
        match Mouse::open() {
            Ok((mouse, mut events)) => {
                status.buttons = (1..=5).map(|button| format!("Mouse{button}")).collect();
                let epoch = status.epoch;
                let (stop, mut stopped) = oneshot::channel();
                *cancel = Some(stop);
                let service = self.clone();
                tauri::async_runtime::spawn(async move {
                    let _mouse = mouse;
                    loop {
                        let button = tokio::select! {
                            biased;
                            _ = &mut stopped => return,
                            event = events.recv() => event,
                        };
                        let Some(button) = button else { return };
                        if let Err(error) = service
                            .trigger(format!("Mouse{button}"), Trigger::Mouse(epoch))
                            .await
                        {
                            let _ = service.app.emit("notice", human(error));
                        }
                    }
                });
            }
            Err(error) => status.message = Some(human(error)),
        }
        let _ = self.app.emit("mouse-status", &*status);
    }

    async fn refresh_shortcuts(self: &Arc<Self>) {
        let mut entries = Vec::new();
        let mut invalid = Vec::new();
        for clip in self.catalog().clips {
            if !keyboard_shortcut(&clip.shortcut) {
                continue;
            }
            match shortcuts::normalize(&clip.shortcut) {
                Ok(trigger) => entries.push(Shortcut {
                    id: clip.id,
                    label: clip.name,
                    trigger,
                }),
                Err(_) => invalid.push(clip.name),
            }
        }
        let warning = (!invalid.is_empty()).then(|| {
            format!(
                "Atalhos inválidos ou reservados desativados: {}. Edite esses clipes.",
                invalid.join(", ")
            )
        });
        let epoch = {
            let mut status = self.shortcut_status.lock().await;
            status.epoch += 1;
            status.phase = "pending";
            status.assigned.clear();
            status.verified.clear();
            status.blocked.clear();
            status.message = warning.clone();
            let _ = self.app.emit("shortcuts", &*status);
            status.epoch
        };
        let service = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut registration = service.registration.lock().await;
            if !service.current(epoch).await {
                return;
            }
            #[cfg(target_os = "linux")]
            if let Some(previous) = registration.as_ref() {
                if let Err(error) = previous.close().await {
                    service
                        .update_shortcuts(
                            epoch,
                            "error",
                            BTreeMap::new(),
                            Some(format!(
                                "A sessão anterior de atalhos não pôde ser encerrada: {error:#}"
                            )),
                        )
                        .await;
                    return;
                }
                *registration = None;
            }
            #[cfg(target_os = "windows")]
            drop(registration.take());
            if entries.is_empty() {
                service
                    .update_shortcuts(epoch, "idle", BTreeMap::new(), warning)
                    .await;
                return;
            }
            #[cfg(target_os = "linux")]
            let result = async {
                service.registered().await?;
                Shortcuts::register(&entries).await
            }
            .await;
            #[cfg(target_os = "windows")]
            let result = Shortcuts::register(entries).await;
            match result {
                Err(error) => {
                    service
                        .update_shortcuts(epoch, "error", BTreeMap::new(), Some(human(error)))
                        .await
                }
                Ok((session, mut events)) => {
                    if !service.current(epoch).await {
                        #[cfg(target_os = "linux")]
                        let _ = session.close().await;
                        return;
                    }
                    #[cfg(target_os = "windows")]
                    let warning = if session.refused.is_empty() {
                        warning
                    } else {
                        let refused = format!(
                            "O Windows recusou os atalhos de: {}. Escolha combinações livres.",
                            session.refused.join(", ")
                        );
                        Some(warning.map_or_else(
                            || refused.clone(),
                            |message| format!("{message} {refused}"),
                        ))
                    };
                    service
                        .update_shortcuts(epoch, "ready", session.accepted.clone(), warning.clone())
                        .await;
                    *registration = Some(session);
                    drop(registration);
                    while let Some(event) = events.recv().await {
                        if !service.current(epoch).await {
                            break;
                        }
                        match event {
                            Event::Press(id) => {
                                service.verify_shortcut(epoch, &id).await;
                                if let Err(error) =
                                    service.trigger(id, Trigger::Global(epoch)).await
                                {
                                    let _ = service.app.emit("notice", human(error));
                                }
                            }
                            #[cfg(target_os = "linux")]
                            Event::Changed(assigned) => {
                                service
                                    .update_shortcuts(epoch, "ready", assigned, warning.clone())
                                    .await
                            }
                            #[cfg(target_os = "linux")]
                            Event::Closed => {
                                // Release the dead handle so the next registration can retry.
                                let mut registration = service.registration.lock().await;
                                if service.current(epoch).await {
                                    *registration = None;
                                }
                                service.update_shortcuts(epoch, "error", BTreeMap::new(), Some("Sessão de atalhos encerrada. Registre os atalhos novamente.".into())).await;
                                break;
                            }
                        }
                    }
                }
            }
        });
    }

    async fn current(&self, epoch: u64) -> bool {
        !self.quitting.load(Ordering::Acquire) && self.shortcut_status.lock().await.epoch == epoch
    }

    async fn update_shortcuts(
        &self,
        epoch: u64,
        phase: &'static str,
        assigned: BTreeMap<String, String>,
        message: Option<String>,
    ) {
        let voice = Input::parse(&self.catalog().settings.voice_key);
        let blocked = assigned
            .iter()
            .filter(|(_, trigger)| voice.is_some_and(|input| shortcuts::conflicts(trigger, input)))
            .map(|(id, _)| id.clone())
            .collect();
        let mut status = self.shortcut_status.lock().await;
        if status.epoch == epoch {
            let verified = status
                .verified
                .iter()
                .filter(|id| assigned.get(*id) == status.assigned.get(*id))
                .cloned()
                .collect();
            *status = ShortcutStatus {
                epoch,
                phase,
                assigned,
                verified,
                blocked,
                message,
            };
            let _ = self.app.emit("shortcuts", &*status);
        }
    }

    #[cfg(target_os = "linux")]
    async fn refresh_mouse(self: &Arc<Self>, device: Option<String>) {
        let mut cancel = self.mouse_cancel.lock().await;
        if let Some(stop) = cancel.take() {
            let _ = stop.send(());
        }
        let mut status = self.mouse_status.lock().await;
        *status = MouseStatus {
            epoch: status.epoch + 1,
            ..Default::default()
        };
        let epoch = status.epoch;
        let mouse = device.map(|id| Mouse::open(&id)).transpose();
        let mouse = match mouse {
            Ok(mouse) => mouse,
            Err(error) => {
                status.message = Some(human(error));
                None
            }
        };
        if let Some(mut mouse) = mouse {
            status.buttons = mouse.buttons.clone();
            let (tx, mut rx) = oneshot::channel();
            *cancel = Some(tx);
            let service = self.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let button = tokio::select! {
                        _ = &mut rx => return,
                        event = mouse.next_press() => event,
                    };
                    match button {
                        Ok(button) => {
                            if let Err(error) = service.trigger(button, Trigger::Mouse(epoch)).await
                            {
                                let _ = service.app.emit("notice", human(error));
                            }
                        }
                        Err(error) => {
                            let mut status = service.mouse_status.lock().await;
                            if status.epoch == epoch {
                                status.buttons.clear();
                                status.message =
                                    Some(format!("{error:#}. Reconecte o mouse em Configurações."));
                                let _ = service.app.emit("mouse-status", &*status);
                            }
                            return;
                        }
                    }
                }
            });
        }
        let _ = self.app.emit("mouse-status", &*status);
    }

    async fn verify_shortcut(&self, epoch: u64, id: &str) {
        let mut status = self.shortcut_status.lock().await;
        if status.epoch == epoch
            && status.assigned.contains_key(id)
            && status.verified.insert(id.into())
        {
            let _ = self.app.emit("shortcuts", &*status);
        }
    }

    async fn set_audio(&self, settings: &Settings) -> Result<()> {
        #[cfg(target_os = "linux")]
        let result = self.audio.set_microphone(settings.microphone.clone()).await;
        #[cfg(target_os = "windows")]
        let result = self
            .audio
            .configure(
                settings.audio_output.as_deref(),
                settings.microphone.as_deref(),
            )
            .await;
        let status = result.as_ref().map(|_| ()).map_err(human);
        *self.audio_status.lock().await = status.clone();
        let _ = self.app.emit("audio-status", status);
        result
    }

    fn quit(self: &Arc<Self>) {
        if self.quitting.swap(true, Ordering::AcqRel) {
            return;
        }
        let service = self.clone();
        tauri::async_runtime::spawn(async move {
            if let Some(stop) = service.mouse_cancel.lock().await.take() {
                let _ = stop.send(());
            }
            service.player.shutdown().await;
            if let Ok(mut registration) = service.registration.try_lock() {
                if let Some(session) = registration.take() {
                    #[cfg(target_os = "linux")]
                    let _ = session.close().await;
                    #[cfg(target_os = "windows")]
                    drop(session);
                }
            }
            service.exit_ready.store(true, Ordering::Release);
            service.app.exit(0);
        });
    }
}

type Backend<'a> = State<'a, Arc<Service>>;

#[tauri::command]
async fn snapshot(service: Backend<'_>) -> Result<Snapshot, String> {
    Ok(Snapshot {
        windows: cfg!(target_os = "windows"),
        catalog: service.catalog(),
        playback: service.player.snapshot().await,
        shortcuts: service.shortcut_status.lock().await.clone(),
        mouse: service.mouse_status.lock().await.clone(),
        audio: service.audio_status.lock().await.clone(),
    })
}

#[tauri::command]
async fn import_clip(service: Backend<'_>, path: PathBuf) -> Result<Catalog, String> {
    let library = service.library.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let directory = library.lock().expect("catálogo").clips_dir();
        let clip = Library::prepare_import(&directory, &path).map_err(human)?;
        let mut library = library.lock().expect("catálogo");
        library.commit_import(clip).map_err(human)?;
        Ok(library.catalog.clone())
    })
    .await
    .map_err(human)?
}

#[tauri::command]
async fn update_clip(
    service: Backend<'_>,
    id: String,
    name: String,
    volume: f32,
    shortcut: String,
) -> Result<Catalog, String> {
    async {
        let _operation = service.operations.lock().await;
        let mut catalog = service.catalog();
        let name = name.trim();
        ensure!(
            !name.is_empty() && name.chars().count() <= 120,
            "Informe um nome de até 120 caracteres"
        );
        ensure!(
            (0. ..=1.).contains(&volume),
            "O volume deve estar entre 0% e 100%"
        );
        let shortcut = if shortcut.trim().is_empty() {
            String::new()
        } else {
            let normalized = shortcuts::normalize(&shortcut)?;
            let voice =
                Input::parse(&catalog.settings.voice_key).context("Controle de voz inválido")?;
            ensure!(
                !shortcuts::conflicts(&normalized, voice),
                "O controle de voz não pode ser usado nos atalhos"
            );
            ensure!(
                !catalog
                    .clips
                    .iter()
                    .any(|clip| clip.id != id && same_shortcut(&clip.shortcut, &normalized)),
                "Este atalho já pertence a outro clipe"
            );
            normalized
        };
        let clip = catalog
            .clips
            .iter_mut()
            .find(|clip| clip.id == id)
            .context("Clipe não encontrado")?;
        let rebind = keyboard_shortcut(&clip.shortcut) || keyboard_shortcut(&shortcut);
        let rebind = rebind && (shortcut != clip.shortcut || name != clip.name);
        clip.name = name.into();
        clip.volume = volume;
        clip.shortcut = shortcut;
        // Apply the edit to the current on-disk state in case an import finished in parallel.
        let edited = clip.clone();
        let catalog = {
            let mut library = service.library.lock().expect("catálogo");
            let mut catalog = library.catalog.clone();
            *catalog
                .clips
                .iter_mut()
                .find(|clip| clip.id == id)
                .context("Clipe não encontrado")? = edited;
            library.save(catalog.clone())?;
            catalog
        };
        if rebind {
            service.refresh_shortcuts().await;
        }
        Ok(catalog)
    }
    .await
    .map_err(human)
}

#[tauri::command]
async fn update_settings(service: Backend<'_>, mut settings: Settings) -> Result<Catalog, String> {
    async {
        let _operation = service.operations.lock().await;
        let key = Input::parse(&settings.voice_key).context(if cfg!(target_os = "windows") {
            "Controle de voz inválido; capture uma tecla compatível ou use Mouse1–Mouse5"
        } else {
            "Controle de voz inválido; capture uma tecla ou use KEY_* / Mouse1–Mouse8"
        })?;
        #[cfg(target_os = "linux")]
        {
            settings.voice_key = key.name();
        }
        #[cfg(target_os = "windows")]
        {
            settings.voice_key = match key {
                Input::Mouse(button) => format!("Mouse{button}"),
                Input::Key(_) => settings.voice_key.trim().to_ascii_uppercase(),
            };
        }
        ensure!(
            settings.delay_ms <= 3000 && settings.focus_ms <= 8000,
            "Atraso ou contagem fora do intervalo"
        );
        let current = service.catalog();
        #[cfg(target_os = "linux")]
        if let Some(id) = &settings.shortcut_mouse {
            ensure!(
                current.settings.shortcut_mouse.as_ref() == Some(id)
                    || mouse::devices().iter().any(|device| device.id == *id),
                "Mouse selecionado indisponível"
            );
        }
        let shortcuts = service.shortcut_status.lock().await;
        ensure!(
            !current
                .clips
                .iter()
                .any(|clip| shortcuts::normalize(&clip.shortcut)
                    .is_ok_and(|trigger| shortcuts::conflicts(&trigger, key)))
                && !shortcuts
                    .assigned
                    .values()
                    .any(|label| shortcuts::conflicts(label, key)),
            "O controle de voz coincide com um atalho de clipe"
        );
        drop(shortcuts);
        let previous_input = Input::parse(&current.settings.voice_key);
        if previous_input != Some(key) {
            service.player.stop().await?;
        }
        let audio_changed = current.settings.microphone != settings.microphone;
        #[cfg(target_os = "windows")]
        let audio_changed = audio_changed
            || current.settings.audio_output != settings.audio_output
            || settings.microphone.is_some();
        if audio_changed || service.audio_status.lock().await.is_err() {
            #[cfg(target_os = "windows")]
            service.player.stop().await?;
            if let Err(error) = service.set_audio(&settings).await {
                #[cfg(target_os = "windows")]
                let _ = service.set_audio(&current.settings).await;
                return Err(error);
            }
        }
        let (catalog, result, effective_settings) = {
            let mut library = service.library.lock().expect("catálogo");
            let mut catalog = library.catalog.clone();
            catalog.settings = settings;
            let result = library.save(catalog.clone());
            (catalog, result, library.catalog.settings.clone())
        };
        if let Err(error) = result {
            let _ = service.set_audio(&effective_settings).await;
            return Err(error);
        }
        if previous_input.is_some_and(|previous| previous.device() != key.device()) {
            service.player.reset_permission().await;
            #[cfg(target_os = "linux")]
            {
                let service = Arc::clone(service.inner());
                tauri::async_runtime::spawn(async move {
                    if let Err(error) = service.authorize_voice(true).await {
                        let _ = service.app.emit("notice", human(error));
                    }
                });
            }
        }
        #[cfg(target_os = "windows")]
        service.authorize_voice(false).await?;
        #[cfg(target_os = "linux")]
        if current.settings.shortcut_mouse != catalog.settings.shortcut_mouse {
            service
                .refresh_mouse(catalog.settings.shortcut_mouse.clone())
                .await;
        }
        Ok(catalog)
    }
    .await
    .map_err(human)
}

#[tauri::command]
async fn remove_clip(service: Backend<'_>, id: String) -> Result<Catalog, String> {
    async {
        let _operation = service.operations.lock().await;
        service.player.stop_if(&id).await?;
        let (catalog, rebind) = {
            let mut library = service.library.lock().expect("catálogo");
            let mut catalog = library.catalog.clone();
            let index = catalog
                .clips
                .iter()
                .position(|clip| clip.id == id)
                .context("Clipe não encontrado")?;
            let removed = catalog.clips.remove(index);
            library.save(catalog.clone())?;
            let path = library.path(&removed);
            if let Err(error) = std::fs::remove_file(&path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    let _ = service.app.emit(
                        "notice",
                        format!(
                            "Clipe removido da biblioteca; não foi possível apagar a cópia: {error}"
                        ),
                    );
                }
            }
            (catalog, keyboard_shortcut(&removed.shortcut))
        };
        if rebind {
            service.refresh_shortcuts().await;
        }
        Ok::<_, anyhow::Error>(catalog)
    }
    .await
    .map_err(human)
}

#[tauri::command]
async fn toggle_clip(service: Backend<'_>, id: String) -> Result<(), String> {
    service.trigger(id, Trigger::Window).await.map_err(human)
}

#[tauri::command]
async fn stop(service: Backend<'_>) -> Result<(), String> {
    let _operation = service.operations.lock().await;
    service.player.stop().await.map_err(human)
}

#[tauri::command]
async fn authorize_keyboard(service: Backend<'_>) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let _operation = service.operations.lock().await;
    service.authorize_voice(false).await.map_err(human)
}

#[tauri::command]
async fn register_shortcuts(service: Backend<'_>) -> Result<(), String> {
    let _operation = service.operations.lock().await;
    service.refresh_shortcuts().await;
    Ok(())
}

#[cfg(target_os = "linux")]
#[tauri::command]
async fn microphones(service: Backend<'_>) -> Result<Vec<Microphone>, String> {
    service.audio.sources().await.map_err(human)
}

#[cfg(target_os = "windows")]
#[derive(Serialize)]
struct AudioEndpoint {
    id: String,
    label: String,
}

#[cfg(target_os = "windows")]
#[tauri::command]
async fn audio_outputs() -> Result<Vec<AudioEndpoint>, String> {
    list_endpoints(audio::outputs).await
}

#[cfg(target_os = "windows")]
#[tauri::command]
async fn microphones() -> Result<Vec<AudioEndpoint>, String> {
    list_endpoints(audio::inputs).await
}

#[cfg(target_os = "windows")]
async fn list_endpoints(
    list: fn() -> Result<Vec<(cpal::DeviceId, String)>>,
) -> Result<Vec<AudioEndpoint>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        list()
            .map(|outputs| {
                outputs
                    .into_iter()
                    .map(|(id, label)| AudioEndpoint {
                        id: id.to_string(),
                        label,
                    })
                    .collect()
            })
            .map_err(human)
    })
    .await
    .map_err(human)?
}

#[cfg(target_os = "linux")]
#[tauri::command]
fn mice() -> Vec<MouseDevice> {
    mouse::devices()
}

#[cfg(target_os = "linux")]
#[tauri::command]
async fn reconnect_mouse(service: Backend<'_>) -> Result<(), String> {
    let _operation = service.operations.lock().await;
    service
        .refresh_mouse(service.catalog().settings.shortcut_mouse)
        .await;
    Ok(())
}

#[cfg(target_os = "linux")]
#[tauri::command]
async fn grant_mouse_read(service: Backend<'_>, id: String) -> Result<(), String> {
    let path = id.clone();
    tauri::async_runtime::spawn_blocking(move || mouse::grant_read(&path))
        .await
        .map_err(human)?
        .map_err(human)?;
    let _operation = service.operations.lock().await;
    if service.catalog().settings.shortcut_mouse.as_deref() == Some(&id) {
        service.refresh_mouse(Some(id)).await;
    }
    Ok(())
}

#[tauri::command]
async fn capture_mouse_button(service: Backend<'_>) -> Result<Option<String>, String> {
    let mut clicks = service.mouse_capture.subscribe();
    if service.mouse_status.lock().await.buttons.is_empty() {
        return Ok(None);
    }
    let click = tokio::time::timeout(std::time::Duration::from_secs(20), clicks.recv())
        .await
        .map_err(
            |_| "A captura dos botões laterais expirou. Clique em Capturar para tentar de novo.",
        )?
        .map_err(human)?;
    Ok(Some(click))
}

#[tauri::command]
fn quit(service: Backend<'_>) {
    service.quit();
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            snapshot,
            import_clip,
            update_clip,
            update_settings,
            remove_clip,
            toggle_clip,
            stop,
            authorize_keyboard,
            register_shortcuts,
            #[cfg(target_os = "windows")]
            audio_outputs,
            microphones,
            #[cfg(target_os = "linux")]
            mice,
            #[cfg(target_os = "linux")]
            reconnect_mouse,
            #[cfg(target_os = "linux")]
            grant_mouse_read,
            capture_mouse_button,
            quit,
        ])
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let library = Library::open(data_dir.clone())?;
            #[cfg(target_os = "linux")]
            let audio = Audio::spawn()?;
            let handle = app.handle().clone();
            #[cfg(target_os = "windows")]
            let audio = {
                let events = handle.clone();
                Audio::unconfigured(move |message| {
                    let _ = events.emit("notice", message);
                })?
            };
            let events = handle.clone();
            let player = tauri::async_runtime::block_on(async {
                Player::new(audio.clone(), move |state| {
                    let _ = events.emit("playback", state);
                })
            });
            let service = Arc::new(Service {
                app: handle,
                library: Arc::new(StdMutex::new(library)),
                audio,
                player,
                #[cfg(target_os = "linux")]
                voice_permission: VoicePermission::new(data_dir),
                operations: Mutex::new(()),
                shortcut_status: Mutex::new(ShortcutStatus {
                    phase: "idle",
                    ..Default::default()
                }),
                #[cfg(target_os = "linux")]
                portal: OnceCell::new(),
                registration: Mutex::new(None),
                mouse_status: Mutex::new(MouseStatus::default()),
                mouse_cancel: Mutex::new(None),
                mouse_capture: broadcast::channel(8).0,
                audio_status: Mutex::new(Ok(())),
                quitting: AtomicBool::new(false),
                exit_ready: AtomicBool::new(false),
            });
            app.manage(service.clone());
            let open = MenuItem::with_id(app, "open", "Abrir JMicrofonator", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            TrayIconBuilder::new()
                .menu(&menu)
                .icon(app.default_window_icon().context("Ícone ausente")?.clone())
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "quit" => app.state::<Arc<Service>>().quit(),
                    _ => {}
                })
                .build(app)?;
            let startup = service.clone();
            tauri::async_runtime::spawn(async move {
                let _operation = startup.operations.lock().await;
                let settings = startup.catalog().settings;
                let _ = startup.set_audio(&settings).await;
                #[cfg(target_os = "windows")]
                {
                    startup.refresh_windows_mouse().await;
                    if let Err(error) = startup.authorize_voice(false).await {
                        let _ = startup.app.emit("notice", human(error));
                    }
                }
                startup.refresh_shortcuts().await;
                #[cfg(target_os = "linux")]
                startup
                    .refresh_mouse(startup.catalog().settings.shortcut_mouse)
                    .await;
            });
            #[cfg(target_os = "linux")]
            let voice_startup = service.clone();
            #[cfg(target_os = "linux")]
            tauri::async_runtime::spawn(async move {
                if let Err(error) = voice_startup.authorize_voice(true).await {
                    let _ = voice_startup.app.emit("notice", human(error));
                }
            });
            #[cfg(target_os = "linux")]
            tauri::async_runtime::spawn(async move {
                use tokio::signal::unix::{SignalKind, signal};
                if let (Ok(mut term), Ok(mut interrupt)) = (
                    signal(SignalKind::terminate()),
                    signal(SignalKind::interrupt()),
                ) {
                    tokio::select! { _ = term.recv() => {}, _ = interrupt.recv() => {} }
                    service.quit();
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("Falha ao iniciar JMicrofonator");
    app.run(|app, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            let service = app.state::<Arc<Service>>();
            if !service.exit_ready.load(Ordering::Acquire) {
                api.prevent_exit();
                service.quit();
            }
        }
    });
}
