import { useEffect, useState } from "react";
import { backend, type Microphone, type MouseDevice, type Settings } from "../../lib/tauri";
import { BindingField } from "../input/BindingField";

interface Props {
  windows: boolean;
  settings: Settings;
  onSave: (settings: Settings) => Promise<void>;
}

export function SettingsPanel({ windows, settings, onSave }: Props) {
  const [draft, setDraft] = useState(settings);
  const [sources, setSources] = useState<Microphone[]>([]);
  const [outputs, setOutputs] = useState<Microphone[]>([]);
  const [mice, setMice] = useState<MouseDevice[]>([]);
  const [sourceError, setSourceError] = useState("");
  const [result, setResult] = useState("");
  const [failed, setFailed] = useState(false);
  const [saving, setSaving] = useState(false);
  const [granting, setGranting] = useState(false);
  const selectedMouse = mice.find(({ id }) => id === draft.shortcutMouse);

  async function loadSources() {
    try {
      const [sources, outputs] = await Promise.all([
        backend.microphones(),
        windows ? backend.audioOutputs() : Promise.resolve([]),
      ]);
      setSources(sources);
      setOutputs(outputs);
      setSourceError("");
    } catch (error) {
      setSourceError(String(error));
    }
  }

  useEffect(() => { void loadSources(); }, []);

  async function loadMice(reconnect = false) {
    try {
      if (reconnect) await backend.reconnectMouse();
      setMice(await backend.mice());
    } catch (error) {
      setFailed(true);
      setResult(String(error));
    }
  }

  useEffect(() => { if (!windows) void loadMice(); }, []);

  async function grantMouseRead(id: string) {
    setGranting(true);
    setResult("");
    try {
      await backend.grantMouseRead(id);
      const updated = await backend.mice();
      setMice(updated);
      setFailed(false);
      setResult(updated.find((device) => device.id === id)?.persistent
        ? "Leitura do mouse salva para as próximas conexões."
        : "Leitura do mouse permitida até desconectar ou reiniciar.");
    } catch (error) {
      setFailed(true);
      setResult(String(error));
    } finally {
      setGranting(false);
    }
  }

  async function save() {
    setSaving(true);
    try {
      await onSave(draft);
      setFailed(false);
      setResult("Configurações salvas.");
    } catch (error) {
      setFailed(true);
      setResult(String(error));
    } finally {
      setSaving(false);
    }
  }

  return <section aria-labelledby="settings-title">
    <header className="section-heading">
      <div><p className="eyebrow">CONFIGURAÇÕES</p><h2 id="settings-title">Voz e áudio</h2></div>
    </header>
    <form className="panel settings-form" onSubmit={(event) => { event.preventDefault(); void save(); }}>
      <BindingField windows={windows} label="Controle de voz do CS2" kind="voice" value={draft.voiceKey}
        onChange={(voiceKey) => setDraft({ ...draft, voiceKey })} />
      <p className="hint">Capture o controle configurado no jogo. {windows
        ? "Use uma tecla ou qualquer botão padrão do Windows (Mouse1 a Mouse5). Para botões extras do fabricante, atribua uma tecla no software do mouse."
        : "Na primeira autorização de teclado ou mouse, mantenha a opção de lembrar a seleção no GNOME."}</p>
      {!windows && <>
      <div className="source-field">
        <label>Mouse para atalhos globais
          <select value={draft.shortcutMouse ?? ""} onChange={(event) => setDraft({ ...draft, shortcutMouse: event.target.value || null })}>
            <option value="">Desativado</option>
            {draft.shortcutMouse && !mice.some(({ id }) => id === draft.shortcutMouse) &&
              <option value={draft.shortcutMouse}>Mouse selecionado indisponível</option>}
            {mice.map(({ id, available, persistent }) => <option key={id} value={id}>
              {id.split("/").at(-1)}{!available ? " · sem permissão de leitura" : persistent ? " · leitura permanente" : " · leitura temporária"}
            </option>)}
          </select>
        </label>
        <div className="actions">
          {selectedMouse && (!selectedMouse.available || (selectedMouse.persistenceAvailable && !selectedMouse.persistent)) &&
            <button className="secondary" type="button" disabled={granting} onClick={() => void grantMouseRead(selectedMouse.id)}>
              {granting ? "Aguardando autorização…" : selectedMouse.persistenceAvailable ? "Permitir leitura permanente" : "Permitir leitura"}
            </button>}
          <button className="secondary" type="button" disabled={granting} onClick={() => void loadMice(true)}>Reconectar mouse</button>
        </div>
      </div>
      <p className="hint">Salve a seleção para capturar os botões laterais deste mouse. A leitura também permite atalhos fora da janela. O clique continua chegando ao programa em foco.</p>
      </>}
      <div className="columns">
        <label>Atraso após abrir a voz (ms)
          <input required type="number" min="0" max="3000" step="1" value={Number.isNaN(draft.delayMs) ? "" : draft.delayMs}
            onChange={(event) => setDraft({ ...draft, delayMs: event.target.valueAsNumber })} />
        </label>
        <label>Tempo para voltar ao jogo (ms)
          <input required type="number" min="0" max="8000" step="1" value={Number.isNaN(draft.focusMs) ? "" : draft.focusMs}
            onChange={(event) => setDraft({ ...draft, focusMs: event.target.valueAsNumber })} />
        </label>
      </div>
      <div className="source-field">
        <label>Microfone físico para misturar
          <select value={draft.microphone ?? ""} onChange={(event) =>
            setDraft({ ...draft, microphone: event.target.value || null })}>
            <option value="">Desativado · somente os clipes</option>
            {draft.microphone && !sources.some(({ id }) => id === draft.microphone) &&
              <option value={draft.microphone}>Microfone selecionado indisponível</option>}
            {sources.map(({ id, label }) => <option key={id} value={id}>{label}</option>)}
          </select>
        </label>
        <button className="secondary" type="button" onClick={() => void loadSources()}>Atualizar lista</button>
      </div>
      {windows && <label>Saída de áudio do cabo virtual
        <select value={draft.audioOutput ?? ""} onChange={(event) =>
          setDraft({ ...draft, audioOutput: event.target.value || null })}>
          <option value="">Automática · VB-CABLE</option>
          {draft.audioOutput && !outputs.some(({ id }) => id === draft.audioOutput) &&
            <option value={draft.audioOutput}>Saída selecionada indisponível</option>}
          {outputs.map(({ id, label }) => <option key={id} value={id}>{label}</option>)}
        </select>
      </label>}
      {sourceError && <p className="error" role="alert">{sourceError}</p>}
      <p className="hint">{windows
        ? <>O instalador oferece o VB-CABLE. Após instalá-lo e reiniciar, escolha <strong>CABLE Output</strong> como entrada de voz no CS2. Para outro cabo, selecione a saída de reprodução acima e use a entrada de gravação correspondente no jogo.</>
        : <>No CS2, escolha <strong>JMicrofonator</strong> como entrada de voz.</>} O tempo para voltar ao jogo só vale ao iniciar pelo botão da janela.</p>
      <footer className="actions">
        <button className="primary" disabled={saving}>Salvar configurações</button>
        {result && <span role={failed ? "alert" : "status"} className={failed ? "error" : "hint"}>{result}</span>}
      </footer>
    </form>
  </section>;
}
