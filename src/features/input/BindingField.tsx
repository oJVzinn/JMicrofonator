import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { backend } from "../../lib/tauri";

const physicalNames: Record<string, string> = {
  Escape: "ESC", Backspace: "BACKSPACE", Tab: "TAB", Enter: "ENTER", Space: "SPACE",
  CapsLock: "CAPSLOCK", NumLock: "NUMLOCK", ScrollLock: "SCROLLLOCK", Pause: "PAUSE",
  ShiftLeft: "LEFTSHIFT", ShiftRight: "RIGHTSHIFT", ControlLeft: "LEFTCTRL", ControlRight: "RIGHTCTRL",
  AltLeft: "LEFTALT", AltRight: "RIGHTALT", MetaLeft: "LEFTMETA", MetaRight: "RIGHTMETA",
  ContextMenu: "COMPOSE", PrintScreen: "SYSRQ", Insert: "INSERT", Delete: "DELETE",
  Home: "HOME", End: "END", PageUp: "PAGEUP", PageDown: "PAGEDOWN",
  ArrowUp: "UP", ArrowDown: "DOWN", ArrowLeft: "LEFT", ArrowRight: "RIGHT",
  Backquote: "GRAVE", Minus: "MINUS", Equal: "EQUAL", BracketLeft: "LEFTBRACE", BracketRight: "RIGHTBRACE",
  Backslash: "BACKSLASH", Semicolon: "SEMICOLON", Quote: "APOSTROPHE",
  Comma: "COMMA", Period: "DOT", Slash: "SLASH", IntlBackslash: "102ND",
  IntlRo: "RO", IntlYen: "YEN", KanaMode: "KATAKANAHIRAGANA",
  Convert: "HENKAN", NonConvert: "MUHENKAN", Lang1: "HANGEUL", Lang2: "HANJA",
  Lang3: "KATAKANA", Lang4: "HIRAGANA", Lang5: "ZENKAKUHANKAKU",
  NumpadAdd: "KPPLUS", NumpadSubtract: "KPMINUS", NumpadMultiply: "KPASTERISK", NumpadDivide: "KPSLASH",
  NumpadEnter: "KPENTER", NumpadDecimal: "KPDOT", NumpadComma: "KPCOMMA", NumpadEqual: "KPEQUAL",
  NumpadParenLeft: "KPLEFTPAREN", NumpadParenRight: "KPRIGHTPAREN",
  AudioVolumeMute: "MUTE", AudioVolumeDown: "VOLUMEDOWN", AudioVolumeUp: "VOLUMEUP",
  MediaPlayPause: "PLAYPAUSE", MediaStop: "STOPCD", MediaTrackNext: "NEXTSONG", MediaTrackPrevious: "PREVIOUSSONG",
  MediaSelect: "MEDIA", Eject: "EJECTCD", LaunchMail: "MAIL", LaunchApp1: "PROG1", LaunchApp2: "PROG2",
  BrowserBack: "BACK", BrowserForward: "FORWARD", BrowserRefresh: "REFRESH", BrowserStop: "STOP",
  BrowserSearch: "SEARCH", BrowserFavorites: "BOOKMARKS", BrowserHome: "HOMEPAGE",
  Power: "POWER", Sleep: "SLEEP", WakeUp: "WAKEUP",
};

const shortcutNames: Record<string, string> = {
  " ": "space", Enter: "Return", PageUp: "Page_Up", PageDown: "Page_Down",
  ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right",
  CapsLock: "Caps_Lock", NumLock: "Num_Lock", ScrollLock: "Scroll_Lock", PrintScreen: "Print",
  ContextMenu: "Menu", AudioVolumeMute: "XF86AudioMute", AudioVolumeDown: "XF86AudioLowerVolume",
  AudioVolumeUp: "XF86AudioRaiseVolume", MediaPlayPause: "XF86AudioPlay", MediaStop: "XF86AudioStop",
  MediaTrackNext: "XF86AudioNext", MediaTrackPrevious: "XF86AudioPrev",
  BrowserBack: "XF86Back", BrowserForward: "XF86Forward", BrowserRefresh: "XF86Refresh",
  BrowserHome: "XF86HomePage", BrowserSearch: "XF86Search", BrowserStop: "XF86Stop",
  BrowserFavorites: "XF86Favorites", LaunchMail: "XF86Mail", Eject: "XF86Eject",
  Power: "XF86PowerOff", Sleep: "XF86Sleep", WakeUp: "XF86WakeUp",
};

const keypadSymbols: Record<string, string> = {
  NumpadAdd: "KP_Add", NumpadSubtract: "KP_Subtract", NumpadMultiply: "KP_Multiply",
  NumpadDivide: "KP_Divide", NumpadEnter: "KP_Enter", NumpadDecimal: "KP_Decimal",
  NumpadEqual: "KP_Equal", NumpadComma: "KP_Separator",
};

const modifiers: Record<string, string> = {
  ShiftLeft: "Shift_L", ShiftRight: "Shift_R", ControlLeft: "Control_L", ControlRight: "Control_R",
  AltLeft: "Alt_L", AltRight: "Alt_R", MetaLeft: "Super_L", MetaRight: "Super_R",
};

