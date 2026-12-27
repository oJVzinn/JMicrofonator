use crate::{
    library::{Catalog, Library, Settings},
    platform::linux::{
        audio::{Audio, Microphone},
        keyboard::{Input, VoicePermission},
        mouse::{self, Mouse, MouseDevice},
        shortcuts::{self, Event, Shortcut, Shortcuts},
    },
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
use tokio::sync::{Mutex, OnceCell, broadcast, oneshot};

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
    Portal(u64),
    Mouse(u64),
}

#[derive(Serialize)]
struct Snapshot {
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
    voice_permission: VoicePermission,
    operations: Mutex<()>,
    shortcut_status: Mutex<ShortcutStatus>,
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

impl Service {
    fn catalog(&self) -> Catalog {
        self.library.lock().expect("catálogo").catalog.clone()
    }

    async fn registered(&self) -> Result<()> {
        self.portal.get_or_try_init(|| ashpd::register_host_app(APP_ID.try_into().expect("ID do app")))
            .await.context("Não foi possível identificar o JMicrofonator no portal. Confira o arquivo .desktop")?;
        Ok(())
    }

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
                Trigger::Mouse(_) => clip.shortcut == selection,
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
        if let Trigger::Portal(epoch) = source {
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

    async fn refresh_shortcuts(self: &Arc<Self>) {
        let mut entries = Vec::new();
        let mut invalid = Vec::new();
        for clip in self.catalog().clips {
            if clip.shortcut.is_empty() || Input::mouse(&clip.shortcut).is_some() {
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
            if entries.is_empty() {
                service
                    .update_shortcuts(epoch, "idle", BTreeMap::new(), warning)
                    .await;
                return;
            }
            let result = async {
                service.registered().await?;
                Shortcuts::register(&entries).await
            }
            .await;
            match result {
                Err(error) => {
                    service
                        .update_shortcuts(epoch, "error", BTreeMap::new(), Some(human(error)))
                        .await
                }
                Ok((session, mut events)) => {
                    if !service.current(epoch).await {
                        let _ = session.close().await;
                        return;
                    }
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
                                    service.trigger(id, Trigger::Portal(epoch)).await
                                {
                                    let _ = service.app.emit("notice", human(error));
                                }
                            }
                            Event::Changed(assigned) => {
                                service
                                    .update_shortcuts(epoch, "ready", assigned, warning.clone())
                                    .await
                            }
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

    async fn set_audio(&self, microphone: Option<String>) -> Result<()> {
        let result = self.audio.set_microphone(microphone).await;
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
                    let _ = session.close().await;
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
                !catalog.clips.iter().any(|clip| clip.id != id
                    && shortcuts::normalize(&clip.shortcut)
                        .as_ref()
                        .is_ok_and(|trigger| trigger == &normalized)),
                "Este atalho já pertence a outro clipe"
            );
            normalized
        };
        let clip = catalog
            .clips
            .iter_mut()
            .find(|clip| clip.id == id)
            .context("Clipe não encontrado")?;
        let rebind = (!clip.shortcut.is_empty() && Input::mouse(&clip.shortcut).is_none())
            || (!shortcut.is_empty() && Input::mouse(&shortcut).is_none());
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
        let key = Input::parse(&settings.voice_key)
            .context("Controle de voz inválido; capture uma tecla ou use KEY_* / Mouse1–Mouse8")?;
        settings.voice_key = key.name();
        ensure!(
            settings.delay_ms <= 3000 && settings.focus_ms <= 8000,
            "Atraso ou contagem fora do intervalo"
        );
        let current = service.catalog();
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
        if current.settings.microphone != settings.microphone
            || service.audio_status.lock().await.is_err()
        {
            service.set_audio(settings.microphone.clone()).await?;
        }
        let (catalog, result, effective_mic) = {
            let mut library = service.library.lock().expect("catálogo");
            let mut catalog = library.catalog.clone();
            catalog.settings = settings;
            let result = library.save(catalog.clone());
            (catalog, result, library.catalog.settings.microphone.clone())
        };
        if let Err(error) = result {
            let _ = service.set_audio(effective_mic).await;
            return Err(error);
        }
        if previous_input.is_some_and(|previous| previous.device() != key.device()) {
            service.player.reset_permission().await;
            let service = Arc::clone(service.inner());
            tauri::async_runtime::spawn(async move {
                if let Err(error) = service.authorize_voice(true).await {
                    let _ = service.app.emit("notice", human(error));
                }
            });
        }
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
            (
                catalog,
                !removed.shortcut.is_empty() && Input::mouse(&removed.shortcut).is_none(),
            )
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
    service.authorize_voice(false).await.map_err(human)
}

#[tauri::command]
async fn register_shortcuts(service: Backend<'_>) -> Result<(), String> {
    let _operation = service.operations.lock().await;
    service.refresh_shortcuts().await;
    Ok(())
}

#[tauri::command]
async fn microphones(service: Backend<'_>) -> Result<Vec<Microphone>, String> {
    service.audio.sources().await.map_err(human)
}

#[tauri::command]
fn mice() -> Vec<MouseDevice> {
    mouse::devices()
}

#[tauri::command]
async fn reconnect_mouse(service: Backend<'_>) -> Result<(), String> {
    let _operation = service.operations.lock().await;
    service
        .refresh_mouse(service.catalog().settings.shortcut_mouse)
        .await;
    Ok(())
}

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
            microphones,
            mice,
            reconnect_mouse,
            grant_mouse_read,
            capture_mouse_button,
            quit,
        ])
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let library = Library::open(data_dir.clone())?;
            let audio = Audio::spawn()?;
            let handle = app.handle().clone();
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
                voice_permission: VoicePermission::new(data_dir),
                operations: Mutex::new(()),
                shortcut_status: Mutex::new(ShortcutStatus {
                    phase: "idle",
                    ..Default::default()
                }),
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
                let _ = startup
                    .set_audio(startup.catalog().settings.microphone)
                    .await;
                startup.refresh_shortcuts().await;
                startup
                    .refresh_mouse(startup.catalog().settings.shortcut_mouse)
                    .await;
            });
            let voice_startup = service.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = voice_startup.authorize_voice(true).await {
                    let _ = voice_startup.app.emit("notice", human(error));
                }
            });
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
