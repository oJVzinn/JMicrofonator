import type { Clip, MouseStatus, Playback, Shortcuts } from "../../lib/tauri";

interface Props {
  clips: Clip[];
  playback: Playback;
  shortcuts: Shortcuts;
  mouse: MouseStatus;
  importing: boolean;
  onImport: () => void;
  onToggle: (id: string) => void;
  onEdit: (clip: Clip) => void;
}

function shortcutLabel(clip: Clip, shortcuts: Shortcuts, mouse: MouseStatus) {
  if (!clip.shortcut) return "Sem atalho";
  if (/^Mouse[1-8]$/.test(clip.shortcut)) {
    return mouse.buttons.includes(clip.shortcut) ? clip.shortcut : `${clip.shortcut} · mouse indisponível`;
  }
  if (shortcuts.phase === "pending") return "Aguardando o GNOME";
  const accepted = shortcuts.assigned[clip.id];
  if (!accepted) return "Atalho não atribuído";
  if (shortcuts.blocked.includes(clip.id)) {
    return "Conflito com a tecla de voz";
  }
  return shortcuts.verified.includes(clip.id) ? accepted : `${accepted} · teste pendente`;
}

export function Soundboard({ clips, playback, shortcuts, mouse, importing, onImport, onToggle, onEdit }: Props) {
  return <section aria-labelledby="library-title">
    <header className="section-heading">
      <div>
        <p className="eyebrow">BIBLIOTECA <span>· {clips.length}</span></p>
        <h2 id="library-title">Clipes</h2>
      </div>
      <button className="primary" disabled={importing} onClick={onImport}>{importing ? "Importando…" : "+ Importar áudio"}</button>
    </header>
    {clips.length === 0
      ? <div className="empty">
        <div className="wave-mark" aria-hidden="true"><i /><i /><i /><i /><i /></div>
        <h3>Importe o primeiro clipe</h3>
        <p>WAV, MP3, FLAC ou Ogg Vorbis. Seus clipes serão copiados para a biblioteca local.</p>
      </div>
      : <ul className="clips">
        {clips.map((clip) => {
          const active = playback.clipId === clip.id;
          return <li className={`clip${active ? " active" : ""}`} key={clip.id}>
            <button
              className="play"
              type="button"
              disabled={!active && playback.keyboard !== "authorized"}
              onClick={() => onToggle(clip.id)}
              aria-label={`${active ? "Parar" : "Tocar"} ${clip.name}`}
              title={playback.keyboard !== "authorized" ? "Autorize o dispositivo de voz para tocar" : undefined}
            >{active ? "■" : "▶"}</button>
            <div className="clip-text">
              <strong>{clip.name}</strong>
              <div className="clip-meta">
                <span>{Math.round(clip.volume * 100)}% de volume</span>
                <span aria-hidden="true">·</span>
              <kbd>{shortcutLabel(clip, shortcuts, mouse)}</kbd>
              </div>
            </div>
            {active && <span className="active-label">{playback.phase === "loop" ? "EM LOOP" : "AGUARDANDO"}</span>}
            <button className="secondary" onClick={() => onEdit(clip)}>Editar</button>
          </li>;
        })}
      </ul>}
  </section>;
}
