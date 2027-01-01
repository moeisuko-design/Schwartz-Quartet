<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    isTauriRuntime,
    translateOpenWeb,
    translateSendToWork,
    translateText,
  } from "../lib/api";
  import { shell } from "../lib/stores/shell.svelte";
  import type { TranslateOutput } from "../lib/types";

  interface LangOption {
    code: string;
    label: string;
  }

  interface TranslateHistoryItem {
    id: number;
    source_lang: string;
    target_lang: string;
    source_text: string;
    translated_text: string;
    ts: number;
  }

  const PREFS_KEY = "meitnerium_translate_prefs_v1";
  const HISTORY_KEY = "meitnerium_translate_history_v1";

  const LANGUAGES: LangOption[] = [
    { code: "th", label: "Thai" },
    { code: "en", label: "English" },
    { code: "ja", label: "Japanese" },
    { code: "zh-CN", label: "Chinese" },
    { code: "ko", label: "Korean" },
    { code: "de", label: "German" },
    { code: "fr", label: "French" },
    { code: "es", label: "Spanish" },
    { code: "vi", label: "Vietnamese" },
    { code: "id", label: "Indonesian" },
    { code: "ru", label: "Russian" },
  ];

  function loadPrefs(): { source: string; target: string } {
    try {
      const raw = localStorage.getItem(PREFS_KEY);
      if (raw) {
        const parsed = JSON.parse(raw);
        if (typeof parsed?.source === "string" && typeof parsed?.target === "string") {
          return { source: parsed.source, target: parsed.target };
        }
      }
    } catch {
      // ignore storage errors
    }
    return { source: "auto", target: "th" };
  }

  function savePrefs(source: string, target: string) {
    try {
      localStorage.setItem(PREFS_KEY, JSON.stringify({ source, target }));
    } catch {
      // ignore storage errors
    }
  }

  function loadHistory(): TranslateHistoryItem[] {
    try {
      const raw = localStorage.getItem(HISTORY_KEY);
      if (raw) {
        const parsed = JSON.parse(raw);
        if (Array.isArray(parsed)) return parsed.slice(0, 20);
      }
    } catch {
      // ignore storage errors
    }
    return [];
  }

  function saveHistory(items: TranslateHistoryItem[]) {
    try {
      localStorage.setItem(HISTORY_KEY, JSON.stringify(items.slice(0, 20)));
    } catch {
      // ignore storage errors
    }
  }

  function langName(code: string): string {
    if (code.toLowerCase() === "auto") return "Auto";
    return LANGUAGES.find((l) => l.code.toLowerCase() === code.toLowerCase())?.label ?? code.toUpperCase();
  }

  const initPrefs = loadPrefs();
  let sourceLang = $state(initPrefs.source);
  let targetLang = $state(initPrefs.target);
  let sourceText = $state("");
  let output = $state<TranslateOutput | null>(null);
  let loading = $state(false);
  let errorText = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let pinned = $state(true);
  let showHistory = $state(false);
  let history = $state<TranslateHistoryItem[]>(loadHistory());

  let inputEl = $state<HTMLTextAreaElement | undefined>(undefined);
  let debounceTimer: ReturnType<typeof setTimeout> | null = null;
  let noticeTimer: ReturnType<typeof setTimeout> | null = null;
  let reqSeq = 0;
  let disposed = false;

  function flashNotice(msg: string) {
    notice = msg;
    if (noticeTimer !== null) clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => {
      notice = null;
      noticeTimer = null;
    }, 1800);
  }

  function pushHistory(
    sl: string,
    tl: string,
    src: string,
    translated: string,
  ) {
    const cleanSrc = src.trim();
    const cleanTrans = translated.trim();
    if (!cleanSrc || !cleanTrans) return;
    const next: TranslateHistoryItem = {
      id: Date.now(),
      source_lang: sl,
      target_lang: tl,
      source_text: cleanSrc.slice(0, 240),
      translated_text: cleanTrans.slice(0, 240),
      ts: Date.now(),
    };
    history = [
      next,
      ...history.filter(
        (h) =>
          !(
            h.source_text === next.source_text &&
            h.target_lang === next.target_lang
          ),
      ),
    ].slice(0, 20);
    saveHistory(history);
  }

  function guessScriptLang(text: string): string | null {
    let thai = 0;
    let kana = 0;
    let hangul = 0;
    let cjk = 0;
    let cyrillic = 0;
    let latin = 0;

    for (const ch of text) {
      const cp = ch.codePointAt(0) ?? 0;
      if (cp >= 0x0e00 && cp <= 0x0e7f) thai += 1;
      else if (cp >= 0x3040 && cp <= 0x30ff) kana += 1;
      else if (cp >= 0xac00 && cp <= 0xd7af) hangul += 1;
      else if (cp >= 0x4e00 && cp <= 0x9fff) cjk += 1;
      else if (cp >= 0x0400 && cp <= 0x04ff) cyrillic += 1;
      else if ((cp >= 0x41 && cp <= 0x5a) || (cp >= 0x61 && cp <= 0x7a)) latin += 1;
    }

    if (thai > 0) return "th";
    if (kana > 0) return "ja";
    if (hangul > 0) return "ko";
    if (cjk > 0) return "zh-CN";
    if (cyrillic > 0) return "ru";
    if (latin > 0) return "en";
    return null;
  }

  function flipTargetForSameLang(lang: string): string {
    return lang.toLowerCase() === "th" ? "en" : "th";
  }

  const effectiveTargetLang = $derived(output?.target_lang || targetLang);

  async function runTranslate(recordHistory = false) {
    if (debounceTimer !== null) {
      clearTimeout(debounceTimer);
      debounceTimer = null;
    }
    const clean = sourceText.trim();
    if (!clean) {
      output = null;
      errorText = null;
      loading = false;
      return;
    }

    const seq = ++reqSeq;
    loading = true;
    errorText = null;

    // Non-destructive Smart Auto-Flip: pre-check script on the first request so we don't fire
    // 2 HTTP requests or overwrite the user's preferred `targetLang` in localStorage.
    let effectiveTarget = targetLang;
    if (sourceLang === "auto") {
      const guessed = guessScriptLang(clean);
      if (guessed && guessed.toLowerCase() === targetLang.toLowerCase()) {
        effectiveTarget = flipTargetForSameLang(targetLang);
      }
    }

    try {
      let res = await translateText(sourceLang, effectiveTarget, clean);
      if (disposed || seq !== reqSeq) return;

      // Fallback flip if detected language (e.g. non-script European language) still matched target.
      if (
        sourceLang === "auto" &&
        res.detected_source_lang.toLowerCase() === effectiveTarget.toLowerCase()
      ) {
        effectiveTarget = flipTargetForSameLang(effectiveTarget);
        res = await translateText(sourceLang, effectiveTarget, clean);
        if (disposed || seq !== reqSeq) return;
      }

      output = res;
      if (recordHistory) {
        pushHistory(res.detected_source_lang, res.target_lang, clean, res.translated_text);
      }
    } catch (err) {
      if (!disposed && seq === reqSeq) {
        errorText = String(err);
      }
    } finally {
      if (!disposed && seq === reqSeq) {
        loading = false;
      }
    }
  }

  function scheduleTranslate() {
    if (debounceTimer !== null) clearTimeout(debounceTimer);
    if (!sourceText.trim()) {
      output = null;
      errorText = null;
      loading = false;
      return;
    }
    debounceTimer = setTimeout(() => {
      debounceTimer = null;
      void runTranslate(true);
    }, 360);
  }

  function handleSourceLangChange(next: string) {
    sourceLang = next;
    savePrefs(sourceLang, targetLang);
    if (sourceText.trim()) void runTranslate(true);
  }

  function handleTargetLangChange(next: string) {
    targetLang = next;
    savePrefs(sourceLang, targetLang);
    if (sourceText.trim()) void runTranslate(true);
  }

  function handleSwap() {
    const resolvedSource =
      sourceLang === "auto"
        ? (output?.detected_source_lang && output.detected_source_lang !== "auto"
            ? output.detected_source_lang
            : targetLang === "th"
              ? "en"
              : "th")
        : sourceLang;

    const nextSource = targetLang;
    const nextTarget = resolvedSource;
    sourceLang = nextSource;
    targetLang = nextTarget;
    savePrefs(sourceLang, targetLang);

    if (output?.translated_text.trim()) {
      sourceText = output.translated_text;
      output = null;
      void runTranslate(false);
    } else if (sourceText.trim()) {
      void runTranslate(false);
    }
  }

  async function handlePaste() {
    if (!navigator.clipboard) return;
    try {
      const clip = await navigator.clipboard.readText();
      if (clip) {
        sourceText = clip;
        void runTranslate(true);
      }
    } catch {
      flashNotice("Clipboard unavailable");
    }
  }

  async function handleCopyOutput() {
    if (!output?.translated_text || !navigator.clipboard) return;
    try {
      await navigator.clipboard.writeText(output.translated_text);
      flashNotice("Copied translation");
    } catch {
      flashNotice("Clipboard unavailable");
    }
  }

  async function handleSendToWork() {
    if (!output?.translated_text) return;
    try {
      await translateSendToWork(
        sourceText,
        output.translated_text,
        output.detected_source_lang || sourceLang,
        effectiveTargetLang,
      );
      flashNotice("Queued for .work board");
    } catch (err) {
      errorText = String(err);
    }
  }

  async function handleOpenWeb() {
    try {
      await translateOpenWeb(sourceLang, effectiveTargetLang, sourceText);
    } catch (err) {
      errorText = String(err);
    }
  }

  async function togglePin() {
    pinned = !pinned;
    if (isTauriRuntime()) {
      try {
        await getCurrentWindow().setAlwaysOnTop(pinned);
      } catch {
        // ignore if unsupported
      }
    }
  }

  function handleClear() {
    if (debounceTimer !== null) {
      clearTimeout(debounceTimer);
      debounceTimer = null;
    }
    reqSeq += 1;
    sourceText = "";
    output = null;
    errorText = null;
    loading = false;
    inputEl?.focus();
  }

  function applyHistoryItem(item: TranslateHistoryItem) {
    sourceLang = item.source_lang || "auto";
    targetLang = item.target_lang || "th";
    savePrefs(sourceLang, targetLang);
    sourceText = item.source_text;
    showHistory = false;
    void runTranslate(false);
  }

  function clearHistory() {
    history = [];
    saveHistory([]);
  }

  function handleHeaderDrag(e: MouseEvent) {
    if (e.button !== 0 || !isTauriRuntime()) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest("button, select, input")) return;
    void getCurrentWindow().startDragging();
  }

  function closePopup() {
    if (isTauriRuntime()) {
      void getCurrentWindow().close();
    } else {
      window.close();
    }
  }

  function handleGlobalKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      if (showHistory) {
        showHistory = false;
      } else {
        closePopup();
      }
    }
  }

  onMount(() => {
    disposed = false;
    window.addEventListener("keydown", handleGlobalKeydown);
    requestAnimationFrame(() => inputEl?.focus());
  });

  onDestroy(() => {
    disposed = true;
    if (debounceTimer !== null) clearTimeout(debounceTimer);
    if (noticeTimer !== null) clearTimeout(noticeTimer);
    window.removeEventListener("keydown", handleGlobalKeydown);
  });
