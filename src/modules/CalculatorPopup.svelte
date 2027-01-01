<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    calcClearHistory,
    calcClearVariables,
    calcDeleteVariable,
    calcEvaluate,
    calcGetState,
    calcSetAngleMode,
    calcSetExpression,
    isTauriRuntime,
    onCalcStateChanged,
  } from "../lib/api";
  import { matchesKeybind } from "../lib/keybinds";
  import { shell } from "../lib/stores/shell.svelte";
  import type {
    AngleMode,
    CalcHistoryEntry,
    CalcStateSnapshot,
    CalcVariable,
  } from "../lib/types";

  let angleMode = $state<AngleMode>("deg");
  let expression = $state("");
  let lastResult = $state("");
  let lastIsApprox = $state(false);
  let history = $state<CalcHistoryEntry[]>([]);
  let variables = $state<CalcVariable[]>([]);
  let errorText = $state<string | null>(null);
  let copyNotice = $state(false);
  let drawer = $state<"none" | "history" | "vars">("none");
  let historyCursor = $state(-1);
  let pinned = $state(true);

  let inputEl: HTMLInputElement | undefined;
  let unlistenState: (() => void) | null = null;
  let draftTimer: ReturnType<typeof setTimeout> | null = null;
  let copyTimer: ReturnType<typeof setTimeout> | null = null;
  let disposed = false;

  function applyState(snap: CalcStateSnapshot, overwriteInput = false) {
    angleMode = snap.angle_mode;
    if (overwriteInput) {
      expression = snap.expression;
    }
    lastResult = snap.last_result;
    lastIsApprox = snap.last_is_approx;
    history = snap.history;
    variables = snap.variables;
  }

  function scheduleSaveDraft(value: string) {
    if (draftTimer !== null) clearTimeout(draftTimer);
    draftTimer = setTimeout(() => {
      draftTimer = null;
      void calcSetExpression(value).catch(() => {});
    }, 220);
  }

  function flushDraftNow() {
    if (draftTimer !== null) {
      clearTimeout(draftTimer);
      draftTimer = null;
    }
    void calcSetExpression(expression).catch(() => {});
  }

  function insertAtCursor(snippet: string) {
    errorText = null;
    historyCursor = -1;
    if (!inputEl) {
      expression += snippet;
      scheduleSaveDraft(expression);
      return;
    }
    const start = inputEl.selectionStart ?? expression.length;
    const end = inputEl.selectionEnd ?? expression.length;
    const next = expression.slice(0, start) + snippet + expression.slice(end);
    expression = next;
    scheduleSaveDraft(next);
    const nextPos = start + snippet.length;
    requestAnimationFrame(() => {
      if (!disposed && inputEl) {
        inputEl.focus();
        inputEl.setSelectionRange(nextPos, nextPos);
      }
    });
  }

  function backspaceAtCursor() {
    errorText = null;
    historyCursor = -1;
    if (!expression) return;
    if (!inputEl) {
      expression = expression.slice(0, -1);
      scheduleSaveDraft(expression);
      return;
    }
    const start = inputEl.selectionStart ?? expression.length;
    const end = inputEl.selectionEnd ?? expression.length;
    if (start !== end) {
      expression = expression.slice(0, start) + expression.slice(end);
      scheduleSaveDraft(expression);
      requestAnimationFrame(() => {
        inputEl?.focus();
        inputEl?.setSelectionRange(start, start);
      });
    } else if (start > 0) {
      expression = expression.slice(0, start - 1) + expression.slice(start);
      scheduleSaveDraft(expression);
      const nextPos = start - 1;
      requestAnimationFrame(() => {
        inputEl?.focus();
        inputEl?.setSelectionRange(nextPos, nextPos);
      });
    }
  }

  function clearInput() {
    expression = "";
    errorText = null;
    historyCursor = -1;
    scheduleSaveDraft("");
    inputEl?.focus();
  }

  async function handleEvaluate() {
    const trimmed = expression.trim();
    if (!trimmed) return;
    errorText = null;
    historyCursor = -1;
    if (draftTimer !== null) {
      clearTimeout(draftTimer);
      draftTimer = null;
    }
    try {
      const out = await calcEvaluate(trimmed);
      if (disposed) return;
      applyState(out.state, true);
    } catch (err) {
      if (!disposed) {
        errorText = String(err);
      }
    } finally {
      if (!disposed) {
        inputEl?.focus();
      }
    }
  }

  async function handleToggleAngleMode() {
    const next: AngleMode = angleMode === "deg" ? "rad" : "deg";
    errorText = null;
    try {
      const snap = await calcSetAngleMode(next);
      if (!disposed) applyState(snap, false);
    } catch (err) {
      if (!disposed) errorText = String(err);
    }
    inputEl?.focus();
  }

  async function handleCopyResult() {
    if (!lastResult || !navigator.clipboard) return;
    try {
      await navigator.clipboard.writeText(lastResult);
      copyNotice = true;
      if (copyTimer !== null) clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        copyNotice = false;
      }, 1400);
    } catch {
      // Ignore clipboard failures
    }
  }

  async function handleClearHistory() {
    try {
      const snap = await calcClearHistory();
      if (!disposed) applyState(snap, false);
    } catch (err) {
      if (!disposed) errorText = String(err);
    }
  }

  async function handleClearVariables() {
    try {
      const snap = await calcClearVariables();
      if (!disposed) applyState(snap, false);
    } catch (err) {
      if (!disposed) errorText = String(err);
    }
  }

  async function handleDeleteVariable(name: string) {
    try {
      const snap = await calcDeleteVariable(name);
      if (!disposed) applyState(snap, false);
    } catch (err) {
      if (!disposed) errorText = String(err);
    }
  }

  function handleInputKeydown(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      void handleEvaluate();
    } else if (e.key === "ArrowUp" && history.length > 0) {
      e.preventDefault();
      const nextIdx = Math.min(historyCursor + 1, history.length - 1);
      historyCursor = nextIdx;
      expression = history[nextIdx].expression;
      errorText = null;
    } else if (e.key === "ArrowDown" && historyCursor >= 0) {
      e.preventDefault();
      const nextIdx = historyCursor - 1;
      historyCursor = nextIdx;
      expression = nextIdx >= 0 ? history[nextIdx].expression : "";
      errorText = null;
    }
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (e.repeat) return;
    // Flush draft immediately when toggling calculator off via its configured shortcut
    if (matchesKeybind(e, shell.settings.keybind_calculator || "Alt+C")) {
      flushDraftNow();
      return;
    }
    if (e.key === "Escape") {
      e.preventDefault();
      if (drawer !== "none") {
        drawer = "none";
      } else if (expression.length > 0) {
        clearInput();
      } else {
        void handleCloseCalc();
      }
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

  function handleBeforeUnload() {
    flushDraftNow();
  }

  onMount(async () => {
    disposed = false;
    window.addEventListener("beforeunload", handleBeforeUnload);
    window.addEventListener("keydown", handleWindowKeydown);
    try {
      const snap = await calcGetState();
      if (disposed) return;
      applyState(snap, true);

      const off = await onCalcStateChanged((nextSnap) => {
        if (!disposed) applyState(nextSnap, false);
      });
      if (disposed) {
        off();
        return;
      }
      unlistenState = off;
    } catch (err) {
      if (!disposed) errorText = String(err);
    }
    requestAnimationFrame(() => {
      if (!disposed) inputEl?.focus();
    });
  });

  function handleTitleMouseDown(e: MouseEvent) {
    if (e.button !== 0 || !isTauriRuntime()) return;
    if ((e.target as HTMLElement | null)?.closest("button")) return;
    void getCurrentWindow().startDragging();
  }

  async function handleCloseCalc() {
    flushDraftNow();
    if (isTauriRuntime()) {
      await getCurrentWindow().close();
    } else {
      window.close();
    }
  }

  onDestroy(() => {
    flushDraftNow();
    disposed = true;
    window.removeEventListener("beforeunload", handleBeforeUnload);
    window.removeEventListener("keydown", handleWindowKeydown);
    if (copyTimer !== null) clearTimeout(copyTimer);
    unlistenState?.();
    unlistenState = null;
  });
</script>

<div class="calc-shell">
  <!-- Draggable Matte Charcoal Header (matching TranslatePopup) -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header class="calc-titlebar" onmousedown={handleTitleMouseDown}>
    <div class="calc-title-group">
      <svg class="calc-brand-ico" viewBox="0 0 20 20" fill="none" aria-hidden="true">
        <rect x="3.5" y="2.2" width="13" height="15.6" rx="2.2" stroke="currentColor" stroke-width="1.5" />
        <rect x="5.8" y="4.8" width="8.4" height="3" rx="0.7" fill="currentColor" opacity="0.85" />
        <circle cx="6.8" cy="11" r="0.95" fill="currentColor" />
        <circle cx="10" cy="11" r="0.95" fill="currentColor" />
        <circle cx="13.2" cy="11" r="0.95" fill="currentColor" />
        <circle cx="6.8" cy="14.2" r="0.95" fill="currentColor" />
        <circle cx="10" cy="14.2" r="0.95" fill="currentColor" />
        <circle cx="13.2" cy="14.2" r="0.95" fill="currentColor" />
      </svg>
      <span class="calc-title">Calculator</span>
      <span class="calc-kbd">{shell.settings.keybind_calculator || "Alt+C"}</span>
    </div>

    <div class="calc-head-actions">
      <button
        type="button"
        class={["calc-ico-btn", pinned && "pinned"]}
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
        class="calc-ico-btn close"
        title={`Close Calculator (${shell.settings.keybind_calculator || "Alt+C"})`}
        aria-label="Close Calculator"
        onclick={() => void handleCloseCalc()}
      >
        ×
      </button>
    </div>
  </header>

  <header class="calc-bar">
    <button
      class={["mode-btn", "primary"]}
      title="Toggle Degrees / Radians"
      onclick={handleToggleAngleMode}
    >
      {angleMode.toUpperCase()}
    </button>

    <div class="bar-group">
      <button
        class={["bar-btn", drawer === "history" && "active"]}
        onclick={() => (drawer = drawer === "history" ? "none" : "history")}
      >
        Hist ({history.length})
      </button>
      <button
        class={["bar-btn", drawer === "vars" && "active"]}
        onclick={() => (drawer = drawer === "vars" ? "none" : "vars")}
      >
        Vars ({variables.length})
      </button>
      <button
        class="bar-btn"
        disabled={!lastResult}
        title="Copy result"
        onclick={handleCopyResult}
      >
        {copyNotice ? "Copied" : "Copy"}
      </button>
    </div>
  </header>

  <section class="display" aria-label="Calculator display">
    <input
      class="expr-input"
      bind:this={inputEl}
      bind:value={expression}
      oninput={() => {
        errorText = null;
        historyCursor = -1;
        scheduleSaveDraft(expression);
      }}
      onkeydown={handleInputKeydown}
      placeholder="e.g. sin(30) + 2pi, x = 9.81"
      spellcheck="false"
      autocomplete="off"
    />

    <div class="result-row">
      {#if errorText}
        <span class="err-msg" title={errorText}>{errorText}</span>
      {:else if lastResult}
        <span class="approx-tag" title={lastIsApprox ? "f64 approximation" : "Exact Decimal"}>
          {lastIsApprox ? "≈" : "="}
        </span>
        <span class="result-val" title={lastResult}>{lastResult}</span>
      {:else}
        <span class="result-placeholder">0</span>
      {/if}
    </div>
  </section>

  {#if drawer === "history"}
    <section class="drawer" aria-label="Calculation history">
      <div class="drawer-head">
        <span>History</span>
        <button class="mini-btn" disabled={history.length === 0} onclick={handleClearHistory}>
          Clear
        </button>
      </div>
      {#if history.length === 0}
        <p class="drawer-empty">No history yet.</p>
      {:else}
        <ul class="drawer-list">
          {#each history as item (item.id)}
            <li>
              <button
                class="drawer-item ghost"
                onclick={() => {
                  expression = item.expression;
                  scheduleSaveDraft(item.expression);
                  drawer = "none";
                  inputEl?.focus();
                }}
              >
                <span class="hist-expr">{item.expression}</span>
                <span class="hist-res">
                  {item.is_approx ? "≈ " : "= "}{item.result}
                </span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  {:else if drawer === "vars"}
    <section class="drawer" aria-label="Session variables">
      <div class="drawer-head">
        <span>Variables (type e.g. x = 5)</span>
        <button class="mini-btn" disabled={variables.length === 0} onclick={handleClearVariables}>
          Clear
        </button>
      </div>
      {#if variables.length === 0}
        <p class="drawer-empty">No variables stored. Use <code>x = 12.5</code> to save.</p>
      {:else}
        <ul class="drawer-list">
          {#each variables as v (v.name)}
            <li class="var-row">
              <button
                class="drawer-item ghost"
                onclick={() => {
                  insertAtCursor(v.name);
                  drawer = "none";
                }}
              >
                <span class="hist-expr">{v.name}</span>
                <span class="hist-res">{v.is_approx ? "≈ " : "= "}{v.value}</span>
              </button>
              <button
                class="mini-btn ghost"
                title="Delete variable"
                onclick={() => handleDeleteVariable(v.name)}
              >
                ×
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  {/if}

  <section class="keypad" aria-label="Scientific keypad">
    <!-- Row 1: Primary trig & logs -->
    <button class="fn" onclick={() => insertAtCursor("sin(")}>sin</button>
    <button class="fn" onclick={() => insertAtCursor("cos(")}>cos</button>
    <button class="fn" onclick={() => insertAtCursor("tan(")}>tan</button>
    <button class="fn" onclick={() => insertAtCursor("ln(")}>ln</button>
    <button class="fn" onclick={() => insertAtCursor("log(")}>log</button>

    <!-- Row 2: Inverse trig, root, power -->
    <button class="fn" onclick={() => insertAtCursor("asin(")}>asin</button>
    <button class="fn" onclick={() => insertAtCursor("acos(")}>acos</button>
    <button class="fn" onclick={() => insertAtCursor("atan(")}>atan</button>
    <button class="fn" onclick={() => insertAtCursor("sqrt(")}>√</button>
    <button class="fn" onclick={() => insertAtCursor("^")}>x^y</button>

    <!-- Row 3: Grouping, constants, factorial -->
    <button class="fn" onclick={() => insertAtCursor("(")}>(</button>
    <button class="fn" onclick={() => insertAtCursor(")")}>)</button>
    <button class="fn" onclick={() => insertAtCursor("pi")}>π</button>
    <button class="fn" onclick={() => insertAtCursor("e")}>e</button>
    <button class="fn" onclick={() => insertAtCursor("!")}>x!</button>

    <!-- Row 4: 7 8 9 ⌫ AC -->
    <button class="num" onclick={() => insertAtCursor("7")}>7</button>
    <button class="num" onclick={() => insertAtCursor("8")}>8</button>
    <button class="num" onclick={() => insertAtCursor("9")}>9</button>
    <button class="op" title="Backspace" onclick={backspaceAtCursor}>⌫</button>
    <button class="op" title="Clear input (Esc)" onclick={clearInput}>AC</button>

    <!-- Row 5: 4 5 6 × ÷ -->
    <button class="num" onclick={() => insertAtCursor("4")}>4</button>
    <button class="num" onclick={() => insertAtCursor("5")}>5</button>
    <button class="num" onclick={() => insertAtCursor("6")}>6</button>
    <button class="op" onclick={() => insertAtCursor("*")}>×</button>
    <button class="op" onclick={() => insertAtCursor("/")}>÷</button>

    <!-- Row 6: 1 2 3 + − -->
    <button class="num" onclick={() => insertAtCursor("1")}>1</button>
    <button class="num" onclick={() => insertAtCursor("2")}>2</button>
    <button class="num" onclick={() => insertAtCursor("3")}>3</button>
    <button class="op" onclick={() => insertAtCursor("+")}>+</button>
    <button class="op" onclick={() => insertAtCursor("-")}>−</button>

    <!-- Row 7: 0 . ANS % = -->
    <button class="num" onclick={() => insertAtCursor("0")}>0</button>
    <button class="num" onclick={() => insertAtCursor(".")}>.</button>
    <button class="fn" onclick={() => insertAtCursor("ans")}>ANS</button>
    <button class="op" onclick={() => insertAtCursor("%")}>%</button>
    <button class="primary eq" onclick={() => void handleEvaluate()}>=</button>
  </section>
</div>

<style>
  .calc-shell {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    padding: 0 10px 10px;
    gap: 8px;
    background: #16171b;
    border: 1px solid rgba(255, 255, 255, 0.11);
    color: #f4f4f6;
    user-select: none;
  }

  .calc-titlebar {
    height: 36px;
    margin: 0 -10px;
    padding: 0 8px 0 12px;
    background: #1b1c21;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
  }

  .calc-title-group {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .calc-brand-ico {
    width: 15px;
    height: 15px;
    color: #d4d4d8;
    flex-shrink: 0;
  }

  .calc-title {
    font-size: 12.5px;
    font-weight: 600;
    color: #f4f4f6;
    letter-spacing: 0.01em;
  }

  .calc-kbd {
    font-family: var(--font-mono);
    font-size: 10px;
    color: #9ca3af;
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.09);
    border-radius: 5px;
    padding: 1px 5px;
  }

  .calc-head-actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .calc-ico-btn {
    width: 24px;
    height: 24px;
    padding: 0;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: #a1a1aa;
    font-size: 15px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .calc-ico-btn svg {
    width: 13px;
    height: 13px;
  }

  .calc-ico-btn:hover {
    background: rgba(255, 255, 255, 0.08);
    color: #ffffff;
  }

  .calc-ico-btn.pinned {
    color: #f4f4f6;
    background: rgba(255, 255, 255, 0.12);
    border-color: rgba(255, 255, 255, 0.14);
  }

  .calc-ico-btn.close:hover {
    background: #dc2626;
    border-color: #dc2626;
    color: #ffffff;
  }

  .calc-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    flex-shrink: 0;
  }

  .bar-group {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .mode-btn,
  .bar-btn {
    padding: 3px 8px;
    font-size: 11px;
    font-family: var(--font-mono);
    font-weight: 600;
    border-radius: 6px;
    background: #1e1f24;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #d4d4d8;
  }

  .mode-btn:hover,
  .bar-btn:hover:not(:disabled) {
    background: #27282f;
    color: #ffffff;
  }

  .mode-btn.primary,
  .bar-btn.active {
    background: #f4f4f6;
    color: #111215;
    border-color: #f4f4f6;
  }

  .bar-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .display {
    border: 1px solid rgba(255, 255, 255, 0.09);
    border-radius: 10px;
    background: #121317;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    flex-shrink: 0;
  }

  .expr-input {
    width: 100%;
    border: none;
    background: transparent;
    padding: 0;
    font-family: var(--font-mono);
    font-size: 15px;
    color: #f4f4f6;
    user-select: text;
  }

  .expr-input::placeholder {
    color: #6b7280;
  }

  .expr-input:focus {
    outline: none;
    border-color: transparent;
  }

  .result-row {
    display: flex;
    align-items: baseline;
    justify-content: flex-end;
    gap: 6px;
    min-height: 28px;
    font-family: var(--font-mono);
    overflow: hidden;
  }

  .approx-tag {
    color: #9ca3af;
    font-size: 14px;
    flex-shrink: 0;
  }

  .result-val {
    font-size: 22px;
    font-weight: 700;
    color: #ffffff;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    user-select: text;
  }

  .result-placeholder {
    font-size: 22px;
    color: #52525b;
  }

  .err-msg {
    font-size: 12px;
    color: #fca5a5;
    background: rgba(220, 38, 38, 0.16);
    border: 1px solid rgba(248, 113, 113, 0.25);
    padding: 2px 7px;
    border-radius: 6px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .drawer {
    border: 1px solid rgba(255, 255, 255, 0.09);
    border-radius: 10px;
    background: #1b1c21;
    padding: 7px 9px;
    max-height: 150px;
    display: flex;
    flex-direction: column;
    gap: 5px;
    overflow: hidden;
    flex-shrink: 0;
  }

  .drawer-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11px;
    color: #9ca3af;
    font-family: var(--font-mono);
  }

  .drawer-empty {
    margin: 4px 0;
    font-size: 12px;
    color: #71717a;
  }

  .drawer-list {
    list-style: none;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .var-row {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .drawer-item {
    width: 100%;
    flex: 1;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    padding: 4px 6px;
    border-radius: 6px;
    font-family: var(--font-mono);
    font-size: 12px;
    text-align: left;
  }

  .hist-expr {
    color: #a1a1aa;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hist-res {
    color: #f4f4f6;
    font-weight: 600;
    flex-shrink: 0;
  }

  .mini-btn {
    padding: 1px 6px;
    font-size: 11px;
    font-family: var(--font-mono);
    border-radius: 5px;
  }

  .keypad {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    grid-template-rows: repeat(7, minmax(0, 1fr));
    gap: 5px;
  }

  .keypad button {
    padding: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    font-family: var(--font-mono);
    font-size: 13px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.08);
    color: #f4f4f6;
    transition: background 110ms ease, border-color 110ms ease;
  }

  .keypad button.fn {
    background: #1b1c21;
    color: #a1a1aa;
    font-size: 12px;
  }

  .keypad button.fn:hover {
    color: #ffffff;
    background: #25262d;
    border-color: rgba(255, 255, 255, 0.14);
  }

  .keypad button.num {
    background: #22242a;
    font-size: 15px;
    font-weight: 600;
  }

  .keypad button.num:hover {
    background: #2c2e36;
    border-color: rgba(255, 255, 255, 0.16);
  }

  .keypad button.op {
    background: #292b33;
    font-size: 15px;
    font-weight: 600;
  }

  .keypad button.op:hover {
    background: #343741;
    border-color: rgba(255, 255, 255, 0.18);
  }

  .keypad button.eq {
    background: #f4f4f6;
    color: #111215;
    border-color: #f4f4f6;
    font-size: 17px;
    font-weight: 700;
  }

  .keypad button.eq:hover {
    background: #ffffff;
  }
</style>