function voiceKey(code: string) {
  const simple = /^(?:Key|Digit)?([A-Z]|[0-9]|F(?:[1-9]|1[0-9]|2[0-4]))$/.exec(code)?.[1];
  const number = /^Numpad([0-9])$/.exec(code)?.[1];
  const name = simple ?? (number === undefined ? physicalNames[code] : `KP${number}`);
  return name ? `KEY_${name}` : null;
}

function shortcut(event: KeyboardEvent, windows: boolean) {
  const number = /^Numpad([0-9])$/.exec(event.code)?.[1];
  const physicalLetter = /^Key([A-Z])$/.exec(event.code)?.[1];
  const unicode = Array.from(event.key).length === 1 && event.key.codePointAt(0);
  const symbol = windows
    ? (/^[a-z0-9]$/i.test(event.key) && number === undefined ? event.key.toUpperCase() : voiceKey(event.code)?.slice(4))
    : keypadSymbols[event.code] ?? (number === undefined ? undefined : `KP_${number}`)
    ?? shortcutNames[event.key]
    ?? (event.key === "+" ? "plus" : undefined)
    ?? (unicode && unicode > 31 ? event.key : undefined)
    ?? (event.ctrlKey ? physicalLetter : undefined)
    ?? (/^[A-Za-z][A-Za-z0-9_]+$/.test(event.key) && !["Dead", "Unidentified", "Process"].includes(event.key) ? event.key : null);
  if (!symbol) return null;
  const result = [];
  if (event.ctrlKey) result.push("CTRL");
  if (event.altKey) result.push("ALT");
  if (event.shiftKey) result.push("SHIFT");
  if (event.metaKey) result.push("LOGO");
  return [...result, symbol].join("+");
}

interface Props {
  windows: boolean;
  label: string;
  kind: "voice" | "shortcut";
  value: string;
  onChange: (value: string) => void;
}

export function BindingField({ windows, label, kind, value, onChange }: Props) {
  const [capturing, setCapturing] = useState(false);
  const [error, setError] = useState("");
  const box = useRef<HTMLDivElement>(null);
  const captureButton = useRef<HTMLButtonElement>(null);
  const modifier = useRef("");
  const armed = useRef(false);
  const captureVersion = useRef(0);
  const keyboardOnly = windows && kind === "shortcut";

  useEffect(() => { if (capturing) box.current?.focus(); }, [capturing]);
  useEffect(() => () => { armed.current = false; }, []);

  function finish(value: string | null) {
    if (!armed.current) return;
    if (!value) {
      setError("Esta tecla não chegou ao app. Digite o nome no campo.");
      return;
    }
    armed.current = false;
    onChange(value);
    setError("");
    setCapturing(false);
    captureButton.current?.focus();
  }

  function startCapture() {
    const version = ++captureVersion.current;
    modifier.current = "";
    armed.current = true;
    setError("");
    setCapturing(true);
    if (!windows) void backend.captureMouseButton().then(
      (button) => { if (button && captureVersion.current === version) finish(button); },
      (error) => { if (armed.current && captureVersion.current === version) setError(String(error)); },
    );
  }

  return <div className="binding-field">
    <div className="source-field">
      <label>{label}
        <input value={value} placeholder={kind === "voice" ? "KEY_V ou Mouse4" : keyboardOnly ? "CTRL+SHIFT+F8" : "CTRL+SHIFT+F8 ou Mouse4"}
          onChange={(event) => onChange(event.target.value)} />
      </label>
      <button className="secondary" ref={captureButton} type="button" onClick={startCapture}>Capturar</button>
    </div>
    {capturing && <div className="capture-zone" role="group" aria-label="Área de captura" tabIndex={-1} ref={box}
      onBlur={() => { armed.current = false; setCapturing(false); }}
      onContextMenu={(event) => event.preventDefault()}
      onAuxClick={(event) => event.preventDefault()}
      onPointerDown={(event) => {
        if (event.pointerType !== "mouse") return;
        event.preventDefault();
        const mouse = [1, 3, 2, 4, 5, 6, 7, 8][event.button];
        if (keyboardOnly) setError("No Windows, use o teclado para atalhos globais.");
        else if (mouse && (!windows || mouse <= 5)) finish(`Mouse${mouse}`);
      }}
      onKeyDown={(event) => {
        event.preventDefault();
        event.stopPropagation();
        if (event.repeat) return;
        if (kind === "shortcut" && modifiers[event.code]) {
          modifier.current = event.code;
          return;
        }
        modifier.current = "";
        finish(kind === "voice" ? voiceKey(event.code) : shortcut(event, windows));
      }}
      onKeyUp={(event) => {
        if (kind === "shortcut" && modifier.current === event.code) {
          if (windows) setError("Combine o modificador com outra tecla.");
          else finish(modifiers[event.code]);
        }
      }}
    >{keyboardOnly ? "Pressione uma tecla ou combinação de teclas." :
      "Pressione uma tecla ou botão lateral. Para capturar o esquerdo, direito ou o clique da roda, clique nesta área."}</div>}
    {error && <p className="hint" role="status">{error}</p>}
  </div>;
}