</script>

<div class="tr-shell">
  <!-- Draggable Matte Charcoal Header -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header class="tr-header" onmousedown={handleHeaderDrag}>
    <div class="tr-title-group">
      <svg class="tr-brand-ico" viewBox="0 0 20 20" fill="none" aria-hidden="true">
        <path d="M3 5.5H10.5M6.8 3.5V5.5M9 5.5C8.3 8.6 6.5 11.1 3.7 13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        <path d="M11 16L13.9 8.8L16.8 16M12 13.6H15.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
      <span class="tr-title">Translate</span>
      <span class="tr-kbd">{shell.settings.keybind_translator || "Alt+T"}</span>
    </div>

    <div class="tr-head-actions">
      <button
        type="button"
        class={["tr-head-btn", showHistory && "active"]}
        title="Recent translations"
        onclick={() => (showHistory = !showHistory)}
      >
        Hist ({history.length})
      </button>

      <button
        type="button"
        class="tr-head-btn"
        title="Open full Google Translate in Browser (Hybrid Web fallback)"
        onclick={() => void handleOpenWeb()}
      >
        Web ↗
      </button>

      <button
        type="button"
        class={["tr-ico-btn", pinned && "pinned"]}
        title={pinned ? "Pinned always on top (click to unpin)" : "Pin always on top"}
        aria-label="Toggle always on top"
        aria-pressed={pinned}
        onclick={() => void togglePin()}
      >
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M5.5 2.6H10.5L9.8 6.8L12 8.6V9.8H8.5V13.4H7.5V9.8H4V8.6L6.2 6.8L5.5 2.6Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
        </svg>
      </button>

      <button
        type="button"
        class="tr-ico-btn close"
        title="Close (Esc / Alt+T)"
        aria-label="Close Translate"
        onclick={closePopup}
      >
        <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
          <path d="M3.2 3.2L10.8 10.8M10.8 3.2L3.2 10.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
      </button>
    </div>
  </header>

  <!-- Language Selection Row -->
  <div class="lang-bar">
    <select
      class="lang-select"
      aria-label="Source language"
      value={sourceLang}
      onchange={(e) => handleSourceLangChange(e.currentTarget.value)}
    >
      <option value="auto">
        {output?.detected_source_lang && sourceLang === "auto"
          ? `Auto (${langName(output.detected_source_lang)})`
          : "Auto Detect"}
      </option>
      {#each LANGUAGES as lang (lang.code)}
        <option value={lang.code}>{lang.label}</option>
      {/each}
    </select>

    <button
      type="button"
      class="swap-btn"
      title="Swap languages &amp; text"
      aria-label="Swap languages"
      onclick={handleSwap}
    >
      <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <path d="M3 5.5H13M13 5.5L10.4 3M13 5.5L10.4 8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
        <path d="M13 10.5H3M3 10.5L5.6 8M3 10.5L5.6 13" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>

    <select
      class="lang-select"
      aria-label="Target language"
      value={targetLang}
      onchange={(e) => handleTargetLangChange(e.currentTarget.value)}
    >
      {#each LANGUAGES as lang (lang.code)}
        <option value={lang.code}>{lang.label}</option>
      {/each}
    </select>
  </div>

  <!-- Optional History Drawer -->
  {#if showHistory}
    <div class="hist-drawer">
      <div class="hist-head">
        <span>Recent Translations</span>
        {#if history.length > 0}
          <button type="button" class="mini-act" onclick={clearHistory}>Clear</button>
        {/if}
      </div>
      {#if history.length === 0}
        <p class="hist-empty">No translation history yet.</p>
      {:else}
        <div class="hist-list">
          {#each history as item (item.id)}
            <button type="button" class="hist-row" onclick={() => applyHistoryItem(item)}>
              <div class="hist-pair">
                {item.source_lang.toUpperCase()} → {item.target_lang.toUpperCase()}
              </div>
              <div class="hist-src">{item.source_text}</div>
              <div class="hist-dst">{item.translated_text}</div>
            </button>
          {/each}
        </div>
      {/if}
    </div>
  {/if}

  <!-- Source Input Pane -->
  <div class="tr-pane">
    <textarea
      bind:this={inputEl}
      bind:value={sourceText}
      class="tr-textarea"
      placeholder="Type or paste text to translate... (Ctrl+Enter)"
      maxlength="5000"
      spellcheck="false"
      oninput={scheduleTranslate}
      onkeydown={(e) => {
        if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
          e.preventDefault();
          void runTranslate(true);
        }
      }}
    ></textarea>
    <div class="pane-foot">
      <span class="char-count">{sourceText.length} / 5000</span>
      <div class="pane-btns">
        <button type="button" class="mini-act" onclick={() => void handlePaste()}>Paste</button>
        {#if sourceText}
          <button type="button" class="mini-act" onclick={handleClear}>Clear</button>
        {/if}
        <button
          type="button"
          class="mini-act primary"
          disabled={!sourceText.trim() || loading}
          onclick={() => void runTranslate(true)}
        >
          {loading ? "..." : "Translate"}
        </button>
      </div>
    </div>
  </div>

  <!-- Translated Output Pane -->
  <div class="tr-pane output-pane">
    <div class="out-body">
      {#if errorText}
        <div class="err-box">
          <span>{errorText}</span>
          <button type="button" class="mini-act primary" onclick={() => void handleOpenWeb()}>
            Open Web Translate ↗
          </button>
        </div>
      {:else if loading && !output}
        <span class="out-placeholder">Translating...</span>
      {:else if output?.translated_text}
        <div class="out-text">{output.translated_text}</div>
      {:else}
        <span class="out-placeholder">Translation appears here automatically.</span>
      {/if}
    </div>

    <div class="pane-foot">
      <div class="out-meta">
        {#if notice}
          <span class="notice-pill">{notice}</span>
        {:else if output?.provider && output.provider !== "Idle"}
          <span class="provider-chip">
            {output.provider}{output.from_cache ? " · cached" : ""}{output.target_lang.toLowerCase() !== targetLang.toLowerCase() ? ` · → ${output.target_lang.toUpperCase()}` : ""}
          </span>
        {/if}
      </div>

      <div class="pane-btns">
        <button
          type="button"
          class="mini-act"
          disabled={!output?.translated_text}
          onclick={() => void handleCopyOutput()}
        >
          Copy
        </button>
        <button
          type="button"
          class="mini-act"
          disabled={!output?.translated_text}
          title="Queue bilingual note to .work board"
          onclick={() => void handleSendToWork()}
        >
          To .work
        </button>
      </div>
    </div>
  </div>
</div>

<style>
  .tr-shell {
    width: 100%;
    height: 100%;
    background: #141519;
    border: 1px solid rgba(255, 255, 255, 0.14);
    color: #f4f4f6;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 0 10px 10px;
    overflow: hidden;
    user-select: none;
  }

  .tr-header {
    height: 36px;
    margin: 0 -10px;
    padding: 0 8px 0 11px;
    background: #1e1f24;
    border-bottom: 1px solid rgba(255, 255, 255, 0.09);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
  }

  .tr-title-group {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .tr-brand-ico {
    width: 15px;
    height: 15px;
    color: #d4d4d8;
    flex-shrink: 0;
  }

  .tr-title {
    font-size: 12.5px;
    font-weight: 600;
    color: #ffffff;
  }

  .tr-kbd {
    font-size: 10px;
    font-family: var(--font-mono);
    padding: 1px 5px;
    border-radius: 5px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #9ca3af;
  }

  .tr-head-actions {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .tr-head-btn {
    height: 24px;
    padding: 0 8px;
    border-radius: 6px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #d4d4d8;
    font-size: 11px;
    font-weight: 500;
  }

  .tr-head-btn:hover,
  .tr-head-btn.active {
    background: #33353e;
    border-color: rgba(255, 255, 255, 0.22);
    color: #ffffff;
  }

  .tr-ico-btn {
    width: 24px;
    height: 24px;
    padding: 0;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: #a1a1aa;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .tr-ico-btn svg {
    width: 13px;
    height: 13px;
  }

  .tr-ico-btn:hover {
    background: rgba(255, 255, 255, 0.1);
    color: #ffffff;
  }

  .tr-ico-btn.pinned {
    color: #ffffff;
    background: rgba(255, 255, 255, 0.1);
    border-color: rgba(255, 255, 255, 0.18);
  }

  .tr-ico-btn.close:hover {
    background: #dc2626;
    border-color: transparent;
    color: #ffffff;
  }

  .lang-bar {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    gap: 6px;
    align-items: center;
    flex-shrink: 0;
  }

  .lang-select {
    height: 30px;
    padding: 0 9px;
    border-radius: 8px;
    background: #1e1f24;
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #f4f4f6;
    font-size: 12px;
    min-width: 0;
  }

  .lang-select:focus {
    outline: none;
    border-color: rgba(255, 255, 255, 0.34);
  }

  .swap-btn {
    width: 30px;
    height: 30px;
    padding: 0;
    border-radius: 8px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #e4e4e7;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .swap-btn svg {
    width: 14px;
    height: 14px;
  }

  .swap-btn:hover {
    background: #33353e;
    border-color: rgba(255, 255, 255, 0.24);
    color: #ffffff;
  }

  .hist-drawer {
    background: #1c1d22;
    border: 1px solid rgba(255, 255, 255, 0.1);
    border-radius: 9px;
    padding: 7px 8px;
    max-height: 146px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    overflow: hidden;
    flex-shrink: 0;
  }

  .hist-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11px;
    font-weight: 600;
    color: #9ca3af;
  }

  .hist-empty {
    margin: 4px 0;
    font-size: 11.5px;
    color: #9ca3af;
  }

  .hist-list {
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .hist-row {
    width: 100%;
    padding: 5px 7px;
    border-radius: 7px;
    background: #24252b;
    border: 1px solid rgba(255, 255, 255, 0.06);
    text-align: left;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .hist-row:hover {
    background: #2d2f38;
    border-color: rgba(255, 255, 255, 0.16);
  }

  .hist-pair {
    font-family: var(--font-mono);
    font-size: 9.5px;
    color: #9ca3af;
  }

  .hist-src {
    font-size: 11.5px;
    color: #d4d4d8;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hist-dst {
    font-size: 11.5px;
    color: #ffffff;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tr-pane {
    flex: 1;
    min-height: 0;
    background: #1c1d22;
    border: 1px solid rgba(255, 255, 255, 0.1);
    border-radius: 10px;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .output-pane {
    background: #212228;
  }

  .tr-textarea {
    flex: 1;
    min-height: 0;
    width: 100%;
    border: none;
    background: transparent;
    padding: 10px 11px;
    resize: none;
    font-size: 13.5px;
    line-height: 1.5;
    color: #f4f4f6;
    user-select: text;
  }

  .tr-textarea:focus {
    outline: none;
  }

  .out-body {
    flex: 1;
    min-height: 0;
    padding: 10px 11px;
    overflow-y: auto;
    user-select: text;
  }

  .out-text {
    font-size: 14px;
    line-height: 1.55;
    color: #ffffff;
    white-space: pre-wrap;
    word-break: break-word;
  }

  .out-placeholder {
    font-size: 12.5px;
    color: #71717a;
  }

  .err-box {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    font-size: 12px;
    color: #fca5a5;
    line-height: 1.45;
  }

  .pane-foot {
    height: 34px;
    padding: 0 9px;
    border-top: 1px solid rgba(255, 255, 255, 0.07);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
  }

  .char-count {
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: #71717a;
  }

  .out-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .provider-chip {
    font-family: var(--font-mono);
    font-size: 10px;
    padding: 2px 6px;
    border-radius: 5px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.08);
    color: #9ca3af;
  }

  .notice-pill {
    font-size: 11px;
    color: #86efac;
  }

  .pane-btns {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .mini-act {
    height: 24px;
    padding: 0 9px;
    border-radius: 6px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #d4d4d8;
    font-size: 11.5px;
    font-weight: 500;
  }

  .mini-act:hover:not(:disabled) {
    background: #33353e;
    border-color: rgba(255, 255, 255, 0.22);
    color: #ffffff;
  }

  .mini-act:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .mini-act.primary {
    background: #ffffff;
    border-color: #ffffff;
    color: #18191e;
    font-weight: 600;
  }

  .mini-act.primary:hover:not(:disabled) {
    background: #e8e9ee;
  }
</style>
