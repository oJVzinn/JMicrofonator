import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { backend, type AudioStatus, type Clip, type MouseStatus, type Playback, type Shortcuts, type Snapshot } from "./lib/tauri";
import { Soundboard } from "./features/soundboard/Soundboard";
import { ClipEditor } from "./features/clip-editor/ClipEditor";
import { SettingsPanel } from "./features/settings/SettingsPanel";

function focusSeconds(until: number) {
  return Math.max(0, Math.ceil((until - Date.now()) / 1000));
}

function Countdown({ until }: { until: number }) {
  const [seconds, setSeconds] = useState(() => focusSeconds(until));
  useEffect(() => {
    setSeconds(focusSeconds(until));
    const timer = window.setInterval(() => setSeconds(focusSeconds(until)), 100);
    return () => window.clearInterval(timer);
  }, [until]);
  return <strong>Volte ao CS2 · {seconds}s</strong>;
}

export function App() {
  const [data, setData] = useState<Snapshot>();
  const [notice, setNotice] = useState("");
  const [tab, setTab] = useState<"clips" | "settings">("clips");
  const [editing, setEditing] = useState<Clip>();
  const [importing, setImporting] = useState(false);

  useEffect(() => {
    let live = true;
    const pending: Partial<Snapshot> = {};
    function apply<K extends keyof Snapshot>(key: K, value: Snapshot[K]) {
      if (!live) return;
      pending[key] = value;
      setData((previous) => previous ? { ...previous, [key]: value } : previous);
    }
    const listeners = [
      listen<Playback>("playback", ({ payload }) => apply("playback", payload)),
      listen<Shortcuts>("shortcuts", ({ payload }) => apply("shortcuts", payload)),
      listen<AudioStatus>("audio-status", ({ payload }) => apply("audio", payload)),
      listen<MouseStatus>("mouse-status", ({ payload }) => apply("mouse", payload)),
      listen<string>("notice", ({ payload }) => { if (live) setNotice(payload); }),
    ];
    void Promise.all(listeners).then(() => backend.snapshot()).then(
      (snapshot) => { if (live) setData({ ...snapshot, ...pending }); },
      (error) => { if (live) setNotice(String(error)); },
    );
    return () => {
      live = false;
      for (const listener of listeners) void listener.then((unlisten) => unlisten(), () => {});
    };
  }, []);

  async function action(task: () => Promise<unknown>) {
    setNotice("");
    try { await task(); } catch (error) { setNotice(String(error)); }
  }

  function setCatalog(catalog: Snapshot["catalog"]) {
    setData((previous) => previous ? { ...previous, catalog } : previous);
  }

  async function importClips() {
    setImporting(true);
    try {
      const paths = await backend.pickClips();
      if (!paths) return;
      const errors = [];
      for (const path of paths) {
        try { setCatalog(await backend.importClip(path)); }
        catch (error) { errors.push(`${path.split(/[\\/]/).at(-1)}: ${String(error)}`); }
      }
      if (errors.length) setNotice(errors.join("\n"));
    } finally {
      setImporting(false);
    }
  }

  if (!data) return <main className="shell">
    <h1>JMicrofonator</h1>
    <p role={notice ? "alert" : "status"}>{notice || "Carregando a biblioteca…"}</p>
    {notice && <button className="secondary" onClick={() => void action(backend.quit)}>Sair</button>}
  </main>;

  const { catalog, playback, shortcuts, audio, mouse, windows } = data;
  const current = catalog.clips.find(({ id }) => id === playback.clipId);
  const voiceDevice = /^Mouse[1-8]$/i.test(catalog.settings.voiceKey) ? "Mouse" : "Teclado";
  const permission = playback.keyboard === "authorized"
    ? `Push-to-talk: ${voiceDevice.toLowerCase()} autorizado`
    : playback.keyboard === "pending" ? "Push-to-talk: aguardando autorização" : `Push-to-talk: ${voiceDevice.toLowerCase()} não autorizado`;
  const requested = catalog.clips.filter((clip) => clip.shortcut && !/^Mouse[1-8]$/.test(clip.shortcut)).length;
  const assigned = Object.keys(shortcuts.assigned).length;

  return <main className="shell">
    <header className="masthead">
      <div className="brand">
        <div className="wave-mark" aria-hidden="true"><i /><i /><i /><i /><i /></div>
        <div><h1>JMicrofonator</h1><p>Clipes em loop no chat de voz</p></div>
      </div>
      <button className="secondary" onClick={() => void action(backend.quit)}>Sair</button>
    </header>

    <section className={playback.voiceOpen ? "transport transmitting" : "transport"} aria-label="Reprodução">
      <div aria-live="polite">
        <span className="eyebrow"><span className="dot" />{playback.voiceOpen ? "VOZ ABERTA" : "VOZ FECHADA"}</span>
        {playback.focusUntil ? <Countdown until={playback.focusUntil} />
          : <strong>{current?.name ?? "Nenhum clipe em reprodução"}</strong>}
        {playback.phase === "delay" && <small>Aguardando o atraso de voz…</small>}
      </div>
      <button className="stop" disabled={playback.phase === "idle"} onClick={() => void action(backend.stop)}>■ <span>Parar</span></button>
    </section>

    <div className="permission-bar">
      <span className="permission"><span className={playback.keyboard === "authorized" ? "dot ok" : "dot"} />{permission}</span>
      {playback.keyboard !== "authorized" && <button className="text-button" disabled={playback.keyboard === "pending"}
        onClick={() => void action(backend.authorizeKeyboard)}>Autorizar {voiceDevice.toLowerCase()}</button>}
      <span className="separator" />
      <span>{shortcuts.phase === "pending" ? windows ? "Atalhos: registrando no Windows" : "Atalhos: aguardando o GNOME" :
        shortcuts.phase === "error" ? "Atalhos indisponíveis" : `Atalhos atribuídos: ${assigned}/${requested}`}</span>
      {requested > 0 && shortcuts.phase !== "pending" && <button className="text-button"
        onClick={() => void action(backend.registerShortcuts)}>Registrar novamente</button>}
    </div>

    {[notice, playback.message, shortcuts.message, mouse.message, "Err" in audio ? audio.Err : null].map((message, index) =>
      message && <p key={index} className="error banner" role="alert">{message}</p>)}

    <nav aria-label="Seções" className="navigation">
      <button aria-current={tab === "clips" ? "page" : undefined} onClick={() => setTab("clips")}>Biblioteca</button>
      <button aria-current={tab === "settings" ? "page" : undefined} onClick={() => setTab("settings")}>Configurações</button>
    </nav>

    {tab === "clips"
      ? <Soundboard clips={catalog.clips} shortcuts={shortcuts} playback={playback} mouse={mouse}
          importing={importing} onImport={() => void action(importClips)}
          onToggle={(id) => void action(() => backend.toggleClip(id))} onEdit={setEditing} />
      : <SettingsPanel windows={windows} settings={catalog.settings} onSave={async (settings) => {
        setCatalog(await backend.updateSettings(settings));
      }} />}
    {editing && <ClipEditor key={editing.id} windows={windows} clip={editing} assigned={
      mouse.buttons.includes(editing.shortcut) ? editing.shortcut : shortcuts.assigned[editing.id]}
      onClose={() => setEditing(undefined)}
      onSave={async (clip) => setCatalog(await backend.updateClip(clip))}
      onRemove={async (id) => setCatalog(await backend.removeClip(id))} />}
  </main>;
}
