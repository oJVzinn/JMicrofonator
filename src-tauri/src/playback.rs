use crate::platform::{
    audio::Audio,
    keyboard::{Input, Keyboard, VoicePermission},
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::Mutex,
    time::{Instant, sleep_until},
};

#[cfg(target_os = "windows")]
const VOICE_REPEAT_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone)]
pub struct VoiceSettings {
    pub key: String,
    pub delay_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    clip_id: Option<String>,
    phase: &'static str,
    voice_open: bool,
    keyboard: &'static str,
    focus_until: Option<u64>,
    message: Option<String>,
}

struct Run {
    generation: u64,
    clip: String,
    path: PathBuf,
    volume: f32,
    key: Input,
    delay: Duration,
}

struct State {
    generation: u64,
    run: Option<Run>,
    focus_until: Option<u64>,
    voice_ready: Option<Instant>,
    held: Option<Input>,
    playing: bool,
    keyboard: Option<Keyboard>,
    authorization: u64,
    permission: &'static str,
    exiting: bool,
    message: Option<String>,
}

pub struct Player {
    audio: Audio,
    state: Mutex<State>,
    changed: Box<dyn Fn(Status) + Send + Sync>,
}

impl Player {
    pub fn new(audio: Audio, changed: impl Fn(Status) + Send + Sync + 'static) -> Arc<Self> {
        let player = Arc::new(Self {
            audio,
            state: Mutex::new(State {
                generation: 0,
                run: None,
                focus_until: None,
                voice_ready: None,
                held: None,
                playing: false,
                keyboard: None,
                authorization: 0,
                permission: "required",
                exiting: false,
                message: None,
            }),
            changed: Box::new(changed),
        });
        let weak = Arc::downgrade(&player);
        let audio = player.audio.clone();
        let task = tokio::spawn(async move {
            while let Some((generation, error)) = audio.failure().await {
                let Some(player) = weak.upgrade() else {
                    break;
                };
                let mut state = player.state.lock().await;
                if state
                    .run
                    .as_ref()
                    .is_some_and(|run| run.generation == generation)
                {
                    let _ = player.finish(&mut state, Some(error)).await;
                }
            }
        });
        // The monitoring task is also stopped on explicit shutdown.
        drop(task);
        player
    }

    fn status(state: &State) -> Status {
        Status {
            clip_id: state.run.as_ref().map(|run| run.clip.clone()),
            phase: if state.focus_until.is_some() {
                "focus"
            } else if state.playing {
                "loop"
            } else if state.run.is_some() {
                "delay"
            } else {
                "idle"
            },
            voice_open: state.held.is_some(),
            keyboard: state.permission,
            focus_until: state.focus_until,
            message: state.message.clone(),
        }
    }

    fn emit(&self, state: &State) {
        (self.changed)(Self::status(state));
    }

    pub async fn snapshot(&self) -> Status {
        Self::status(&*self.state.lock().await)
    }

