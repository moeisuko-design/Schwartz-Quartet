<script lang="ts">
  import { shell } from "../lib/stores/shell.svelte";
  import SettingsPopover from "./SettingsPopover.svelte";

  const canPopout = $derived(!shell.isPopout && shell.activeModule !== "dashboard");

  const timerActive = $derived(
    shell.timerSnapshot.status === "running" || shell.timerSnapshot.status === "ringing",
  );

  function toggleSettings() {
    shell.settingsOpen = !shell.settingsOpen;
  }

  function openTimer() {
    void shell.toggleTimerPopup();
  }

  function openTranslate() {
    void shell.toggleTranslate();
  }

  function openCalendar() {
    void shell.toggleCalendar();
  }

  async function openQuickNote() {
    const ok = await shell.createNewNoteInWorkspace();
    if (ok) {
      shell.closeAllOverlays();
    }
  }
</script>

<div class="rail-wrap">
  {#if shell.settingsOpen}
    <div class="popover-slot">
      <SettingsPopover onClose={() => (shell.settingsOpen = false)} />
    </div>
  {/if}

  <aside class="right-rail" aria-label="Tools and Settings">
    <button
      type="button"
      class={["rail-btn gear", shell.settingsOpen && "active"]}
      title="Settings"
      aria-label="Settings"
      aria-expanded={shell.settingsOpen}
      onclick={toggleSettings}
    >
      <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <circle cx="12" cy="12" r="3.4" stroke="currentColor" stroke-width="1.9" />
        <path
          d="M19.4 15A1.65 1.65 0 0 0 19.73 16.82L19.79 16.88A2 2 0 1 1 16.96 19.71L16.9 19.65A1.65 1.65 0 0 0 15.08 19.32A1.65 1.65 0 0 0 14.08 20.83V21A2 2 0 1 1 10.08 21V20.91A1.65 1.65 0 0 0 9 19.4A1.65 1.65 0 0 0 7.18 19.73L7.12 19.79A2 2 0 1 1 4.29 16.96L4.35 16.9A1.65 1.65 0 0 0 4.68 15.08A1.65 1.65 0 0 0 3.17 14.08H3A2 2 0 1 1 3 10.08H3.09A1.65 1.65 0 0 0 4.6 9A1.65 1.65 0 0 0 4.27 7.18L4.21 7.12A2 2 0 1 1 7.04 4.29L7.1 4.35A1.65 1.65 0 0 0 8.92 4.68H9A1.65 1.65 0 0 0 10 3.17V3A2 2 0 1 1 14 3V3.09A1.65 1.65 0 0 0 15 4.6A1.65 1.65 0 0 0 16.82 4.27L16.88 4.21A2 2 0 1 1 19.71 7.04L19.65 7.1A1.65 1.65 0 0 0 19.32 8.92V9A1.65 1.65 0 0 0 20.83 10H21A2 2 0 1 1 21 14H20.91A1.65 1.65 0 0 0 19.4 15Z"
          stroke="currentColor"
          stroke-width="1.65"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </button>

    {#if shell.settings.tools_enabled}
      <div class="rail-sep" aria-hidden="true"></div>

      {#if shell.settings.tool_calculator_enabled}
        <button
          type="button"
          class="rail-btn"
          title={`Scientific Calculator (${shell.settings.keybind_calculator || "Alt+C"})`}
          aria-label="Scientific Calculator"
          onclick={() => void shell.toggleCalculator()}
        >
          <svg viewBox="0 0 20 20" fill="none" aria-hidden="true">
            <rect x="3.5" y="2.2" width="13" height="15.6" rx="2.2" stroke="currentColor" stroke-width="1.5" />
            <rect x="5.8" y="4.8" width="8.4" height="3" rx="0.7" fill="currentColor" opacity="0.85" />
            <circle cx="6.8" cy="11" r="0.95" fill="currentColor" />
            <circle cx="10" cy="11" r="0.95" fill="currentColor" />
            <circle cx="13.2" cy="11" r="0.95" fill="currentColor" />
            <circle cx="6.8" cy="14.2" r="0.95" fill="currentColor" />
            <circle cx="10" cy="14.2" r="0.95" fill="currentColor" />
            <circle cx="13.2" cy="14.2" r="0.95" fill="currentColor" />
          </svg>
        </button>
      {/if}

      {#if shell.settings.tool_popout_enabled}
        <button
          type="button"
          class="rail-btn"
          disabled={!canPopout}
          title={canPopout ? "Pop out active module into separate window" : "Open Browser or Workspace to pop out"}
          aria-label="Pop out module"
          onclick={() => {
            shell.closeAllOverlays();
            void shell.popoutCurrent();
          }}
        >
          <svg viewBox="0 0 20 20" fill="none" aria-hidden="true">
            <rect x="2.6" y="3.4" width="14.8" height="13.2" rx="2" stroke="currentColor" stroke-width="1.5" />
            <path d="M10 3.4V16.6" stroke="currentColor" stroke-width="1.4" />
            <path d="M12.5 8.5L15 6M15 6H12.8M15 6V8.2" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </button>
      {/if}

      {#if shell.settings.tool_timer_enabled}
        <button
          type="button"
          class={["rail-btn", timerActive && "active"]}
          title={`Timer (${shell.settings.keybind_timer || "Alt+G"})`}
          aria-label="Timer"
          onclick={openTimer}
        >
          <svg viewBox="0 0 20 20" fill="none" aria-hidden="true">
            <circle cx="10" cy="11" r="6" stroke="currentColor" stroke-width="1.5" />
            <path d="M10 7.8V11.2L12.3 12.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            <path d="M7.8 2.6H12.2" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
        </button>
      {/if}

      {#if shell.settings.tool_translate_enabled}
        <button
          type="button"
          class="rail-btn"
          title={`Quick Translate (${shell.settings.keybind_translator || "Alt+T"})`}
          aria-label="Quick Translate"
          onclick={openTranslate}
        >
          <svg viewBox="0 0 20 20" fill="none" aria-hidden="true">
            <path d="M3 5.5H10.5M6.8 3.5V5.5M9 5.5C8.3 8.6 6.5 11.1 3.7 13" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" />
            <path d="M11 16L13.9 8.8L16.8 16M12 13.6H15.8" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </button>
      {/if}

      {#if shell.settings.tool_calendar_enabled}
        <button
          type="button"
          class="rail-btn"
          title={`Calendar (${shell.settings.keybind_calendar || "Alt+K"})`}
          aria-label="Calendar"
          onclick={openCalendar}
        >
          <svg viewBox="0 0 20 20" fill="none" aria-hidden="true">
            <rect x="3" y="4.2" width="14" height="12.8" rx="2.2" stroke="currentColor" stroke-width="1.45" />
            <path d="M3 8H17M6.8 2.6V5.2M13.2 2.6V5.2" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" />
            <circle cx="7.2" cy="11.4" r="0.9" fill="currentColor" />
            <circle cx="10" cy="11.4" r="0.9" fill="currentColor" />
            <circle cx="12.8" cy="11.4" r="0.9" fill="currentColor" />
            <circle cx="7.2" cy="14.1" r="0.9" fill="currentColor" />
            <circle cx="10" cy="14.1" r="0.9" fill="currentColor" />
          </svg>
        </button>
      {/if}

      {#if shell.settings.tool_quick_note_enabled}
        <button
          type="button"
          class="rail-btn"
          title="Quick New Note"
          aria-label="Quick New Note"
          onclick={() => void openQuickNote()}
        >
          <svg viewBox="0 0 20 20" fill="none" aria-hidden="true">
            <path d="M13.5 3.3L16.7 6.5L7.6 15.6L3.4 16.6L4.4 12.4L13.5 3.3Z" stroke="currentColor" stroke-width="1.45" stroke-linejoin="round" />
            <path d="M11.8 5L15 8.2" stroke="currentColor" stroke-width="1.45" />
          </svg>
        </button>
      {/if}
    {/if}
  </aside>
</div>

<style>
  .rail-wrap {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    height: 100%;
  }

  .popover-slot {
    padding-top: 4px;
  }

  .right-rail {
    width: 58px;
    height: 100%;
    padding: 10px 8px;
    background: rgba(30, 31, 36, 0.95);
    border-left: 1px solid rgba(255, 255, 255, 0.1);
    backdrop-filter: blur(16px);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .rail-sep {
    width: 28px;
    height: 1px;
    background: rgba(255, 255, 255, 0.1);
    margin: 2px 0;
  }

  .rail-btn {
    width: 40px;
    height: 40px;
    padding: 0;
    border-radius: 10px;
    border: 1px solid rgba(255, 255, 255, 0.08);
    background: #27282d;
    color: #d4d4d8;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: background 120ms ease, border-color 120ms ease, color 120ms ease;
  }

  .rail-btn svg {
    width: 19px;
    height: 19px;
  }

  .rail-btn:hover:not(:disabled) {
    background: #33353d;
    border-color: rgba(255, 255, 255, 0.2);
    color: #ffffff;
  }

  .rail-btn:disabled {
    opacity: 0.38;
    cursor: not-allowed;
  }

  .rail-btn.gear {
    color: #8b7cf6;
  }

  .rail-btn.gear:hover,
  .rail-btn.gear.active {
    background: #32333c;
    border-color: rgba(139, 124, 246, 0.45);
    color: #a599ff;
  }

  .rail-btn.active {
    background: #33353d;
    border-color: rgba(255, 255, 255, 0.25);
    color: #ffffff;
  }
</style>
