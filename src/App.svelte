<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import LeftEdgePeek from "./components/LeftEdgePeek.svelte";
  import MainSettingsModal from "./components/MainSettingsModal.svelte";
  import RightEdgeRail from "./components/RightEdgeRail.svelte";
  import WindowControls from "./components/WindowControls.svelte";
  import {
    browserExitFullscreen,
    browserSetOverlayObscured,
    isTauriRuntime,
    onSpotlightAction,
    onTranslateOpenWeb,
  } from "./lib/api";
  import { matchesKeybind } from "./lib/keybinds";
  import { shell } from "./lib/stores/shell.svelte";
  import type { SpotlightDispatchPayload } from "./lib/types";
  import Browser from "./modules/Browser.svelte";
  import CalculatorPopup from "./modules/CalculatorPopup.svelte";
  import CalendarPopup from "./modules/CalendarPopup.svelte";
  import ChessPlaceholder from "./modules/ChessPlaceholder.svelte";
  import Dashboard from "./modules/Dashboard.svelte";
  import NoteWork from "./modules/NoteWork.svelte";
  import SpotlightPopup from "./modules/SpotlightPopup.svelte";
  import TimerPopup from "./modules/TimerPopup.svelte";
  import TranslatePopup from "./modules/TranslatePopup.svelte";
  import WorkspaceHub from "./modules/WorkspaceHub.svelte";

  const showFps = $derived(
    shell.settings.developer_tools_enabled &&
      shell.settings.show_fps &&
      shell.popupMode === null,
  );

  const edgePeek = $derived(shell.settings.edge_peek_enabled);
  const leftVisible = $derived(!edgePeek || shell.leftPeekOpen);
  const rightVisible = $derived(
    !edgePeek || shell.rightRailOpen || shell.settingsOpen || shell.focusTimerOpen,
  );

  // When showing a live ChildWebView2 webpage (or when Edge Peek is disabled / docked),
  // physically inset the module stage so ChildWebView2 never covers any UI panel.
  const reserveSideSpace = $derived(!edgePeek || shell.isBrowserShowingWebpage);

  // Keep the frosted outer mountain frame around every module (Dashboard, Browser, Workspace Hub,
  // .note, and .work) so Left & Right Edge Peek strips stay strictly OUTSIDE both ChildWebView2
  // and internal canvas scrollbars / edge toolbar buttons.
  const framedStage = true;
  const FRAME_SIDE_PX = 18;
  const FRAME_BOTTOM_PX = 12;

  const isHtmlFullscreen = $derived(
    shell.popupMode === null &&
      shell.activeModule === "browser" &&
      shell.browserHtmlFullscreen,
  );

  const stageLeftPx = $derived(
    isHtmlFullscreen
      ? 0
      : reserveSideSpace && leftVisible
        ? 286 + (framedStage ? 8 : 0)
        : framedStage
          ? FRAME_SIDE_PX
          : 0,
  );

  const stageRightPx = $derived.by(() => {
    if (isHtmlFullscreen) return 0;
    const gap = framedStage ? 8 : 0;
    if (reserveSideSpace) {
      if (shell.settingsOpen) return 372 + gap;
      if (shell.focusTimerOpen) return 286 + gap;
      if (rightVisible) return 58 + gap;
    }
    return framedStage ? FRAME_SIDE_PX : 0;
  });

  const stageBottomPx = $derived(isHtmlFullscreen ? 0 : framedStage ? FRAME_BOTTOM_PX : 0);

  let fpsValue = $state<number | null>(null);
  let frameMs = $state<number | null>(null);

  let leftOpenTimer: ReturnType<typeof setTimeout> | null = null;
  let rightOpenTimer: ReturnType<typeof setTimeout> | null = null;
  let leftCloseTimer: ReturnType<typeof setTimeout> | null = null;
  let rightCloseTimer: ReturnType<typeof setTimeout> | null = null;
  let topCloseTimer: ReturnType<typeof setTimeout> | null = null;
  let unlistenSpotlight: (() => void) | null = null;
  let unlistenTranslateWeb: (() => void) | null = null;

  function cancelLeftOpen() {
    if (leftOpenTimer !== null) {
      clearTimeout(leftOpenTimer);
      leftOpenTimer = null;
    }
  }

  function cancelLeftClose() {
    if (leftCloseTimer !== null) {
      clearTimeout(leftCloseTimer);
      leftCloseTimer = null;
    }
  }

  function openLeftPeekImmediate() {
    cancelLeftOpen();
    cancelLeftClose();
    shell.leftPeekOpen = true;
  }

  function scheduleLeftOpen(e?: MouseEvent) {
    if (e && e.buttons !== 0) return;
    cancelLeftClose();
    if (shell.leftPeekOpen || leftOpenTimer !== null) return;
    leftOpenTimer = setTimeout(() => {
      leftOpenTimer = null;
      shell.leftPeekOpen = true;
    }, 95);
  }

  function scheduleLeftClose() {
    cancelLeftOpen();
    if (!edgePeek) return;
    cancelLeftClose();
    leftCloseTimer = setTimeout(() => {
      leftCloseTimer = null;
      shell.leftPeekOpen = false;
    }, 240);
  }

  function cancelRightOpen() {
    if (rightOpenTimer !== null) {
      clearTimeout(rightOpenTimer);
      rightOpenTimer = null;
    }
  }

  function cancelRightClose() {
    if (rightCloseTimer !== null) {
      clearTimeout(rightCloseTimer);
      rightCloseTimer = null;
    }
  }

  function openRightRailImmediate() {
    cancelRightOpen();
    cancelRightClose();
    shell.rightRailOpen = true;
  }

  function scheduleRightOpen(e?: MouseEvent) {
    if (e && e.buttons !== 0) return;
    cancelRightClose();
    if (shell.rightRailOpen || rightOpenTimer !== null) return;
    rightOpenTimer = setTimeout(() => {
      rightOpenTimer = null;
      shell.rightRailOpen = true;
    }, 95);
  }

  function scheduleRightClose() {
    cancelRightOpen();
    if (!edgePeek) return;
    if (shell.settingsOpen || shell.focusTimerOpen) return;
    cancelRightClose();
    rightCloseTimer = setTimeout(() => {
      rightCloseTimer = null;
      if (!shell.settingsOpen && !shell.focusTimerOpen) {
        shell.rightRailOpen = false;
      }
    }, 240);
  }

  function openTopBrowserPeek() {
    if (!shell.isBrowserShowingWebpage) return;
    if (topCloseTimer !== null) {
      clearTimeout(topCloseTimer);
      topCloseTimer = null;
    }
    shell.browserTopPeekOpen = true;
  }

  function scheduleTopBrowserClose() {
    if (topCloseTimer !== null) clearTimeout(topCloseTimer);
    topCloseTimer = setTimeout(() => {
      topCloseTimer = null;
      shell.browserTopPeekOpen = false;
    }, 260);
  }

  function handleBezelMouseDown(e: MouseEvent) {
    if (e.button !== 0 || !isTauriRuntime()) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest("button, input, select, [data-no-drag]")) return;
    void getCurrentWindow().startDragging();
  }

  function handleBezelDblClick(e: MouseEvent) {
    if (!isTauriRuntime()) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest("button, input, select, [data-no-drag]")) return;
    void getCurrentWindow().toggleMaximize();
  }

  async function handleSpotlightPayload(payload: SpotlightDispatchPayload) {
    shell.closeAllOverlays();
    if (payload.kind === "search_web") {
      if (payload.engine && payload.engine !== shell.settings.default_search_engine) {
        await shell.updateSettings({
          ...shell.settings,
          default_search_engine: payload.engine,
        });
      }
      await shell.openSearchInBrowser(payload.query);
    } else if (payload.kind === "switch_tab") {
      await shell.switchBrowserTab(payload.tab_id);
    } else if (payload.kind === "open_file") {
      const kind =
        payload.file_kind === "work" || payload.file_kind === "pdf"
          ? payload.file_kind
          : "note";
      await shell.openWorkspaceFile(payload.path, kind);
    } else if (payload.kind === "switch_module") {
      if (payload.module === "note_work") {
        await shell.openWorkspaceHub();
      } else {
        await shell.openModule(payload.module);
      }
    }
  }

  $effect(() => {
    if (!showFps) {
      fpsValue = null;
      frameMs = null;
      return;
    }

    let raf = 0;
    let frames = 0;
    let lastSample = performance.now();

    const tick = (now: number) => {
      frames += 1;
      const elapsed = now - lastSample;
      if (elapsed >= 300) {
        fpsValue = Math.round((frames * 1000) / elapsed);
        frameMs = Math.round((elapsed / frames) * 10) / 10;
        frames = 0;
        lastSample = now;
      }
      raf = requestAnimationFrame(tick);
    };

    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  });

  $effect(() => {
    if (shell.popupMode !== null) return;
    const obscured = shell.mainSettingsOpen;
    if (shell.activeModule === "browser") {
      void browserSetOverlayObscured(obscured);
    }
  });

  function handleGlobalKeydown(e: KeyboardEvent) {
    if (e.repeat) return;

    // While Main Settings modal is open (e.g. recording keybinds), let the modal handle keys
    if (shell.popupMode === null && shell.mainSettingsOpen) {
      return;
    }

    const kbSearch = shell.settings.keybind_search || "Alt+F";
    const kbCalc = shell.settings.keybind_calculator || "Alt+C";
    const kbTrans = shell.settings.keybind_translator || "Alt+T";
    const kbTimer = shell.settings.keybind_timer || "Alt+G";
    const kbCal = shell.settings.keybind_calendar || "Alt+K";

    if (matchesKeybind(e, kbSearch)) {
      e.preventDefault();
      void shell.toggleSpotlight();
      return;
    }
    if (matchesKeybind(e, kbCalc)) {
      if (
        shell.popupMode !== null ||
        (shell.settings.tools_enabled && shell.settings.tool_calculator_enabled)
      ) {
        e.preventDefault();
        void shell.toggleCalculator();
      }
      return;
    }
    if (matchesKeybind(e, kbTrans)) {
      if (
        shell.popupMode !== null ||
        (shell.settings.tools_enabled && shell.settings.tool_translate_enabled)
      ) {
        e.preventDefault();
        void shell.toggleTranslate();
      }
      return;
    }
    if (matchesKeybind(e, kbTimer)) {
      if (
        shell.popupMode !== null ||
        (shell.settings.tools_enabled && shell.settings.tool_timer_enabled)
      ) {
        e.preventDefault();
        void shell.toggleTimerPopup();
      }
      return;
    }
    if (matchesKeybind(e, kbCal)) {
      if (
        shell.popupMode !== null ||
        (shell.settings.tools_enabled && shell.settings.tool_calendar_enabled)
      ) {
        e.preventDefault();
        void shell.toggleCalendar();
      }
      return;
    }

    if (shell.popupMode !== null) return;

    if (e.key === "Escape") {
      if (isHtmlFullscreen) {
        e.preventDefault();
        void browserExitFullscreen();
        return;
      }
      if (shell.settingsOpen || shell.focusTimerOpen) {
        shell.settingsOpen = false;
        shell.focusTimerOpen = false;
        if (edgePeek) shell.rightRailOpen = false;
      }
    }
  }

  onMount(() => {
    window.addEventListener("keydown", handleGlobalKeydown);
    if (shell.popupMode === null) {
      void shell.init();
      void onSpotlightAction((payload) => {
        void handleSpotlightPayload(payload);
      }).then((off) => {
        unlistenSpotlight = off;
      });
      void onTranslateOpenWeb((url) => {
        shell.closeAllOverlays();
        void shell.openBookmarkInBrowser(url);
      }).then((off) => {
        unlistenTranslateWeb = off;
      });
    } else {
      void shell.initPopupSettings();
    }
  });

  onDestroy(() => {
    cancelLeftOpen();
    cancelRightOpen();
    cancelLeftClose();
    cancelRightClose();
    if (topCloseTimer !== null) clearTimeout(topCloseTimer);
    window.removeEventListener("keydown", handleGlobalKeydown);
    unlistenSpotlight?.();
    unlistenSpotlight = null;
    unlistenTranslateWeb?.();
    unlistenTranslateWeb = null;
    shell.dispose();
  });