    pub async fn authorize(
        self: &Arc<Self>,
        input: Input,
        remembered: Option<&VoicePermission>,
        only_restore: bool,
    ) -> Result<()> {
        let token = remembered
            .map(|store| store.restore(input))
            .transpose()?
            .flatten();
        if only_restore && token.is_none() {
            return Ok(());
        }
        let authorization = {
            let mut state = self.state.lock().await;
            ensure!(!state.exiting, "O aplicativo está encerrando");
            if matches!(state.permission, "pending" | "authorized") {
                return Ok(());
            }
            state.authorization += 1;
            state.permission = "pending";
            state.message = None;
            self.emit(&state);
            state.authorization
        };
        let weak = Arc::downgrade(self);
        let keyboard = Keyboard::open(
            input.device(),
            token.as_deref(),
            remembered.is_some(),
            move || {
                tokio::spawn(async move {
                    let Some(player) = weak.upgrade() else {
                        return;
                    };
                    let mut state = player.state.lock().await;
                    if state.authorization != authorization {
                        return;
                    }
                    state.authorization += 1;
                    state.keyboard = None;
                    state.held = None;
                    state.permission = "required";
                    let _ = player
                        .finish(
                            &mut state,
                            Some(
                                "Sessão do dispositivo de voz encerrada. Autorize novamente."
                                    .into(),
                            ),
                        )
                        .await;
                });
            },
        )
        .await;
        let mut state = self.state.lock().await;
        if state.exiting || state.authorization != authorization {
            if let Ok((keyboard, token)) = keyboard {
                if let Some(store) = remembered.filter(|_| state.authorization == authorization) {
                    let _ = store.replace(input, token.as_deref());
                }
                let _ = keyboard.close().await;
            }
            return Ok(());
        }
        match keyboard {
            Ok((keyboard, token)) => {
                if let Some(store) = remembered {
                    if let Err(error) = store.replace(input, token.as_deref()) {
                        state.message = Some(format!(
                            "Não foi possível salvar a autorização para a próxima abertura: {error:#}"
                        ));
                    }
                }
                state.keyboard = Some(keyboard);
                state.permission = "authorized";
                self.emit(&state);
                Ok(())
            }
            Err(error) => {
                #[cfg(target_os = "linux")]
                {
                    if token.is_some()
                        && error
                            .downcast_ref::<ashpd::Error>()
                            .is_some_and(|error| matches!(error, ashpd::Error::Response(_)))
                        && let Some(store) = remembered
                    {
                        let _ = store.replace(input, None);
                    }
                }
                state.permission = "required";
                state.message = Some(format!(
                    "Autorize o dispositivo de voz para iniciar: {error:#}"
                ));
                self.emit(&state);
                Err(error)
            }
        }
    }

