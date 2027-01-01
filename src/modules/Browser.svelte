<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import SiteFavicon from "../components/SiteFavicon.svelte";
  import {
    aiBrowserSummarize,
    aiSendSummaryToWork,
    browserAction,
    browserCloseTab,
    browserGetState,
    browserHibernateTab,
    browserNavigate,
    browserOpenTab,
    browserReaderOutline,
    browserReaderReadSection,
    browserReaderSendToWork,
    browserReopenClosedTab,
    browserRestorePopout,
    browserSetBounds,
    browserSwitchTab,
    onBrowserDownloadStarted,
    onBrowserShortcut,
    onBrowserStateChanged,
    revealFileInFolder,
    type BrowserShortcut,
  } from "../lib/api";
  import { normalizeSearchEngine, SEARCH_ENGINES, type SearchEngineId } from "../lib/icons";
  import { shell } from "../lib/stores/shell.svelte";
  import type {
    AiSummarizeOutput,
    BrowserBounds,
    BrowserStateSnapshot,
    BrowserTabInfo,
    DownloadNotice,
    PageSection,
    ReaderOutlineResponse,
  } from "../lib/types";

  let tabs = $state<BrowserTabInfo[]>([]);
  let activeTabId = $state<number | null>(null);
  let omniboxValue = $state("");
  let omniboxFocused = $state(false);
  let topBarHovered = $state(false);

  let showReader = $state(false);
  let readerLoading = $state(false);
  let readerOutline = $state<ReaderOutlineResponse | null>(null);
  let readerSection = $state<PageSection | null>(null);
  let readerNotice = $state<string | null>(null);
  let aiSummarizing = $state(false);
  let aiSummary = $state<AiSummarizeOutput | null>(null);
  let localError = $state<string | null>(null);

  let hostEl: HTMLDivElement | undefined;
  let omniboxEl = $state<HTMLInputElement | undefined>(undefined);
  let homeInputEl = $state<HTMLInputElement | undefined>(undefined);
  let unlistenState: (() => void) | null = null;
  let unlistenDownload: (() => void) | null = null;
  let unlistenShortcut: (() => void) | null = null;
  let resizeObserver: ResizeObserver | null = null;
  let topLeaveTimer: ReturnType<typeof setTimeout> | null = null;
  let disposed = false;
  let readerScanSeq = 0;

  const activeTab = $derived(tabs.find((t) => t.id === activeTabId) ?? null);
  const showingWebpage = $derived(
    activeTab !== null && !activeTab.hibernated && activeTab.url !== "about:blank",
  );
  const canBookmarkActive = $derived(
    activeTab !== null && /^https?:\/\//i.test(activeTab.url),
  );
  const isCurrentBookmarked = $derived(
    activeTab !== null && shell.bookmarks.some((b) => b.url === activeTab.url),
  );
  const isSecureUrl = $derived(
    activeTab !== null && activeTab.url.toLowerCase().startsWith("https://"),
  );
  const selectedEngine = $derived<SearchEngineId>(
    normalizeSearchEngine(shell.settings.default_search_engine),
  );
  const aiAgentEnabled = $derived(
    shell.settings.developer_tools_enabled && shell.settings.ai_agent_enabled,
  );

  $effect(() => {
    if (!aiAgentEnabled) {
      aiSummary = null;
      aiSummarizing = false;
    }
  });

  const topBarVisible = $derived(
    showingWebpage &&
      !shell.browserHtmlFullscreen &&
      (shell.browserTopPeekOpen ||
        topBarHovered ||
        omniboxFocused ||
        showReader ||
        shell.downloadsOpen),
  );

  const inProgressDownloads = $derived(
    shell.downloads.filter((d) => d.state === "in_progress").length,
  );

  function readBounds(): BrowserBounds {
    if (!hostEl) {
      return { x: 0, y: 74, width: 1000, height: 640 };
    }
    const r = hostEl.getBoundingClientRect();
    return {
      x: Math.round(r.left),
      y: Math.round(r.top),
      width: Math.max(1, Math.round(r.width)),
      height: Math.max(1, Math.round(r.height)),
    };
  }

  function applySnapshot(snapshot: BrowserStateSnapshot) {
    tabs = snapshot.tabs;
    activeTabId = snapshot.active_tab_id;
    shell.syncBrowserSnapshot(snapshot);
    const current = snapshot.tabs.find((t) => t.id === snapshot.active_tab_id);
    if (!omniboxFocused) {
      omniboxValue = current && current.url !== "about:blank" ? current.url : "";
    }
  }

  async function runSafely(task: () => Promise<void>): Promise<void> {
    const hadError = localError !== null;
    try {
      localError = null;
      await task();
      if (hadError) {
        requestAnimationFrame(() => void syncBounds());
      }
    } catch (err) {
      localError = String(err);
      requestAnimationFrame(() => void syncBounds());
    }
  }

  async function syncBounds() {
    if (tabs.length === 0) return;
    await runSafely(async () => {
      await browserSetBounds(readBounds());
    });
  }

  function resetReaderState(changedNotice = false) {
    readerScanSeq += 1;
    readerLoading = false;
    readerOutline = null;
    readerSection = null;
    aiSummarizing = false;
    aiSummary = null;
    readerNotice =
      changedNotice && showReader ? "Page changed — click Scan to refresh." : null;
  }

  function handleEngineChange(nextEngine: string) {
    void shell.updateSettings({
      ...shell.settings,
      default_search_engine: normalizeSearchEngine(nextEngine),
    });
  }

  function toggleStudyFocus() {
    void shell.updateSettings({
      ...shell.settings,
      study_focus_enabled: !shell.settings.study_focus_enabled,
    });
  }

  async function handleOpenNewTab(initialInput = "") {
    resetReaderState(true);
    await runSafely(async () => {
      const snap = await browserOpenTab(initialInput, readBounds());
      applySnapshot(snap);
    });
    if (!initialInput.trim()) {
      omniboxValue = "";
      requestAnimationFrame(() => {
        homeInputEl?.focus();
      });
    }
  }

  async function handleNavigateOrOpen(rawInput: string) {
    const input = rawInput.trim();
    if (!input) return;
    omniboxFocused = false;
    topBarHovered = false;
    shell.browserTopPeekOpen = false;
    resetReaderState(true);

    if (activeTabId === null) {
      await handleOpenNewTab(input);
      return;
    }
    const id = activeTabId;
    await runSafely(async () => {
      const snap = await browserNavigate(id, input);
      applySnapshot(snap);
    });
    requestAnimationFrame(() => void syncBounds());
  }

  async function handleOmniboxSubmit(e: SubmitEvent) {
    e.preventDefault();
    await handleNavigateOrOpen(omniboxValue);
  }

  async function handleSwitchTab(tabId: number) {
    if (tabId !== activeTabId) {
      resetReaderState(true);
    }
    await runSafely(async () => {
      const snap = await browserSwitchTab(tabId);
      applySnapshot(snap);
    });
    requestAnimationFrame(() => void syncBounds());
  }

  async function handleCloseTab(tabId: number) {
    if (tabId === activeTabId) {
      resetReaderState(true);
    }
    await runSafely(async () => {
      const snap = await browserCloseTab(tabId);
      applySnapshot(snap);
    });
  }

  async function handleHibernateTab(tabId: number) {
    await runSafely(async () => {
      const snap = await browserHibernateTab(tabId);
      applySnapshot(snap);
    });
  }

  async function handleNavAction(action: "back" | "forward" | "reload" | "stop") {
    const tab = activeTab;
    if (!tab) return;
    if (tab.hibernated) {
      if (action === "reload" && tab.url !== "about:blank") {
        await handleSwitchTab(tab.id);
      }
      return;
    }
    const id = tab.id;
    await runSafely(async () => {
      await browserAction(id, action);
    });
  }

  async function handleBookmarkCurrent() {
    if (!activeTab || !/^https?:\/\//i.test(activeTab.url)) return;
    const existing = shell.bookmarks.find((b) => b.url === activeTab.url);
    if (existing) {
      await shell.deleteBookmark(existing.id);
    } else {
      await shell.addBookmark(activeTab.url, activeTab.title, "Browser");
    }
  }

  async function scanActivePage() {
    const tab = activeTab;
    if (!tab || tab.hibernated || tab.url === "about:blank") return;
    const id = tab.id;
    const seq = ++readerScanSeq;
    readerLoading = true;
    readerNotice = null;
    readerSection = null;
    aiSummary = null;
    await runSafely(async () => {
      const outline = await browserReaderOutline(id);
      if (disposed || seq !== readerScanSeq || activeTabId !== id) return;
      readerOutline = outline;
    });
    if (!disposed && seq === readerScanSeq) {
      readerLoading = false;
    }
  }

  async function toggleReader() {
    showReader = !showReader;
    if (showReader) {
      shell.downloadsOpen = false;
      requestAnimationFrame(() => void syncBounds());
      await scanActivePage();
    } else {
      readerSection = null;
      readerNotice = null;
      requestAnimationFrame(() => void syncBounds());
    }
  }

  function toggleDownloadsPanel() {
    shell.downloadsOpen = !shell.downloadsOpen;
    if (shell.downloadsOpen) {
      showReader = false;
    }
    requestAnimationFrame(() => void syncBounds());
  }

  async function openReaderSection(sectionId: number) {
    readerNotice = null;
    aiSummary = null;
    await runSafely(async () => {
      readerSection = await browserReaderReadSection(sectionId);
    });
  }

  async function summarizeWithAi(sectionId: number | null) {
    if (aiSummarizing) return;
    aiSummarizing = true;
    readerNotice = null;
    await runSafely(async () => {
      const res = await aiBrowserSummarize(sectionId);
      if (!disposed) aiSummary = res;
    });
    if (!disposed) aiSummarizing = false;
  }

  async function copyAiSummary() {
    if (!aiSummary) return;
    await runSafely(async () => {
      await navigator.clipboard.writeText(aiSummary!.summary);
      readerNotice = "Copied AI summary.";
    });
  }

  async function sendAiSummaryToWork() {
    if (!aiSummary) return;
    const { title, source_url, summary } = aiSummary;
    await runSafely(async () => {
      await aiSendSummaryToWork(title, source_url, summary);
      readerNotice = "AI summary queued for .work board.";
    });
  }

  async function copyReaderSection() {
    if (!readerSection) return;
    await runSafely(async () => {
      await navigator.clipboard.writeText(`${readerSection!.heading}\n\n${readerSection!.body}`);
      readerNotice = "Copied section text.";
    });
  }

  async function sendReaderSectionToWork() {
    if (!readerSection) return;
    const id = readerSection.id;
    await runSafely(async () => {
      const note = await browserReaderSendToWork(id);
      if (navigator.clipboard) {
        await navigator.clipboard.writeText(note.content).catch(() => {});
      }
      readerNotice = "Queued for .work board (also copied).";
    });
  }

  async function openDownloadedPdfInNote(notice: DownloadNotice) {
    shell.downloadsOpen = false;
    await shell.openFileInNoteWork(notice.file_path);
  }

  async function handleReopenClosedTab() {
    resetReaderState(true);
    await runSafely(async () => {
      const snap = await browserReopenClosedTab(readBounds());
      applySnapshot(snap);
    });
  }

  function cycleTab(delta: number) {
    if (tabs.length <= 1 || activeTabId === null) return;
    const idx = tabs.findIndex((t) => t.id === activeTabId);
    if (idx === -1) return;
    const nextIdx = (idx + delta + tabs.length) % tabs.length;
    void handleSwitchTab(tabs[nextIdx].id);
  }

  function jumpToTabIndex(index: number) {
    if (tabs.length === 0) return;
    const clamped = index < 0 ? tabs.length - 1 : Math.min(index, tabs.length - 1);
    void handleSwitchTab(tabs[clamped].id);
  }

  function focusUrlInput() {
    if (showingWebpage) {
      shell.browserTopPeekOpen = true;
      requestAnimationFrame(() => {
        if (!disposed) {
          omniboxEl?.focus();
          omniboxEl?.select();
        }
      });
    } else {
      requestAnimationFrame(() => {
        if (!disposed) {
          homeInputEl?.focus();
          homeInputEl?.select();
        }
      });
    }
  }

  function handleShortcut(action: BrowserShortcut) {
    if (action === "new_tab") {
      void handleOpenNewTab("");
    } else if (action === "close_tab") {
      if (activeTabId !== null) void handleCloseTab(activeTabId);
    } else if (action === "reopen_tab") {
      void handleReopenClosedTab();
    } else if (action === "focus_omnibox") {
      focusUrlInput();
    } else if (action === "reload") {
      void handleNavAction("reload");
    } else if (action === "back") {
      void handleNavAction("back");
    } else if (action === "forward") {
      void handleNavAction("forward");
    } else if (action === "next_tab") {
      cycleTab(1);
    } else if (action === "prev_tab") {
      cycleTab(-1);
    } else if (action === "tab_last") {
      jumpToTabIndex(-1);
    } else if (action === "toggle_calc") {
      void shell.toggleCalculator();
    } else if (action === "toggle_translate") {
      void shell.toggleTranslate();
    } else if (action === "open_spotlight") {
      void shell.toggleSpotlight();
    } else if (action.startsWith("tab_")) {
      const num = Number(action.slice(4));
      if (Number.isInteger(num) && num >= 1) {
        jumpToTabIndex(num - 1);
      }
    }
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (e.metaKey) return;
    if (e.repeat && e.code !== "Tab") return;

    if (!e.ctrlKey && !e.altKey && !e.shiftKey && e.code === "F5") {
      e.preventDefault();
      handleShortcut("reload");
      return;
    }
    if (e.altKey && !e.ctrlKey && !e.shiftKey) {
      if (e.code === "ArrowLeft") {
        e.preventDefault();
        handleShortcut("back");
      } else if (e.code === "ArrowRight") {
        e.preventDefault();
        handleShortcut("forward");
      }
      return;
    }
    if (!e.ctrlKey || e.altKey) return;

    if (e.code === "KeyT" && !e.shiftKey) {
      e.preventDefault();
      handleShortcut("new_tab");
    } else if (e.code === "KeyT" && e.shiftKey) {
      e.preventDefault();
      handleShortcut("reopen_tab");
    } else if (e.code === "KeyW" && !e.shiftKey) {
      e.preventDefault();
      handleShortcut("close_tab");
    } else if (e.code === "KeyL" && !e.shiftKey) {
      e.preventDefault();
      handleShortcut("focus_omnibox");
    } else if (e.code === "KeyR" && !e.shiftKey) {
      e.preventDefault();
      handleShortcut("reload");
    } else if (e.code === "Tab") {
      e.preventDefault();
      handleShortcut(e.shiftKey ? "prev_tab" : "next_tab");
    } else if (!e.shiftKey && e.code >= "Digit1" && e.code <= "Digit8") {
      e.preventDefault();
      handleShortcut(`tab_${e.code.slice(5)}` as BrowserShortcut);
    } else if (!e.shiftKey && e.code === "Digit9") {
      e.preventDefault();
      handleShortcut("tab_last");
    }
  }

  function handleTopBarMouseEnter() {
    if (topLeaveTimer !== null) {
      clearTimeout(topLeaveTimer);
      topLeaveTimer = null;
    }
    topBarHovered = true;
  }

  function handleTopBarMouseLeave() {
    if (topLeaveTimer !== null) clearTimeout(topLeaveTimer);
    topLeaveTimer = setTimeout(() => {
      topLeaveTimer = null;
      topBarHovered = false;
      shell.browserTopPeekOpen = false;
    }, 240);
  }

  function handleWindowResize() {
    void syncBounds();
  }

  $effect(() => {
    // Re-sync ChildWebView2 bounds immediately whenever the push-down bar, side panels, fullscreen, or webpage state changes
    const _w = showingWebpage;
    const _v = topBarVisible;
    const _r = showReader;
    const _d = shell.downloadsOpen;
    const _f = shell.browserHtmlFullscreen;
    void _w;
    void _v;
    void _r;
    void _d;
    void _f;
    requestAnimationFrame(() => {
      if (!disposed) void syncBounds();
    });
  });

  onMount(async () => {
    disposed = false;
    window.addEventListener("resize", handleWindowResize);
    window.addEventListener("keydown", handleWindowKeydown);

    shell.registerBrowserBridge({
      openNewTab: handleOpenNewTab,
      switchTab: handleSwitchTab,
      closeTab: handleCloseTab,
      hibernateTab: handleHibernateTab,
      openUrl: handleNavigateOrOpen,
      bookmarkCurrent: handleBookmarkCurrent,
    });

    await runSafely(async () => {
      const offState = await onBrowserStateChanged((snap) => {
        if (!disposed) applySnapshot(snap);
      });
      if (disposed) {
        offState();
        return;
      }
      unlistenState = offState;

      const offDownload = await onBrowserDownloadStarted((notice) => {
        if (disposed) return;
        shell.upsertDownload(notice);
        if (notice.state === "completed") {
          shell.downloadsOpen = true;
        }
        requestAnimationFrame(() => {
          if (!disposed) void syncBounds();
        });
      });
      if (disposed) {
        offDownload();
        return;
      }
      unlistenDownload = offDownload;

      const offShortcut = await onBrowserShortcut((action) => {
        if (!disposed) handleShortcut(action);
      });
      if (disposed) {
        offShortcut();
        return;
      }
      unlistenShortcut = offShortcut;

      const existing = shell.isPopout
        ? await browserRestorePopout(readBounds())
        : await browserGetState();
      if (disposed) return;
      applySnapshot(existing);
      if (existing.tabs.length > 0) {
        requestAnimationFrame(() => {
          if (!disposed) void syncBounds();
        });
      }

      if (shell.pendingBrowserTabSwitchId !== null) {
        const targetTabId = shell.pendingBrowserTabSwitchId;
        shell.pendingBrowserTabSwitchId = null;
        await handleSwitchTab(targetTabId);
      }

      if (shell.pendingBrowserUrl) {
        const url = shell.pendingBrowserUrl;
        shell.pendingBrowserUrl = null;
        const snap = await browserOpenTab(url, readBounds());
        if (disposed) return;
        applySnapshot(snap);
      }
    });

    if (!disposed && hostEl) {
      resizeObserver = new ResizeObserver(() => {
        if (!disposed) void syncBounds();
      });
      resizeObserver.observe(hostEl);
    }
  });

  onDestroy(() => {
    disposed = true;
    shell.registerBrowserBridge(null);
    shell.browserTopPeekOpen = false;
    if (topLeaveTimer !== null) clearTimeout(topLeaveTimer);
    window.removeEventListener("resize", handleWindowResize);
    window.removeEventListener("keydown", handleWindowKeydown);
    resizeObserver?.disconnect();
    resizeObserver = null;
    unlistenState?.();
    unlistenState = null;
    unlistenDownload?.();
    unlistenDownload = null;
    unlistenShortcut?.();
    unlistenShortcut = null;
  });
</script>

{#snippet studyFocusButton()}
  <button
    type="button"
    class={["study-focus-btn", shell.settings.study_focus_enabled && "on"]}
    title={shell.settings.study_focus_enabled
      ? "Study Focus Mode is ON (click to disable)"
      : "Study Focus Mode is OFF (click to enable)"}
    aria-label="Toggle Study Focus Mode"
    aria-pressed={shell.settings.study_focus_enabled}
    onclick={toggleStudyFocus}
  >
    <svg viewBox="0 0 20 20" fill="none" aria-hidden="true">
      <path
        d="M2.6 5.2C2.6 4.5 3.1 4 3.8 4H6.8C8.3 4 9.5 4.8 10 6C10.5 4.8 11.7 4 13.2 4H16.2C16.9 4 17.4 4.5 17.4 5.2V14.5C17.4 15.1 16.9 15.6 16.2 15.6H12.9C11.6 15.6 10.6 16 10 16.8C9.4 16 8.4 15.6 7.1 15.6H3.8C3.1 15.6 2.6 15.1 2.6 14.5V5.2Z"
        stroke="currentColor"
        stroke-width="1.65"
        stroke-linejoin="round"
      />
      <path d="M10 6V16.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
    </svg>
  </button>
{/snippet}

<div class="browser-root">
  <!-- Matte Charcoal Push-Down Top Browser Bar (physically pushes ChildWebView2 down) -->
  {#if topBarVisible}
    <div
      class="push-bar"
      role="toolbar"
      tabindex="-1"
      aria-label="Browser navigation"
      onmouseenter={handleTopBarMouseEnter}
      onmouseleave={handleTopBarMouseLeave}
    >
      <div class="nav-btns">
        <button
          type="button"
          class="bar-ico"
          title="Back (Alt+Left)"
          aria-label="Back"
          onclick={() => void handleNavAction("back")}
        >
          <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M10 3.5L5.5 8L10 12.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </button>

        <button
          type="button"
          class="bar-ico"
          title="Forward (Alt+Right)"
          aria-label="Forward"
          onclick={() => void handleNavAction("forward")}
        >
          <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M6 3.5L10.5 8L6 12.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </button>

        {#if activeTab?.is_loading}
          <button
            type="button"
            class="bar-ico"
            title="Stop loading"
            aria-label="Stop loading"
            onclick={() => void handleNavAction("stop")}
          >
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
            </svg>
          </button>
        {:else}
          <button
            type="button"
            class="bar-ico"
            title="Reload (Ctrl+R)"
            aria-label="Reload"
            onclick={() => void handleNavAction("reload")}
          >
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M12.6 7.8A4.8 4.8 0 1 1 11.4 4.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              <path d="M11.6 2.5V5.1H9" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </button>
        {/if}
      </div>

      <form class="omni-shell" onsubmit={handleOmniboxSubmit}>
        <div class="eng-icon-pill compact" title="Select search engine">
          <SiteFavicon kind={selectedEngine} size={15} />
          <svg class="eng-chev" viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <path d="M3 4.5L6 7.5L9 4.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
          <select
            class="eng-native-overlay"
            aria-label="Search engine"
            value={selectedEngine}
            onchange={(e) => handleEngineChange(e.currentTarget.value)}
          >
            {#each SEARCH_ENGINES as eng (eng.id)}
              <option value={eng.id}>{eng.label}</option>
            {/each}
          </select>
        </div>

        <span class={["lock-ico", isSecureUrl && "secure"]} aria-hidden="true">
          <svg viewBox="0 0 14 14" fill="none">
            <rect x="3" y="6.2" width="8" height="5.6" rx="1.4" stroke="currentColor" stroke-width="1.3" />
            <path d="M4.8 6.2V4.6A2.2 2.2 0 0 1 9.2 4.6V6.2" stroke="currentColor" stroke-width="1.3" />
          </svg>
        </span>

        <input
          class="omni-input"
          bind:this={omniboxEl}
          bind:value={omniboxValue}
          placeholder="Search or enter URL... (Ctrl+L)"
          spellcheck="false"
          autocomplete="off"
          onfocus={() => (omniboxFocused = true)}
          onblur={() => (omniboxFocused = false)}
        />

        <button
          type="button"
          class={["bar-ico star-btn", isCurrentBookmarked && "starred"]}
          title={isCurrentBookmarked ? "Remove bookmark" : "Bookmark this page"}
          aria-label="Bookmark page"
          disabled={!canBookmarkActive}
          onclick={() => void handleBookmarkCurrent()}
        >
          <svg viewBox="0 0 16 16" fill={isCurrentBookmarked ? "currentColor" : "none"} aria-hidden="true">
            <path
              d="M8 2.4L9.7 5.9L13.6 6.4L10.8 9.1L11.5 13L8 11.1L4.5 13L5.2 9.1L2.4 6.4L6.3 5.9L8 2.4Z"
              stroke="currentColor"
              stroke-width="1.35"
              stroke-linejoin="round"
            />
          </svg>
        </button>

        {@render studyFocusButton()}
      </form>

      <div class="right-tools">
        <button
          type="button"
          class={["tool-pill", showReader && "active"]}
          title={aiAgentEnabled ? "Live Web Reader & AI Summary" : "Live Web Reader"}
          onclick={() => void toggleReader()}
        >
          Reader
        </button>

        <button
          type="button"
          class={["tool-pill", shell.downloadsOpen && "active"]}
          title="Downloads"
          onclick={toggleDownloadsPanel}
        >
          Downloads{#if shell.downloads.length > 0} ({inProgressDownloads > 0 ? `${inProgressDownloads}↓` : shell.downloads.length}){/if}
        </button>
      </div>
    </div>
  {/if}

  {#if localError}
    <div class="err-line">
      <span>{localError}</span>
      <button type="button" class="err-x" onclick={() => (localError = null)}>×</button>
    </div>
  {/if}

  <div class="browser-body">
    <div class="webview-host" bind:this={hostEl}>
      {#if !showingWebpage}
        <div
          class="browser-home"
          style={`background-image: url(${shell.backgroundUrl})`}
        >
          <div class="home-scrim" aria-hidden="true"></div>

          <form class="home-search-bar" onsubmit={handleOmniboxSubmit}>
            <div class="eng-icon-pill" title="Select search engine">
              <SiteFavicon kind={selectedEngine} size={17} />
              <svg class="eng-chev" viewBox="0 0 12 12" fill="none" aria-hidden="true">
                <path d="M3 4.5L6 7.5L9 4.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
              <select
                class="eng-native-overlay"
                aria-label="Search engine"
                value={selectedEngine}
                onchange={(e) => handleEngineChange(e.currentTarget.value)}
              >
                {#each SEARCH_ENGINES as eng (eng.id)}
                  <option value={eng.id}>{eng.label}</option>
                {/each}
              </select>
            </div>

            <input
              class="home-input"
              bind:this={homeInputEl}
              bind:value={omniboxValue}
              placeholder="Search or enter URL"
              aria-label="Search or enter URL"
              spellcheck="false"
              autocomplete="off"
              onfocus={() => (omniboxFocused = true)}
              onblur={() => (omniboxFocused = false)}
            />

            {@render studyFocusButton()}

            <button
              type="submit"
              class="home-go"
              aria-label="Search"
              title="Search"
            >
              <svg viewBox="0 0 20 20" fill="none" aria-hidden="true">
                <circle cx="9.2" cy="9.2" r="5.6" stroke="currentColor" stroke-width="1.9" />
                <path d="M13.6 13.6L17.2 17.2" stroke="currentColor" stroke-width="2" stroke-linecap="round" />
              </svg>
            </button>
          </form>

          <!-- Compact Floating Downloaded Card on Browser Home (zero Z-order conflict when ChildWebView2 is hidden) -->
          {#if shell.downloads.length > 0}
            {#if shell.downloadsOpen}
              <aside class="home-dl-card" aria-label="Downloaded files">
                <div class="home-dl-head">
                  <span class="home-dl-pill">Downloaded</span>
                  <button
                    type="button"
                    class="panel-x"
                    title="Hide Downloads"
                    onclick={() => (shell.downloadsOpen = false)}
                  >
                    ×
                  </button>
                </div>
                <div class="home-dl-list">
                  {#each shell.downloads.slice(0, 6) as dl (dl.id)}
                    <div class="home-dl-row">
                      <div class="home-dl-top">
                        <span class="home-dl-name" title={dl.file_path}>{dl.file_name}</span>
                        {#if dl.state === "completed" && dl.is_pdf}
                          <button
                            type="button"
                            class="send-note-pill"
                            onclick={() => void openDownloadedPdfInNote(dl)}
                          >
                            Send To Note
                            <span class="pdf-dot" aria-hidden="true"></span>
                          </button>
                        {/if}
                        <button
                          type="button"
                          class="home-dl-ico"
                          title="Show in Folder"
                          aria-label={`Reveal ${dl.file_name} in folder`}
                          disabled={dl.state !== "completed"}
                          onclick={() => void revealFileInFolder(dl.file_path)}
                        >
                          <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                            <path d="M8 2.8V10.4M8 10.4L5.2 7.6M8 10.4L10.8 7.6M3 13H13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
                          </svg>
                        </button>
                      </div>
                    </div>
                  {/each}
                </div>
              </aside>
            {:else}
              <button
                type="button"
                class="home-dl-chip"
                onclick={() => (shell.downloadsOpen = true)}
              >
                Downloaded ({shell.downloads.length})
              </button>
            {/if}
          {/if}

          {#if activeTab?.hibernated && activeTab.url !== "about:blank"}
            <div class="hibernate-card">
              <div class="hib-title">Tab Hibernated</div>
              <div class="hib-url">{activeTab.url}</div>
              <button
                type="button"
                class="hib-resume"
                onclick={() => void handleSwitchTab(activeTab.id)}
              >
                Resume Tab
              </button>
            </div>
          {/if}
        </div>
      {/if}
    </div>

    {#if showReader && !shell.browserHtmlFullscreen}
      <aside class="side-panel" aria-label="Web Reader">
        <div class="panel-head">
          <strong>Web Reader</strong>
          <div class="panel-actions">
            <button
              type="button"
              class="mini-pill"
              disabled={readerLoading || !activeTab}
              onclick={() => void scanActivePage()}
            >
              {readerLoading ? "..." : "Scan"}
            </button>
            <button type="button" class="panel-x" onclick={() => void toggleReader()}>×</button>
          </div>
        </div>

        <div class="panel-scroll">
          {#if readerNotice}
            <p class="panel-muted">{readerNotice}</p>
          {/if}

          {#if readerLoading}
            <p class="panel-muted">Extracting page outline...</p>
          {:else if readerSection}
            <div class="reader-btns">
              <button
                type="button"
                class="mini-pill"
                onclick={() => {
                  readerSection = null;
                  aiSummary = null;
                }}
              >
                ← Outline
              </button>
              <button type="button" class="mini-pill" onclick={() => void copyReaderSection()}>
                Copy
              </button>
              {#if aiAgentEnabled}
                <button
                  type="button"
                  class="mini-pill"
                  disabled={aiSummarizing}
                  onclick={() => void summarizeWithAi(readerSection!.id)}
                >
                  {aiSummarizing ? "AI..." : "AI Summary"}
                </button>
              {/if}
              <button
                type="button"
                class="mini-pill primary"
                onclick={() => void sendReaderSectionToWork()}
              >
                To Work
              </button>
            </div>

            {#if aiAgentEnabled && aiSummary}
              <div class="ai-card">
                <div class="ai-card-head">
                  <span>{aiSummary.provider} · {aiSummary.model}</span>
                  <div class="panel-actions">
                    <button type="button" class="mini-pill" onclick={() => void copyAiSummary()}>
                      Copy
                    </button>
                    <button
                      type="button"
                      class="mini-pill primary"
                      onclick={() => void sendAiSummaryToWork()}
                    >
                      To Work
                    </button>
                  </div>
                </div>
                <div class="ai-card-body">{aiSummary.summary}</div>
              </div>
            {/if}

            <h3 class="sec-title">{readerSection.heading}</h3>
            <div class="sec-body">{readerSection.body || "(No body text in this section)"}</div>
          {:else if readerOutline}
            <div class="outline-head">
              <strong>{readerOutline.title}</strong>
              <div class="outline-sub">
                <span>{readerOutline.sections.length} sections</span>
                {#if aiAgentEnabled && readerOutline.sections.length > 0}
                  <button
                    type="button"
                    class="mini-pill primary"
                    disabled={aiSummarizing}
                    onclick={() => void summarizeWithAi(null)}
                  >
                    {aiSummarizing ? "Summarizing..." : "Summarize Page"}
                  </button>
                {/if}
              </div>
            </div>

            {#if aiAgentEnabled && aiSummary}
              <div class="ai-card">
                <div class="ai-card-head">
                  <span>{aiSummary.provider} · {aiSummary.model}</span>
                  <div class="panel-actions">
                    <button type="button" class="mini-pill" onclick={() => void copyAiSummary()}>
                      Copy
                    </button>
                    <button
                      type="button"
                      class="mini-pill primary"
                      onclick={() => void sendAiSummaryToWork()}
                    >
                      To Work
                    </button>
                  </div>
                </div>
                <div class="ai-card-body">{aiSummary.summary}</div>
              </div>
            {/if}

            {#if readerOutline.sections.length === 0}
              <p class="panel-muted">No readable sections found on this page.</p>
            {:else}
              <div class="outline-list">
                {#each readerOutline.sections as sec (sec.id)}
                  <button
                    type="button"
                    class="outline-row"
                    onclick={() => void openReaderSection(sec.id)}
                  >
                    <span class="outline-title">{sec.heading}</span>
                    {#if sec.preview}
                      <span class="outline-prev">{sec.preview}</span>
                    {/if}
                  </button>
                {/each}
              </div>
            {/if}
          {:else}
            <p class="panel-muted">Click Scan to extract headings &amp; paragraphs.</p>
          {/if}
        </div>
      </aside>
    {:else if showingWebpage && shell.downloadsOpen && !shell.browserHtmlFullscreen}
      <aside class="side-panel" aria-label="Downloads">
        <div class="panel-head">
          <strong>Downloaded</strong>
          <button type="button" class="panel-x" onclick={toggleDownloadsPanel}>×</button>
        </div>

        <div class="panel-scroll">
          {#if shell.downloads.length === 0}
            <p class="panel-muted">No downloads in this session.</p>
          {:else}
            {#each shell.downloads as dl (dl.id)}
              <div class="dl-card">
                <div class="dl-top">
                  <span class="dl-name" title={dl.file_path}>{dl.file_name}</span>
                  <button
                    type="button"
                    class="panel-x"
                    title="Dismiss"
                    onclick={() => shell.dismissDownload(dl.id)}
                  >
                    ×
                  </button>
                </div>
                <div class="dl-state">
                  {dl.state === "completed"
                    ? "Completed"
                    : dl.state === "interrupted"
                      ? "Interrupted"
                      : "Downloading..."}
                </div>
                {#if dl.state === "completed"}
                  <div class="dl-actions">
                    {#if dl.is_pdf}
                      <button
                        type="button"
                        class="mini-pill primary"
                        onclick={() => void openDownloadedPdfInNote(dl)}
                      >
                        Send To Note
                      </button>
                    {/if}
                    <button
                      type="button"
                      class="mini-pill"
                      onclick={() => void revealFileInFolder(dl.file_path)}
                    >
                      Show in Folder
                    </button>
                  </div>
                {/if}
              </div>
            {/each}
          {/if}
        </div>
      </aside>
    {/if}
  </div>
</div>

<style>
  .browser-root {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    background: #141519;
    overflow: hidden;
  }

  .push-bar {
    height: 46px;
    padding: 0 10px;
    background: #1e1f24;
    border-bottom: 1px solid rgba(255, 255, 255, 0.1);
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .nav-btns,
  .right-tools {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .bar-ico {
    width: 30px;
    height: 30px;
    padding: 0;
    border-radius: 7px;
    border: 1px solid transparent;
    background: transparent;
    color: #d4d4d8;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .bar-ico svg {
    width: 15px;
    height: 15px;
  }

  .bar-ico:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.08);
    border-color: rgba(255, 255, 255, 0.1);
    color: #ffffff;
  }

  .bar-ico:disabled {
    opacity: 0.35;
    cursor: not-allowed;
  }

  .star-btn.starred {
    color: #f4f4f6;
  }

  .omni-shell {
    flex: 1;
    min-width: 0;
    height: 34px;
    padding: 0 4px 0 4px;
    border-radius: 9px;
    background: #27282e;
    border: 1px solid rgba(255, 255, 255, 0.12);
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .omni-shell:focus-within {
    border-color: rgba(255, 255, 255, 0.32);
  }

  .eng-icon-pill {
    position: relative;
    height: 32px;
    padding: 0 7px 0 9px;
    border-radius: 8px;
    background: #27282e;
    border: 1px solid rgba(255, 255, 255, 0.14);
    color: #e4e4e7;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .eng-icon-pill.compact {
    height: 26px;
    padding: 0 6px 0 7px;
    border-radius: 6px;
    background: #1e1f24;
  }

  .eng-icon-pill:hover {
    background: #333640;
    border-color: rgba(255, 255, 255, 0.26);
  }

  .eng-chev {
    width: 11px;
    height: 11px;
    opacity: 0.82;
  }

  .eng-native-overlay {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    opacity: 0;
    cursor: pointer;
  }

  .eng-native-overlay option {
    background: #1e1f24;
    color: #f4f4f6;
  }

  .lock-ico {
    width: 14px;
    height: 14px;
    color: #71717a;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .lock-ico.secure {
    color: #22c55e;
  }

  .omni-input {
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0 4px;
    border: none;
    background: transparent;
    color: #f4f4f6;
    font-size: 13px;
  }

  .omni-input:focus {
    outline: none;
    border-color: transparent;
  }

  /* Study Focus Mode Status Button: white outline book on #1f9d55 green when ON */
  .study-focus-btn {
    width: 28px;
    height: 28px;
    padding: 0;
    border-radius: 7px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: #30323a;
    color: #a1a1aa;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    transition: background 140ms ease, border-color 140ms ease, color 140ms ease;
  }

  .study-focus-btn svg {
    width: 16px;
    height: 16px;
  }

  .study-focus-btn:hover {
    background: #3b3e47;
    color: #ffffff;
  }

  .study-focus-btn.on {
    background: #1f9d55;
    border-color: #22c55e;
    color: #ffffff;
  }

  .study-focus-btn.on:hover {
    background: #1a8748;
    border-color: #4ade80;
  }

  .tool-pill {
    height: 30px;
    padding: 0 10px;
    border-radius: 7px;
    border: 1px solid rgba(255, 255, 255, 0.12);
    background: #27282e;
    color: #e4e4e7;
    font-size: 12px;
    font-weight: 500;
  }

  .tool-pill:hover {
    background: #32343d;
    border-color: rgba(255, 255, 255, 0.24);
  }

  .tool-pill.active {
    background: #ffffff;
    border-color: #ffffff;
    color: #16171b;
  }

  .err-line {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 4px 12px;
    background: #2b2326;
    border-bottom: 1px solid rgba(248, 113, 113, 0.35);
    color: #fca5a5;
    font-size: 12px;
    flex-shrink: 0;
  }

  .err-x {
    border: none;
    background: transparent;
    color: #fca5a5;
    padding: 0 4px;
  }

  .browser-body {
    flex: 1;
    min-height: 0;
    display: flex;
    overflow: hidden;
  }

  .webview-host {
    flex: 1;
    min-width: 0;
    height: 100%;
    position: relative;
    background: #0d0e11;
  }

  /* Clean Mountain Browser Home */
  .browser-home {
    position: relative;
    width: 100%;
    height: 100%;
    background-size: cover;
    background-position: center 44%;
    display: flex;
    flex-direction: column;
    align-items: center;
    padding-top: 28px;
    overflow: hidden;
  }

  .home-scrim {
    position: absolute;
    inset: 0;
    background: linear-gradient(
      180deg,
      rgba(15, 23, 42, 0.22) 0%,
      rgba(15, 23, 42, 0.08) 45%,
      rgba(15, 23, 42, 0.26) 100%
    );
    pointer-events: none;
  }

  .home-search-bar {
    position: relative;
    z-index: 3;
    width: min(560px, calc(100% - 48px));
    height: 48px;
    padding: 0 7px 0 8px;
    border-radius: 13px;
    background: rgba(24, 25, 30, 0.78);
    border: 1px solid rgba(255, 255, 255, 0.24);
    backdrop-filter: blur(16px);
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.28);
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .home-dl-chip {
    position: absolute;
    top: 18px;
    right: 18px;
    z-index: 4;
    padding: 6px 12px;
    border-radius: 999px;
    background: rgba(24, 25, 30, 0.8);
    border: 1px solid rgba(255, 255, 255, 0.2);
    backdrop-filter: blur(14px);
    color: #f4f4f6;
    font-size: 12px;
    font-weight: 500;
  }

  .home-dl-card {
    position: absolute;
    top: 18px;
    right: 18px;
    z-index: 4;
    width: 280px;
    padding: 10px 12px;
    border-radius: 14px;
    background: rgba(24, 25, 30, 0.84);
    border: 1px solid rgba(255, 255, 255, 0.2);
    backdrop-filter: blur(18px);
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.36);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .home-dl-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .home-dl-pill {
    padding: 3px 12px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.12);
    border: 1px solid rgba(255, 255, 255, 0.16);
    font-size: 12px;
    font-weight: 600;
    color: #ffffff;
  }

  .home-dl-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .home-dl-row {
    padding: 7px 9px;
    border-radius: 10px;
    background: rgba(39, 40, 46, 0.86);
    border: 1px solid rgba(255, 255, 255, 0.1);
  }

  .home-dl-top {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .home-dl-name {
    flex: 1;
    min-width: 0;
    font-size: 12px;
    color: #f4f4f6;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .send-note-pill {
    padding: 2px 7px;
    border-radius: 999px;
    background: #2f313a;
    border: 1px solid rgba(255, 255, 255, 0.18);
    color: #ffffff;
    font-size: 10px;
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .send-note-pill:hover {
    background: #ffffff;
    color: #16171b;
  }

  .pdf-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: #ef4444;
  }

  .home-dl-ico {
    width: 24px;
    height: 24px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: #d4d4d8;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .home-dl-ico svg {
    width: 14px;
    height: 14px;
  }

  .home-dl-ico:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.12);
    color: #ffffff;
  }

  .home-input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: none;
    background: transparent;
    color: #ffffff;
    font-size: 15px;
    padding: 0 6px;
  }

  .home-input::placeholder {
    color: rgba(255, 255, 255, 0.72);
  }

  .home-input:focus {
    outline: none;
    border-color: transparent;
  }

  .home-go {
    width: 34px;
    height: 34px;
    padding: 0;
    border-radius: 9px;
    border: none;
    background: #ffffff;
    color: #16171b;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .home-go svg {
    width: 17px;
    height: 17px;
  }

  .home-go:hover {
    background: #e4e4e7;
    border-color: transparent;
  }

  .hibernate-card {
    position: relative;
    z-index: 3;
    margin-top: 84px;
    max-width: 440px;
    padding: 18px 22px;
    border-radius: 12px;
    background: rgba(26, 27, 32, 0.9);
    border: 1px solid rgba(255, 255, 255, 0.14);
    backdrop-filter: blur(16px);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    text-align: center;
  }

  .hib-title {
    font-size: 14px;
    font-weight: 600;
    color: #ffffff;
  }

  .hib-url {
    font-size: 12px;
    color: #a1a1aa;
    word-break: break-all;
  }

  .hib-resume {
    margin-top: 4px;
    padding: 7px 16px;
    border-radius: 8px;
    background: #ffffff;
    border-color: #ffffff;
    color: #16171b;
    font-size: 12.5px;
    font-weight: 600;
  }

  /* Side-docked Reader / Downloads Panel (never overlapped by ChildWebView2) */
  .side-panel {
    width: 336px;
    height: 100%;
    background: #1e1f24;
    border-left: 1px solid rgba(255, 255, 255, 0.1);
    display: flex;
    flex-direction: column;
    flex-shrink: 0;
    overflow: hidden;
  }

  .panel-head {
    padding: 10px 12px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 13px;
    color: #ffffff;
    flex-shrink: 0;
  }

  .panel-actions {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .panel-x {
    width: 24px;
    height: 24px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: #a1a1aa;
    font-size: 15px;
  }

  .panel-x:hover {
    background: rgba(255, 255, 255, 0.08);
    color: #ffffff;
  }

  .panel-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .panel-muted {
    margin: 0;
    font-size: 12px;
    color: #9ca3af;
  }

  .mini-pill {
    padding: 4px 9px;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: #27282e;
    color: #e4e4e7;
    font-size: 11.5px;
  }

  .mini-pill:hover:not(:disabled) {
    background: #33353e;
  }

  .mini-pill.primary {
    background: #ffffff;
    border-color: #ffffff;
    color: #16171b;
    font-weight: 600;
  }

  .reader-btns {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .outline-head {
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 13px;
  }

  .outline-sub {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11.5px;
    color: #9ca3af;
  }

  .outline-list {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .outline-row {
    width: 100%;
    padding: 8px 9px;
    border-radius: 8px;
    background: #25262c;
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    gap: 3px;
    text-align: left;
  }

  .outline-row:hover {
    background: #2f3139;
    border-color: rgba(255, 255, 255, 0.18);
  }

  .outline-title {
    font-size: 12.5px;
    font-weight: 500;
    color: #f4f4f6;
  }

  .outline-prev {
    font-size: 11px;
    color: #9ca3af;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .sec-title {
    margin: 0;
    font-size: 15px;
    color: #ffffff;
  }

  .sec-body {
    font-size: 12.5px;
    line-height: 1.55;
    color: #d4d4d8;
    white-space: pre-wrap;
  }

  .ai-card {
    padding: 9px 10px;
    border-radius: 8px;
    background: #25262c;
    border: 1px solid rgba(255, 255, 255, 0.12);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .ai-card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-size: 11px;
    color: #a1a1aa;
  }

  .ai-card-body {
    font-size: 12.5px;
    line-height: 1.5;
    color: #f4f4f6;
    white-space: pre-wrap;
  }

  .dl-card {
    padding: 9px 10px;
    border-radius: 8px;
    background: #25262c;
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .dl-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .dl-name {
    font-size: 12.5px;
    font-weight: 500;
    color: #f4f4f6;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dl-state {
    font-size: 11px;
    color: #9ca3af;
  }

  .dl-actions {
    display: flex;
    gap: 6px;
  }
</style>
