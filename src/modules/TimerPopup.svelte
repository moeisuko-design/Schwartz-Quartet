<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    isTauriRuntime,
    onTimerStateChanged,
    timerCancel,
    timerGetState,
    timerPause,
    timerResume,
    timerStart,
  } from "../lib/api";
  import { shell } from "../lib/stores/shell.svelte";
  import type { TimerStateSnapshot } from "../lib/types";

  const PRESETS: { label: string; sec: number }[] = [
    { label: "5m", sec: 5 * 60 },
    { label: "15m", sec: 15 * 60 },
    { label: "25m", sec: 25 * 60 },
    { label: "45m", sec: 45 * 60 },
    { label: "1h", sec: 60 * 60 },
  ];

  let snap = $state<TimerStateSnapshot>({
    duration_ms: 25 * 60 * 1000,
    remaining_ms: 25 * 60 * 1000,
    end_at_ms: null,
    status: "idle",
    label: "Timer",
  });

  // iPhone-style 3-column drum picker state (Hours 0..23, Minutes 0..59, Seconds 0..59)
  let hours = $state(0);
  let minutes = $state(25);
  let seconds = $state(0);
  let labelInput = $state("Timer");
  let editingCol = $state<"h" | "m" | "s" | null>(null);
  let editDraft = $state("");

  let pinned = $state(true);
  let nowMs = $state(Date.now());

  let unlistenTimer: (() => void) | null = null;
  let tickTimer: ReturnType<typeof setInterval> | null = null;
  let chimeTimer: ReturnType<typeof setInterval> | null = null;
  let audioCtx: AudioContext | null = null;
  let disposed = false;

  function syncPickerFromMs(ms: number) {
    const totalSec = Math.max(0, Math.round(ms / 1000));
    hours = Math.min(23, Math.floor(totalSec / 3600));
    minutes = Math.floor((totalSec % 3600) / 60);
    seconds = totalSec % 60;
  }

  function applySnapshot(next: TimerStateSnapshot) {
    const wasRinging = snap.status === "ringing";
    snap = next;
    if (next.status === "idle") {
      syncPickerFromMs(next.duration_ms);
      labelInput = next.label || "Timer";
    }
    if (next.status === "ringing" && !wasRinging) {
      startChimeLoop();
    } else if (next.status !== "ringing" && wasRinging) {
      stopChimeLoop();
    }
  }

  const pickedMs = $derived(((hours * 3600) + (minutes * 60) + seconds) * 1000);

  const liveRemainingMs = $derived.by(() => {
    if (snap.status === "running" && snap.end_at_ms !== null) {
      return Math.max(0, snap.end_at_ms - nowMs);
    }
    if (snap.status === "ringing") return 0;
    return snap.remaining_ms;
  });

  const progressFraction = $derived.by(() => {
    if (snap.duration_ms <= 0) return 0;
    return Math.min(1, Math.max(0, liveRemainingMs / snap.duration_ms));
  });

  const formattedCountdown = $derived.by(() => {
    const totalSec = Math.ceil(liveRemainingMs / 1000);
    const h = Math.floor(totalSec / 3600);
    const m = Math.floor((totalSec % 3600) / 60);
    const s = totalSec % 60;
    if (h > 0) {
      return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
    }
    return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  });

  const endTimeClock = $derived.by(() => {
    const targetMs =
      snap.status === "running" && snap.end_at_ms !== null
        ? snap.end_at_ms
        : nowMs + liveRemainingMs;
    const d = new Date(targetMs);
    return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  });

  function wrapMod(v: number, mod: number): number {
    return ((v % mod) + mod) % mod;
  }

  function stepColumn(col: "h" | "m" | "s", delta: number) {
    if (col === "h") hours = wrapMod(hours + delta, 24);
    else if (col === "m") minutes = wrapMod(minutes + delta, 60);
    else seconds = wrapMod(seconds + delta, 60);
  }

  function handleColWheel(col: "h" | "m" | "s", e: WheelEvent) {
    e.preventDefault();
    stepColumn(col, e.deltaY > 0 ? 1 : -1);
  }

  function startEditCol(col: "h" | "m" | "s") {
    editingCol = col;
    editDraft = String(col === "h" ? hours : col === "m" ? minutes : seconds);
  }

  function commitEditCol() {
    if (!editingCol) return;
    const n = Number.parseInt(editDraft, 10);
    if (Number.isFinite(n) && n >= 0) {
      if (editingCol === "h") hours = Math.min(23, n);
      else if (editingCol === "m") minutes = Math.min(59, n);
      else seconds = Math.min(59, n);
    }
    editingCol = null;
  }

  function selectPreset(sec: number) {
    syncPickerFromMs(sec * 1000);
  }

  function playBellChimeOnce() {
    try {
      const Ctx = window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
      if (!Ctx) return;
      if (!audioCtx) audioCtx = new Ctx();
      if (audioCtx.state === "suspended") {
        void audioCtx.resume();
      }
      const now = audioCtx.currentTime;
      const freqs = [1046.5, 1318.5, 1568.0];
      freqs.forEach((freq, idx) => {
        if (!audioCtx) return;
        const osc = audioCtx.createOscillator();
        const gain = audioCtx.createGain();
        osc.type = "sine";
        osc.frequency.setValueAtTime(freq, now + idx * 0.11);
        gain.gain.setValueAtTime(0.0001, now + idx * 0.11);
        gain.gain.exponentialRampToValueAtTime(0.11, now + idx * 0.11 + 0.025);
        gain.gain.exponentialRampToValueAtTime(0.0001, now + idx * 0.11 + 0.72);
        osc.connect(gain);
        gain.connect(audioCtx.destination);
        osc.start(now + idx * 0.11);
        osc.stop(now + idx * 0.11 + 0.76);
      });
    } catch {
      // ignore autoplay / audio errors
    }
  }

  function startChimeLoop() {
    stopChimeLoop();
    playBellChimeOnce();
    chimeTimer = setInterval(playBellChimeOnce, 1800);
  }

  function stopChimeLoop() {
    if (chimeTimer !== null) {
      clearInterval(chimeTimer);
      chimeTimer = null;
    }
  }

  async function handleStart() {
    if (pickedMs <= 0) return;
    stopChimeLoop();
    const next = await timerStart(pickedMs, labelInput.trim() || "Timer");
    if (!disposed) applySnapshot(next);
  }

  async function handlePauseOrResume() {
    if (snap.status === "running") {
      const next = await timerPause();
      if (!disposed) applySnapshot(next);
    } else if (snap.status === "paused") {
      const next = await timerResume();
      if (!disposed) applySnapshot(next);
    } else if (snap.status === "ringing") {
      stopChimeLoop();
      const next = await timerStart(snap.duration_ms, snap.label);
      if (!disposed) applySnapshot(next);
    }
  }

  async function handleCancel() {
    stopChimeLoop();
    const next = await timerCancel();
    if (!disposed) applySnapshot(next);
  }

  async function togglePin() {
    pinned = !pinned;
    if (isTauriRuntime()) {
      try {
        await getCurrentWindow().setAlwaysOnTop(pinned);
      } catch {
        // ignore
      }
    }
  }

  function handleHeaderDrag(e: MouseEvent) {
    if (e.button !== 0 || !isTauriRuntime()) return;
    if ((e.target as HTMLElement | null)?.closest("button, input")) return;
    void getCurrentWindow().startDragging();
  }

  async function closePopup() {
    stopChimeLoop();
    if (isTauriRuntime()) {
      await getCurrentWindow().close();
    } else {
      window.close();
    }
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      if (editingCol) {
        editingCol = null;
      } else {
        void closePopup();
      }
    }
  }

  onMount(async () => {
    disposed = false;
    window.addEventListener("keydown", handleWindowKeydown);
    tickTimer = setInterval(() => {
      nowMs = Date.now();
    }, 100);

    try {
      const initial = await timerGetState();
      if (!disposed) applySnapshot(initial);
      const off = await onTimerStateChanged((next) => {
        if (!disposed) applySnapshot(next);
      });
      if (disposed) {
        off();
        return;
      }
      unlistenTimer = off;
    } catch {
      // ignore outside desktop
    }
  });

  onDestroy(() => {
    disposed = true;
    stopChimeLoop();
    if (tickTimer !== null) clearInterval(tickTimer);
    window.removeEventListener("keydown", handleWindowKeydown);
    unlistenTimer?.();
    unlistenTimer = null;
    if (audioCtx) {
      void audioCtx.close().catch(() => {});
      audioCtx = null;
    }
  });

  const RING_R = 94;
  const RING_C = 2 * Math.PI * RING_R;