    pub async fn toggle(
        self: &Arc<Self>,
        clip: String,
        path: PathBuf,
        volume: f32,
        voice: VoiceSettings,
        focus_ms: u64,
    ) -> Result<()> {
        let mut state = self.state.lock().await;
        ensure!(!state.exiting, "O aplicativo está encerrando");
        if state.run.as_ref().is_some_and(|run| run.clip == clip) {
            return self.finish(&mut state, None).await;
        }
        let key = Input::parse(&voice.key).context("Controle de voz inválido")?;
        ensure!(
            state
                .keyboard
                .as_ref()
                .is_some_and(|session| session.supports(key)),
            "Autorize o dispositivo de voz antes de tocar"
        );
        if state.run.is_some() {
            if let Err(error) = self.audio.stop().await {
                let _ = self.finish(&mut state, Some(format!("{error:#}"))).await;
                return Err(error);
            }
        }
        state.playing = false;
        state.message = None;
        state.generation += 1;
        let generation = state.generation;
        state.run = Some(Run {
            generation,
            clip,
            path,
            volume,
            key,
            delay: Duration::from_millis(voice.delay_ms),
        });
        let focus_ms = if state.held.is_none() { focus_ms } else { 0 };
        state.focus_until = (focus_ms > 0).then(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64
                + focus_ms
        });
        self.emit(&state);
        let focus_at = Instant::now() + Duration::from_millis(focus_ms);
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            sleep_until(focus_at).await;
            let Some(player) = weak.upgrade() else {
                return;
            };
            let Some(ready) = player.open_voice(generation).await else {
                return;
            };
            sleep_until(ready).await;
            player.start_audio(generation).await;
            #[cfg(target_os = "windows")]
            {
                drop(player);
                loop {
                    tokio::time::sleep(VOICE_REPEAT_INTERVAL).await;
                    let Some(player) = weak.upgrade() else {
                        break;
                    };
                    if !player.repeat_voice(generation).await {
                        break;
                    }
                }
            }
        });
        Ok(())
    }

    async fn open_voice(&self, generation: u64) -> Option<Instant> {
        let mut state = self.state.lock().await;
        let run = state
            .run
            .as_ref()
            .filter(|run| run.generation == generation)?;
        let (key, delay) = (run.key, run.delay);
        state.focus_until = None;
        if state.held.is_none() {
            // A timed-out press may still have reached the compositor; release it on any error.
            state.held = Some(key);
            let result = state
                .keyboard
                .as_ref()
                .expect("Teclado autorizado")
                .send(key, true)
                .await;
            if let Err(error) = result {
                let _ = self
                    .finish(
                        &mut state,
                        Some(format!("Falha ao acionar o controle de voz: {error:#}")),
                    )
                    .await;
                return None;
            }
            state.voice_ready = Some(Instant::now() + delay);
        }
        self.emit(&state);
        state.voice_ready
    }

    async fn start_audio(&self, generation: u64) {
        let mut state = self.state.lock().await;
        let Some(run) = state
            .run
            .as_ref()
            .filter(|run| run.generation == generation)
        else {
            return;
        };
        match self
            .audio
            .play(generation, run.path.clone(), run.volume)
            .await
        {
            Ok(()) => {
                state.playing = true;
                self.emit(&state);
            }
            Err(error) => {
                let _ = self.finish(&mut state, Some(format!("{error:#}"))).await;
            }
        }
    }

    #[cfg(target_os = "windows")]
    async fn repeat_voice(&self, generation: u64) -> bool {
        let mut state = self.state.lock().await;
        if !state.playing
            || !state
                .run
                .as_ref()
                .is_some_and(|run| run.generation == generation)
        {
            return false;
        }
        let (Some(key), Some(keyboard)) = (state.held, state.keyboard.as_ref()) else {
            return false;
        };
        // Repeat only the press. Holding the state lock prevents a repeat
        // from arriving after stop has released the push-to-talk control.
        if let Err(error) = keyboard.send(key, true).await {
            let _ = self
                .finish(
                    &mut state,
                    Some(format!("Falha ao repetir o controle de voz: {error:#}")),
                )
                .await;
            return false;
        }
        true
    }

    async fn finish(&self, state: &mut State, message: Option<String>) -> Result<()> {
        state.run = None;
        state.focus_until = None;
        state.voice_ready = None;
        state.playing = false;
        state.message = message;
        let audio = self.audio.stop().await;
        let mut release = Ok(());
        if let (Some(key), Some(keyboard)) = (state.held.take(), state.keyboard.as_ref()) {
            release = keyboard.send(key, false).await;
            if release.is_err() {
                state.authorization += 1;
                state.permission = "required";
                if let Some(keyboard) = state.keyboard.take() {
                    let _ = keyboard.close().await;
                }
            }
        }
        let result = release.and(audio);
        if let Err(error) = &result {
            let details = format!("Falha ao encerrar a reprodução: {error:#}");
            state.message = Some(
                state
                    .message
                    .take()
                    .map_or_else(|| details.clone(), |prior| format!("{prior}. {details}")),
            );
        }
        self.emit(state);
        result
    }

    pub async fn stop(&self) -> Result<()> {
        self.finish(&mut *self.state.lock().await, None).await
    }

    pub async fn stop_if(&self, clip: &str) -> Result<()> {
        let mut state = self.state.lock().await;
        if state.run.as_ref().is_some_and(|run| run.clip == clip) {
            self.finish(&mut state, None).await?;
        }
        Ok(())
    }

    pub async fn reset_permission(&self) {
        let mut state = self.state.lock().await;
        state.authorization += 1;
        state.permission = "required";
        if let Some(session) = state.keyboard.take() {
            let _ = session.close().await;
        }
        self.emit(&state);
    }

    pub async fn shutdown(&self) {
        let mut state = self.state.lock().await;
        state.exiting = true;
        let _ = self.finish(&mut state, None).await;
        if let Some(keyboard) = state.keyboard.take() {
            let _ = keyboard.close().await;
        }
        self.audio.shutdown().await;
    }
}
