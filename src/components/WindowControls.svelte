<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { isTauriRuntime } from "../lib/api";

  let isMaximized = $state(false);
  let unlistenResize: (() => void) | null = null;

  async function syncMaximized() {
    if (!isTauriRuntime()) return;
    try {
      isMaximized = await getCurrentWindow().isMaximized();
    } catch {
      // ignore outside desktop
    }
  }

  async function handleMinimize() {
    if (!isTauriRuntime()) return;
    await getCurrentWindow().minimize();
  }

  async function handleToggleMaximize() {
    if (!isTauriRuntime()) return;
    await getCurrentWindow().toggleMaximize();
    await syncMaximized();
  }

  async function handleClose() {
    if (!isTauriRuntime()) {
      window.close();
      return;
    }
    await getCurrentWindow().close();
  }

  onMount(() => {
    void syncMaximized();
    if (isTauriRuntime()) {
      void getCurrentWindow()
        .onResized(() => {
          void syncMaximized();
        })
        .then((off) => {
          unlistenResize = off;
        })
        .catch(() => {});
    }
  });

  onDestroy(() => {
    unlistenResize?.();
    unlistenResize = null;
  });
</script>

<div class="win-capsule" role="group" aria-label="Window controls">
  <button
    type="button"
    class="win-btn"
    title="Minimize"
    aria-label="Minimize window"
    onclick={() => void handleMinimize()}
  >
    <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
      <path d="M2.2 6.2H9.8" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" />
    </svg>
  </button>

  <button
    type="button"
    class="win-btn"
    title={isMaximized ? "Restore" : "Maximize"}
    aria-label={isMaximized ? "Restore window" : "Maximize window"}
    onclick={() => void handleToggleMaximize()}
  >
    {#if isMaximized}
      <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
        <rect x="2.2" y="3.8" width="6" height="6" rx="1" stroke="currentColor" stroke-width="1.25" />
        <path
          d="M4.2 3.8V2.9C4.2 2.4 4.6 2 5.1 2H9.1C9.6 2 10 2.4 10 2.9V6.9C10 7.4 9.6 7.8 9.1 7.8H8.2"
          stroke="currentColor"
          stroke-width="1.2"
          stroke-linecap="round"
        />
      </svg>
    {:else}
      <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
        <rect x="2.3" y="2.3" width="7.4" height="7.4" rx="1.2" stroke="currentColor" stroke-width="1.3" />
      </svg>
    {/if}
  </button>

  <button
    type="button"
    class="win-btn close"
    title="Close"
    aria-label="Close window"
    onclick={() => void handleClose()}
  >
    <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
      <path
        d="M2.8 2.8L9.2 9.2M9.2 2.8L2.8 9.2"
        stroke="currentColor"
        stroke-width="1.35"
        stroke-linecap="round"
      />
    </svg>
  </button>
</div>

<style>
  .win-capsule {
    display: inline-flex;
    align-items: center;
    height: 22px;
    padding: 1px 2px;
    gap: 1px;
    border-radius: 7px;
    background: rgba(24, 25, 30, 0.72);
    border: 1px solid rgba(255, 255, 255, 0.2);
    backdrop-filter: blur(12px);
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.22);
    flex-shrink: 0;
  }

  .win-btn {
    width: 26px;
    height: 18px;
    padding: 0;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: rgba(244, 244, 247, 0.88);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: background 120ms ease, color 120ms ease;
  }

  .win-btn svg {
    width: 11px;
    height: 11px;
  }

  .win-btn:hover {
    background: rgba(255, 255, 255, 0.14);
    border-color: transparent;
    color: #ffffff;
  }

  .win-btn.close:hover {
    background: #dc2626;
    color: #ffffff;
  }
</style>
