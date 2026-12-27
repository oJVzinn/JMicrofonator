import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

export interface Clip {
  id: string;
  name: string;
  volume: number;
  shortcut: string;
}

export interface Settings {
  voiceKey: string;
  delayMs: number;
  focusMs: number;
  microphone: string | null;
  shortcutMouse: string | null;
  audioOutput?: string | null;
}

export interface Catalog {
  version: number;
  clips: Clip[];
  settings: Settings;
}

export interface Playback {
  clipId: string | null;
  phase: "idle" | "focus" | "delay" | "loop";
  voiceOpen: boolean;
  keyboard: "required" | "pending" | "authorized";
  focusUntil: number | null;
  message: string | null;
}

export interface Shortcuts {
  epoch: number;
  phase: "idle" | "pending" | "ready" | "error";
  assigned: Record<string, string>;
  verified: string[];
  blocked: string[];
  message: string | null;
}

export type AudioStatus = { Ok: null } | { Err: string };

export interface MouseStatus {
  epoch: number;
  buttons: string[];
  message: string | null;
}

export interface MouseDevice {
  id: string;
  available: boolean;
  persistent: boolean;
  persistenceAvailable: boolean;
}

export interface Snapshot {
  windows: boolean;
  catalog: Catalog;
  playback: Playback;
  shortcuts: Shortcuts;
  mouse: MouseStatus;
  audio: AudioStatus;
}

export interface Microphone {
  id: string;
  label: string;
}

export const backend = {
  snapshot: () => invoke<Snapshot>("snapshot"),
  pickClips: () => open({
    multiple: true,
    title: "Importar clipes",
    filters: [{ name: "Áudio", extensions: ["wav", "mp3", "flac", "ogg"] }],
  }),
  importClip: (path: string) => invoke<Catalog>("import_clip", { path }),
  updateClip: (clip: Clip) => invoke<Catalog>("update_clip", { ...clip }),
  removeClip: (id: string) => invoke<Catalog>("remove_clip", { id }),
  updateSettings: (settings: Settings) => invoke<Catalog>("update_settings", { settings }),
  authorizeKeyboard: () => invoke<void>("authorize_keyboard"),
  registerShortcuts: () => invoke<void>("register_shortcuts"),
  microphones: () => invoke<Microphone[]>("microphones"),
  audioOutputs: () => invoke<Microphone[]>("audio_outputs"),
  mice: () => invoke<MouseDevice[]>("mice"),
  reconnectMouse: () => invoke<void>("reconnect_mouse"),
  grantMouseRead: (id: string) => invoke<void>("grant_mouse_read", { id }),
  captureMouseButton: () => invoke<string | null>("capture_mouse_button"),
  toggleClip: (id: string) => invoke<void>("toggle_clip", { id }),
  stop: () => invoke<void>("stop"),
  quit: () => invoke<void>("quit"),
};
