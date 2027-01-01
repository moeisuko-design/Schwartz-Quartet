/**
 * Keyboard shortcut parsing, formatting, and layout-independent matching (`KeyboardEvent.code`).
 * Using `e.code` ensures shortcuts like `Alt+F`, `Alt+C`, `Alt+T`, `Alt+G` still work reliably
 * even when Windows input language is switched to Thai (ภาษาไทย).
 */

const MODIFIER_KEYS = new Set(["Control", "Alt", "Shift", "Meta"]);

function codeToKeyName(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-2])$/.test(code)) return code;
  switch (code) {
    case "Space":
      return "Space";
    case "Tab":
      return "Tab";
    case "Enter":
      return "Enter";
    case "Backspace":
      return "Backspace";
    case "Delete":
      return "Delete";
    case "Home":
      return "Home";
    case "End":
      return "End";
    case "PageUp":
      return "PageUp";
    case "PageDown":
      return "PageDown";
    case "ArrowUp":
      return "Up";
    case "ArrowDown":
      return "Down";
    case "ArrowLeft":
      return "Left";
    case "ArrowRight":
      return "Right";
    default:
      return null;
  }
}

export function normalizeKeybindSpec(raw: string): string {
  let ctrl = false;
  let alt = false;
  let shift = false;
  let key: string | null = null;

  for (const part of raw.split("+")) {
    const t = part.trim();
    const upper = t.toUpperCase();
    if (upper === "CTRL" || upper === "CONTROL") {
      ctrl = true;
    } else if (upper === "ALT") {
      alt = true;
    } else if (upper === "SHIFT") {
      shift = true;
    } else if (/^[A-Z0-9]$/.test(upper)) {
      key = upper;
    } else if (/^F([1-9]|1[0-2])$/.test(upper)) {
      key = upper;
    } else if (
      [
        "SPACE",
        "TAB",
        "ENTER",
        "BACKSPACE",
        "DELETE",
        "HOME",
        "END",
        "PAGEUP",
        "PAGEDOWN",
        "UP",
        "DOWN",
        "LEFT",
        "RIGHT",
      ].includes(upper)
    ) {
      key = t[0].toUpperCase() + t.slice(1).toLowerCase();
      if (upper === "PAGEUP") key = "PageUp";
      if (upper === "PAGEDOWN") key = "PageDown";
    }
  }

  if (!key) return "";
  const parts: string[] = [];
  if (ctrl) parts.push("Ctrl");
  if (alt) parts.push("Alt");
  if (shift) parts.push("Shift");
  parts.push(key);
  return parts.join("+");
}

/**
 * Formats a `KeyboardEvent` into a canonical keybind string for the Settings Controls recorder.
 * Requires either a modifier (`Ctrl`/`Alt`/`Shift`) or a Function key (`F1`–`F12`) so plain typing
 * keys aren't accidentally bound.
 */
export function formatKeybindFromEvent(e: KeyboardEvent): string | null {
  if (MODIFIER_KEYS.has(e.key) || e.metaKey) return null;
  const key = codeToKeyName(e.code);
  if (!key) return null;
  const isFn = /^F([1-9]|1[0-2])$/.test(key);
  if (!isFn && !e.ctrlKey && !e.altKey) return null;

  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  parts.push(key);
  return parts.join("+");
}

export function matchesKeybind(e: KeyboardEvent, spec: string): boolean {
  if (e.metaKey) return false;
  const norm = normalizeKeybindSpec(spec);
  if (!norm) return false;

  const tokens = norm.split("+");
  const key = tokens[tokens.length - 1];
  const needCtrl = tokens.includes("Ctrl");
  const needAlt = tokens.includes("Alt");
  const needShift = tokens.includes("Shift");

  if (e.ctrlKey !== needCtrl || e.altKey !== needAlt || e.shiftKey !== needShift) {
    return false;
  }

  const pressedKey = codeToKeyName(e.code);
  return pressedKey !== null && pressedKey.toUpperCase() === key.toUpperCase();
}

export interface TextFontOption {
  id: string;
  label: string;
  css: string;
}

export const TEXT_FONT_OPTIONS: TextFontOption[] = [
  { id: "sans", label: "Sans (Segoe UI)", css: '"Segoe UI Variable Text", "Segoe UI", "Leelawadee UI", sans-serif' },
  { id: "thai", label: "Thai Modern", css: '"Leelawadee UI", "Tahoma", "Segoe UI", sans-serif' },
  { id: "serif", label: "Serif (Georgia)", css: 'Georgia, "Times New Roman", "Leelawadee UI", serif' },
  { id: "mono", label: "Mono (Cascadia)", css: '"Cascadia Code", Consolas, "Courier New", monospace' },
  { id: "hand", label: "Handwriting", css: '"Segoe Print", "Comic Sans MS", "Leelawadee UI", cursive' },
];

export function resolveTextFontCss(fontFamily: string): string {
  const found = TEXT_FONT_OPTIONS.find((f) => f.id === fontFamily);
  return found ? found.css : TEXT_FONT_OPTIONS[0].css;
}