</script>

{#snippet drumColumn(col: "h" | "m" | "s", value: number, mod: number, unit: string)}
  <div
    class="drum-col"
    onwheel={(e) => handleColWheel(col, e)}
    role="spinbutton"
    tabindex="0"
    aria-label={unit}
    aria-valuenow={value}
    aria-valuemin={0}
    aria-valuemax={mod - 1}
    onkeydown={(e) => {
      if (e.key === "ArrowUp") {
        e.preventDefault();
        stepColumn(col, -1);
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        stepColumn(col, 1);
      }
    }}
  >
    <button type="button" class="drum-item far" tabindex="-1" onclick={() => stepColumn(col, -2)}>
      {String(wrapMod(value - 2, mod)).padStart(2, "0")}
    </button>
    <button type="button" class="drum-item near" tabindex="-1" onclick={() => stepColumn(col, -1)}>
      {String(wrapMod(value - 1, mod)).padStart(2, "0")}
    </button>

    <div class="drum-center">
      {#if editingCol === col}
        <input
          type="text"
          inputmode="numeric"
          class="drum-input"
          maxlength="2"
          bind:value={editDraft}
          onblur={commitEditCol}
          onkeydown={(e) => {
            if (e.key === "Enter") commitEditCol();
            if (e.key === "Escape") editingCol = null;
          }}
        />
      {:else}
        <button
          type="button"
          class="drum-val"
          title="Click to type or scroll wheel"
          onclick={() => startEditCol(col)}
        >
          {String(value).padStart(2, "0")}
        </button>
      {/if}
      <span class="drum-unit">{unit}</span>
    </div>

    <button type="button" class="drum-item near" tabindex="-1" onclick={() => stepColumn(col, 1)}>
      {String(wrapMod(value + 1, mod)).padStart(2, "0")}
    </button>
    <button type="button" class="drum-item far" tabindex="-1" onclick={() => stepColumn(col, 2)}>
      {String(wrapMod(value + 2, mod)).padStart(2, "0")}
    </button>
  </div>
{/snippet}

<div class="tm-shell">
  <!-- Draggable Matte Charcoal Header -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header class="tm-header" onmousedown={handleHeaderDrag}>
    <div class="tm-title-group">
      <svg class="tm-brand-ico" viewBox="0 0 20 20" fill="none" aria-hidden="true">
        <circle cx="10" cy="11" r="6" stroke="currentColor" stroke-width="1.5" />
        <path d="M10 7.8V11.2L12.3 12.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        <path d="M7.8 2.6H12.2" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
      </svg>
      <span class="tm-title">Timer</span>
      <span class="tm-kbd">{shell.settings.keybind_timer || "Alt+G"}</span>
    </div>

    <div class="tm-head-actions">
      <button
        type="button"
        class={["tm-ico-btn", pinned && "pinned"]}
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
        class="tm-ico-btn close"
        title={`Close Timer (${shell.settings.keybind_timer || "Alt+G"})`}
        aria-label="Close Timer"
        onclick={() => void closePopup()}
      >
        ×
      </button>
    </div>
  </header>

  <main class="tm-body">
    {#if snap.status === "idle"}
      <!-- iPhone Clock-Style 3-Wheel Drum Picker -->
      <div class="wheel-stage" aria-label="Set timer duration">
        <div class="wheel-band" aria-hidden="true"></div>
        <div class="wheel-cols">
          {@render drumColumn("h", hours, 24, "hr")}
          {@render drumColumn("m", minutes, 60, "min")}
          {@render drumColumn("s", seconds, 60, "sec")}
        </div>
      </div>

      <div class="preset-row">
        {#each PRESETS as p (p.label)}
          <button
            type="button"
            class={["preset-chip", pickedMs === p.sec * 1000 && "active"]}
            onclick={() => selectPreset(p.sec)}
          >
            {p.label}
          </button>
        {/each}
      </div>

      <div class="label-row">
        <span>Label</span>
        <input
          type="text"
          maxlength="40"
          class="label-input"
          placeholder="Timer"
          bind:value={labelInput}
        />
      </div>

      <div class="action-row">
        <button type="button" class="round-btn cancel" disabled>Cancel</button>
        <button
          type="button"
          class="round-btn start"
          disabled={pickedMs <= 0}
          onclick={() => void handleStart()}
        >
          Start
        </button>
      </div>
    {:else}
      <!-- Apple-Style Circular Ring Countdown -->
      <div class={["ring-stage", snap.status === "ringing" && "ringing"]}>
        <svg class="ring-svg" viewBox="0 0 212 212" aria-hidden="true">
          <circle cx="106" cy="106" r={RING_R} class="ring-track" />
          <circle
            cx="106"
            cy="106"
            r={RING_R}
            class={["ring-progress", snap.status === "paused" && "paused"]}
            stroke-dasharray={RING_C}
            stroke-dashoffset={RING_C * (1 - progressFraction)}
          />
        </svg>

        <div class="ring-center">
          <div class="ring-label">{snap.label || "Timer"}</div>
          <div class="ring-time">{formattedCountdown}</div>
          <div class={["ring-end", snap.status === "paused" && "dimmed"]}>
            {#if snap.status === "ringing"}
              Time's up
            {:else}
              <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
                <path d="M7 2.2A3.2 3.2 0 0 0 3.8 5.4V8L2.6 9.5H11.4L10.2 8V5.4A3.2 3.2 0 0 0 7 2.2Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" />
                <path d="M5.7 10.8A1.4 1.4 0 0 0 8.3 10.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
              </svg>
              <span>{endTimeClock}</span>
            {/if}
          </div>
        </div>
      </div>

      <div class="action-row">
        <button type="button" class="round-btn cancel" onclick={() => void handleCancel()}>
          {snap.status === "ringing" ? "Stop" : "Cancel"}
        </button>
        <button
          type="button"
          class={["round-btn", snap.status === "running" ? "pause" : "start"]}
          onclick={() => void handlePauseOrResume()}
        >
          {snap.status === "running" ? "Pause" : snap.status === "paused" ? "Resume" : "Repeat"}
        </button>
      </div>
    {/if}
  </main>
</div>

<style>
  .tm-shell {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    background: #16171b;
    border: 1px solid rgba(255, 255, 255, 0.11);
    color: #f4f4f6;
    user-select: none;
    overflow: hidden;
  }

  .tm-header {
    height: 36px;
    padding: 0 8px 0 12px;
    background: #1b1c21;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
  }

  .tm-title-group {
    display: flex;
    align-items: center;
    gap: 7px;
  }

  .tm-brand-ico {
    width: 15px;
    height: 15px;
    color: #d4d4d8;
  }

  .tm-title {
    font-size: 12.5px;
    font-weight: 600;
    color: #f4f4f6;
  }

  .tm-kbd {
    font-family: var(--font-mono);
    font-size: 10px;
    color: #9ca3af;
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.09);
    border-radius: 5px;
    padding: 1px 5px;
  }

  .tm-head-actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .tm-ico-btn {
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

  .tm-ico-btn svg {
    width: 13px;
    height: 13px;
  }

  .tm-ico-btn:hover {
    background: rgba(255, 255, 255, 0.08);
    color: #ffffff;
  }

  .tm-ico-btn.pinned {
    color: #f4f4f6;
    background: rgba(255, 255, 255, 0.12);
    border-color: rgba(255, 255, 255, 0.14);
  }

  .tm-ico-btn.close:hover {
    background: #dc2626;
    border-color: #dc2626;
    color: #ffffff;
  }

  .tm-body {
    flex: 1;
    min-height: 0;
    padding: 16px 16px 18px;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 14px;
  }

  .wheel-stage {
    position: relative;
    height: 196px;
    border-radius: 14px;
    background: #121317;
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }

  .wheel-band {
    position: absolute;
    left: 10px;
    right: 10px;
    top: 50%;
    height: 40px;
    transform: translateY(-50%);
    border-radius: 9px;
    background: rgba(255, 255, 255, 0.08);
    border: 1px solid rgba(255, 255, 255, 0.11);
    pointer-events: none;
  }

  .wheel-cols {
    position: relative;
    z-index: 2;
    width: 100%;
    padding: 0 12px;
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 4px;
  }

  .drum-col {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    outline: none;
  }

  .drum-item {
    border: none;
    background: transparent;
    padding: 1px 8px;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
    cursor: pointer;
  }

  .drum-item.far {
    font-size: 13px;
    color: rgba(255, 255, 255, 0.18);
  }

  .drum-item.near {
    font-size: 16px;
    color: rgba(255, 255, 255, 0.45);
  }

  .drum-item:hover {
    color: rgba(255, 255, 255, 0.85);
  }

  .drum-center {
    height: 40px;
    display: inline-flex;
    align-items: baseline;
    justify-content: center;
    gap: 4px;
  }

  .drum-val {
    border: none;
    background: transparent;
    padding: 0 2px;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
    font-size: 24px;
    font-weight: 650;
    color: #ffffff;
    cursor: text;
  }

  .drum-input {
    width: 38px;
    height: 30px;
    text-align: center;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.35);
    background: #1b1c22;
    color: #ffffff;
    font-family: var(--font-mono);
    font-size: 20px;
    font-weight: 650;
    padding: 0;
  }

  .drum-unit {
    font-size: 11px;
    font-weight: 600;
    color: #a1a1aa;
  }

  .preset-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .preset-chip {
    flex: 1;
    height: 28px;
    padding: 0;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.09);
    background: #1e1f25;
    color: #d4d4d8;
    font-family: var(--font-mono);
    font-size: 11.5px;
    font-weight: 600;
  }

  .preset-chip:hover {
    background: #282a33;
    color: #ffffff;
  }

  .preset-chip.active {
    background: #f4f4f6;
    border-color: #f4f4f6;
    color: #111215;
  }

  .label-row {
    height: 36px;
    padding: 0 12px;
    border-radius: 10px;
    background: #1c1d23;
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    font-size: 12.5px;
    color: #a1a1aa;
  }

  .label-input {
    flex: 1;
    min-width: 0;
    border: none;
    background: transparent;
    color: #f4f4f6;
    text-align: right;
    font-size: 12.5px;
    user-select: text;
  }

  .label-input:focus {
    outline: none;
  }

  .ring-stage {
    position: relative;
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 224px;
  }

  .ring-svg {
    width: 218px;
    height: 218px;
    transform: rotate(-90deg);
  }

  .ring-track {
    fill: none;
    stroke: rgba(255, 255, 255, 0.09);
    stroke-width: 6;
  }

  .ring-progress {
    fill: none;
    stroke: #f59e0b;
    stroke-width: 6;
    stroke-linecap: round;
    transition: stroke-dashoffset 100ms linear;
  }

  .ring-progress.paused {
    stroke: #9ca3af;
  }

  .ring-stage.ringing .ring-track {
    stroke: rgba(245, 158, 11, 0.45);
    animation: pulse-ring 1.1s ease-in-out infinite;
  }

  @keyframes pulse-ring {
    0%, 100% { opacity: 0.45; }
    50% { opacity: 1; }
  }

  .ring-center {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 5px;
  }

  .ring-label {
    font-size: 12px;
    color: #9ca3af;
    max-width: 150px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ring-time {
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
    font-size: 36px;
    font-weight: 600;
    letter-spacing: -0.02em;
    color: #ffffff;
  }

  .ring-end {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 12px;
    color: #d4d4d8;
  }

  .ring-end svg {
    width: 13px;
    height: 13px;
  }

  .ring-end.dimmed {
    opacity: 0.45;
  }

  .action-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 0 8px;
  }

  .round-btn {
    width: 74px;
    height: 74px;
    border-radius: 999px;
    font-size: 13px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 2px solid transparent;
    transition: transform 100ms ease, background 120ms ease;
  }

  .round-btn:active:not(:disabled) {
    transform: scale(0.96);
  }

  .round-btn.cancel {
    background: #272830;
    color: #e4e4e7;
    border-color: rgba(255, 255, 255, 0.12);
  }

  .round-btn.cancel:hover:not(:disabled) {
    background: #333540;
  }

  .round-btn.cancel:disabled {
    opacity: 0.35;
    cursor: not-allowed;
  }

  .round-btn.start {
    background: rgba(34, 197, 94, 0.22);
    color: #4ade80;
    border-color: rgba(34, 197, 94, 0.45);
  }

  .round-btn.start:hover:not(:disabled) {
    background: rgba(34, 197, 94, 0.32);
  }

  .round-btn.start:disabled {
    opacity: 0.35;
    cursor: not-allowed;
  }

  .round-btn.pause {
    background: rgba(245, 158, 11, 0.2);
    color: #fbbf24;
    border-color: rgba(245, 158, 11, 0.45);
  }

  .round-btn.pause:hover {
    background: rgba(245, 158, 11, 0.3);
  }
</style>
