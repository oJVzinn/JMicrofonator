import { useEffect, useRef, useState } from "react";
import type { Clip } from "../../lib/tauri";
import { BindingField } from "../input/BindingField";

interface Props {
  windows: boolean;
  clip: Clip;
  assigned?: string;
  onSave: (clip: Clip) => Promise<void>;
  onRemove: (id: string) => Promise<void>;
  onClose: () => void;
}

export function ClipEditor({ windows, clip, assigned, onSave, onRemove, onClose }: Props) {
  const modal = useRef<HTMLDialogElement>(null);
  const [draft, setDraft] = useState(clip);
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => { modal.current?.showModal(); }, []);

  async function submit(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await action();
      onClose();
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(false);
    }
  }

  return <dialog ref={modal} aria-labelledby="editor-title" onCancel={(event) => {
    event.preventDefault();
    if (!busy) onClose();
  }}>
    <p className="eyebrow">BIBLIOTECA</p>
    <h2 id="editor-title">Editar clipe</h2>
    <form onSubmit={(event) => { event.preventDefault(); void submit(() => onSave(draft)); }}>
      <label>Nome
        <input required maxLength={120} value={draft.name} onChange={(event) => setDraft({ ...draft, name: event.target.value })} />
      </label>
      <label>Volume <output>{Math.round(draft.volume * 100)}%</output>
        <input type="range" min="0" max="100" value={Math.round(draft.volume * 100)}
          onChange={(event) => setDraft({ ...draft, volume: event.target.valueAsNumber / 100 })} />
      </label>
      <BindingField windows={windows} label="Atalho global solicitado" kind="shortcut" value={draft.shortcut}
        onChange={(shortcut) => setDraft({ ...draft, shortcut })} />
      <p className="hint">{windows ? "Ex.: CTRL+SHIFT+F8 ou Mouse4. Os atalhos de mouse disparam fora da janela do app."
        : "Ex.: CTRL+SHIFT+F8 ou Mouse4. O GNOME atribui os atalhos de teclado. Para botões do mouse, selecione o dispositivo em Configurações."}</p>
      <p className="hint">Atalho atribuído: <strong>{assigned || "nenhum"}</strong></p>
      {error && <p className="error" role="alert">{error}</p>}
      {confirm && <p className="hint">Remover este clipe da biblioteca e apagar a cópia local?</p>}
      <footer className="dialog-actions">
        <button className="danger" type="button" disabled={busy}
          onClick={() => confirm ? void submit(() => onRemove(clip.id)) : setConfirm(true)}
        >{confirm ? "Confirmar remoção" : "Remover"}</button>
        <div className="actions">
          <button className="secondary" type="button" disabled={busy} onClick={onClose}>Cancelar</button>
          <button className="primary" disabled={busy}>Salvar</button>
        </div>
      </footer>
    </form>
  </dialog>;
}