</script>

{#if shell.popupMode === "calc"}
  <CalculatorPopup />
{:else if shell.popupMode === "spotlight"}
  <SpotlightPopup />
{:else if shell.popupMode === "translate"}
  <TranslatePopup />
{:else if shell.popupMode === "timer"}
  <TimerPopup />
{:else if shell.popupMode === "calendar"}
  <CalendarPopup />
{:else}
  <div class="app-frame">
    {#if !isHtmlFullscreen}
      <div
        class="frame-backdrop"
        style={`background-image: url(${shell.backgroundBlurUrl})`}
        aria-hidden="true"
      ></div>
      <div class="frame-vignette" aria-hidden="true"></div>

      <!-- Top 28px Frosted Window Drag Bezel -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <header
        class="top-bezel"
        onmousedown={handleBezelMouseDown}
        ondblclick={handleBezelDblClick}
      >
        <div class="bezel-left">
          {#if showFps}
            <span
              class="fps-pill"
              title={frameMs !== null ? `Frame time: ${frameMs} ms` : "UI frame rate"}
            >
              {fpsValue !== null ? `${fpsValue} FPS` : "-- FPS"}
            </span>
          {/if}
        </div>

        {#if shell.isBrowserShowingWebpage}
          <button
            type="button"
            class={["top-peek-zone", shell.browserTopPeekOpen && "active"]}
            title="Hover or click to expand Browser bar (Ctrl+L)"
            aria-label="Expand Browser bar"
            data-no-drag
            onmouseenter={openTopBrowserPeek}
            onmouseleave={scheduleTopBrowserClose}
            onclick={() => (shell.browserTopPeekOpen = !shell.browserTopPeekOpen)}
          >
            <span class="top-peek-pill"></span>
          </button>
        {:else}
          <div class="bezel-spacer"></div>
        {/if}

        <div class="bezel-right" data-no-drag>
          <WindowControls />
        </div>
      </header>
    {/if}

    {#if shell.errorMessage && !isHtmlFullscreen}
      <div class="error-banner">
        <span>{shell.errorMessage}</span>
        <button type="button" class="err-close" onclick={() => (shell.errorMessage = null)}>
          ×
        </button>
      </div>
    {/if}

    <!-- Main Workspace / Stage Container -->
    <div class="stage-root">
      <main
        class={[
          "module-stage",
          !isHtmlFullscreen && framedStage && "framed",
          (shell.isBrowserShowingWebpage || isHtmlFullscreen) && "instant-bounds",
        ]}
        style={`left: ${stageLeftPx}px; right: ${stageRightPx}px; bottom: ${stageBottomPx}px;`}
      >
        {#if shell.activeModule === "dashboard"}
          <Dashboard />
        {:else if shell.activeModule === "browser"}
          <Browser />
        {:else if shell.activeModule === "note_work"}
          {#if shell.workspaceView === "hub"}
            <WorkspaceHub />
          {:else}
            <NoteWork />
          {/if}
        {:else if shell.activeModule === "chess"}
          <ChessPlaceholder />
        {/if}
      </main>

      <!-- Left Edge Peek Hotzone + Pill (4px outer clearance preserves frameless window resize) -->
      {#if !isHtmlFullscreen && edgePeek && !leftVisible}
        <div
          class="edge-hotzone left"
          role="presentation"
          onmouseenter={scheduleLeftOpen}
          onmouseleave={cancelLeftOpen}
        >
          <button
            type="button"
            class="edge-pill"
            title="Show navigation & recent files"
            aria-label="Open left panel"
            onclick={openLeftPeekImmediate}
          ></button>
        </div>
      {/if}

      <!-- Left Edge Peek Panel -->
      {#if !isHtmlFullscreen && leftVisible}
        <div
          class={["side-slot left", !edgePeek && "docked"]}
          role="presentation"
          onmouseenter={cancelLeftClose}
          onmouseleave={scheduleLeftClose}
        >
          <LeftEdgePeek />
        </div>
      {/if}

      <!-- Right Edge Peek Hotzone + Pill (4px outer clearance preserves frameless window resize) -->
      {#if !isHtmlFullscreen && edgePeek && !rightVisible}
        <div
          class="edge-hotzone right"
          role="presentation"
          onmouseenter={scheduleRightOpen}
          onmouseleave={cancelRightOpen}
        >
          <button
            type="button"
            class="edge-pill"
            title="Show tools & settings"
            aria-label="Open right tools rail"
            onclick={openRightRailImmediate}
          ></button>
        </div>
      {/if}

      <!-- Right Edge Rail + Settings Popover -->
      {#if !isHtmlFullscreen && rightVisible}
        <div
          class={["side-slot right", !edgePeek && "docked"]}
          role="presentation"
          onmouseenter={cancelRightClose}
          onmouseleave={scheduleRightClose}
        >
          <RightEdgeRail />
        </div>
      {/if}
    </div>

    {#if shell.mainSettingsOpen}
      <MainSettingsModal />
    {/if}
  </div>
{/if}

<style>
  .app-frame {
    position: relative;
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: #141519;
  }

  .frame-backdrop {
    position: absolute;
    inset: 0;
    background-size: cover;
    background-position: center 44%;
    z-index: 0;
    pointer-events: none;
  }

  .frame-vignette {
    position: absolute;
    inset: 0;
    background: linear-gradient(
      180deg,
      rgba(22, 26, 36, 0.36) 0%,
      rgba(28, 34, 48, 0.16) 50%,
      rgba(16, 20, 28, 0.42) 100%
    );
    z-index: 1;
    pointer-events: none;
  }

  .top-bezel {
    position: relative;
    z-index: 40;
    height: 28px;
    padding: 0 8px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
    user-select: none;
  }

  .bezel-left,
  .bezel-right {
    display: flex;
    align-items: center;
    min-width: 90px;
  }

  .bezel-right {
    justify-content: flex-end;
  }

  .bezel-spacer {
    flex: 1;
    height: 100%;
  }

  .top-peek-zone {
    flex: 1;
    max-width: 460px;
    height: 28px;
    padding: 0;
    border: none;
    background: transparent;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .top-peek-zone:hover {
    background: transparent;
    border-color: transparent;
  }

  .top-peek-pill {
    width: 64px;
    height: 4px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.65);
    box-shadow: 0 1px 6px rgba(0, 0, 0, 0.35);
    transition: width 140ms ease, background 140ms ease;
  }

  .top-peek-zone:hover .top-peek-pill,
  .top-peek-zone.active .top-peek-pill {
    width: 96px;
    background: rgba(255, 255, 255, 0.96);
  }

  .fps-pill {
    font-size: 10.5px;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
    color: #f4f4f6;
    background: rgba(24, 25, 30, 0.76);
    border: 1px solid rgba(255, 255, 255, 0.2);
    border-radius: 6px;
    padding: 1px 7px;
    backdrop-filter: blur(8px);
  }

  .error-banner {
    position: relative;
    z-index: 45;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 5px 12px;
    background: #27282d;
    border-bottom: 1px solid rgba(255, 255, 255, 0.16);
    color: #fca5a5;
    font-size: 12px;
  }

  .err-close {
    width: 22px;
    height: 22px;
    padding: 0;
    border: none;
    background: transparent;
    color: #e4e4e7;
  }

  .stage-root {
    position: relative;
    z-index: 5;
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }

  .module-stage {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    right: 0;
    overflow: hidden;
    transition: left 140ms ease, right 140ms ease;
  }

  .module-stage.instant-bounds {
    transition: none;
  }

  .module-stage.framed {
    border-radius: 12px;
    box-shadow:
      0 18px 44px rgba(0, 0, 0, 0.26),
      0 0 0 1px rgba(255, 255, 255, 0.24);
  }

  .edge-hotzone {
    position: absolute;
    top: 10px;
    bottom: 16px;
    width: 12px;
    z-index: 30;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .edge-hotzone.left {
    left: 4px;
  }

  .edge-hotzone.right {
    right: 4px;
  }

  .edge-pill {
    width: 4px;
    height: 48px;
    padding: 0;
    border: none;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.65);
    box-shadow: 0 2px 10px rgba(0, 0, 0, 0.32);
    transition: height 140ms ease, background 140ms ease;
  }

  .edge-hotzone:hover .edge-pill {
    height: 70px;
    background: rgba(255, 255, 255, 0.96);
    border-color: transparent;
  }

  .side-slot {
    position: absolute;
    top: 0;
    bottom: 0;
    z-index: 35;
    display: flex;
  }

  .side-slot.left {
    left: 0;
  }

  .side-slot.right {
    right: 0;
  }
</style>
