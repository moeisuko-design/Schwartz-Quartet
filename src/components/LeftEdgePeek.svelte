<script lang="ts">
  import {
    browserClearCookies,
    browserClearHistory,
    browserListCookies,
    browserListHistory,
  } from "../lib/api";
  import { extractHostname, formatRelativeTime } from "../lib/icons";
  import { shell } from "../lib/stores/shell.svelte";
  import type { CookieDomainSummary, HistoryEntry, ModuleId } from "../lib/types";
  import SiteFavicon from "./SiteFavicon.svelte";

  type AccordionSection = "bookmark" | "history" | "cookies" | null;

  let openSection = $state<AccordionSection>("bookmark");
  let historyItems = $state<HistoryEntry[]>([]);
  let cookieDomains = $state<CookieDomainSummary[]>([]);
  let loadingHistory = $state(false);
  let loadingCookies = $state(false);
  let confirmClearHistory = $state(false);
  let confirmClearCookies = $state(false);
  let notice = $state<string | null>(null);
  let confirmTimer: ReturnType<typeof setTimeout> | null = null;

  const canBookmarkActive = $derived(
    shell.activeBrowserTab !== null && /^https?:\/\//i.test(shell.activeBrowserTab.url),
  );

  function resetConfirm() {
    confirmClearHistory = false;
    confirmClearCookies = false;
    if (confirmTimer !== null) {
      clearTimeout(confirmTimer);
      confirmTimer = null;
    }
  }

  function armConfirm(kind: "history" | "cookies") {
    resetConfirm();
    if (kind === "history") confirmClearHistory = true;
    else confirmClearCookies = true;
    confirmTimer = setTimeout(() => resetConfirm(), 4000);
  }

  async function refreshHistory() {
    loadingHistory = true;
    try {
      historyItems = await browserListHistory(40);
    } catch {
      // ignore
    } finally {
      loadingHistory = false;
    }
  }

  async function refreshCookies() {
    loadingCookies = true;
    try {
      cookieDomains = await browserListCookies();
    } catch {
      // ignore
    } finally {
      loadingCookies = false;
    }
  }

  async function toggleSection(sec: Exclude<AccordionSection, null>) {
    notice = null;
    resetConfirm();
    openSection = openSection === sec ? null : sec;
    if (openSection === "history") {
      await refreshHistory();
    } else if (openSection === "cookies") {
      await refreshCookies();
    }
  }

  async function handleClearHistory() {
    if (!confirmClearHistory) {
      armConfirm("history");
      return;
    }
    resetConfirm();
    try {
      const removed = await browserClearHistory();
      historyItems = [];
      notice = `Cleared ${removed} history entries.`;
    } catch (err) {
      notice = String(err);
    }
  }

  async function handleClearCookies() {
    if (!confirmClearCookies) {
      armConfirm("cookies");
      return;
    }
    resetConfirm();
    try {
      await browserClearCookies();
      cookieDomains = [];
      notice = "All cookies cleared.";
    } catch (err) {
      notice = String(err);
    }
  }

  function switchModuleTo(mod: ModuleId) {
    if (mod === "note_work") {
      void shell.openWorkspaceHub();
    } else {
      void shell.openModule(mod);
    }
    if (shell.settings.edge_peek_enabled) {
      shell.leftPeekOpen = false;
    }
  }

  $effect(() => {
    if (shell.activeModule === "browser" && shell.leftPeekOpen) {
      if (openSection === "history") {
        void refreshHistory();
      } else if (openSection === "cookies") {
        void refreshCookies();
      }
    }
  });
</script>

<aside class="left-peek" aria-label="Navigation and context panel">
  {#if !shell.isPopout}
    <nav class="mod-switcher" aria-label="Switch module">
      <button
        type="button"
        class={["mod-btn", shell.activeModule === "dashboard" && "active"]}
        onclick={() => switchModuleTo("dashboard")}
      >
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <rect x="2" y="2" width="5" height="5" rx="1.2" stroke="currentColor" stroke-width="1.3" />
          <rect x="9" y="2" width="5" height="5" rx="1.2" stroke="currentColor" stroke-width="1.3" />
          <rect x="2" y="9" width="5" height="5" rx="1.2" stroke="currentColor" stroke-width="1.3" />
          <rect x="9" y="9" width="5" height="5" rx="1.2" stroke="currentColor" stroke-width="1.3" />
        </svg>
        <span>Dashboard</span>
      </button>

      <button
        type="button"
        class={["mod-btn", shell.activeModule === "browser" && "active"]}
        onclick={() => switchModuleTo("browser")}
      >
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <circle cx="8" cy="8" r="5.8" stroke="currentColor" stroke-width="1.3" />
          <ellipse cx="8" cy="8" rx="2.5" ry="5.8" stroke="currentColor" stroke-width="1.2" />
          <path d="M2.5 8H13.5" stroke="currentColor" stroke-width="1.2" />
        </svg>
        <span>Browser</span>
      </button>

      <button
        type="button"
        class={["mod-btn", shell.activeModule === "note_work" && "active"]}
        onclick={() => switchModuleTo("note_work")}
      >
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M8 2L13.4 5V11L8 14L2.6 11V5L8 2Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" />
          <path d="M2.6 5L8 8L13.4 5M8 8V14" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" />
        </svg>
        <span>Workspace</span>
      </button>
    </nav>
  {:else}
    <div class="popout-chip">
      <span>Pop-out: {shell.activeModule === "browser" ? "Browser" : "Workspace"}</span>
    </div>
  {/if}

  {#if shell.activeModule === "browser"}
    <div class="peek-body">
      <div class="sec-head">
        <span>TABS ({shell.browserTabs.length})</span>
        <button
          type="button"
          class="head-btn"
          title="Open new tab (Ctrl+T)"
          onclick={() => {
            void shell.openBrowserNewTab("");
          }}
        >
          + New
        </button>
      </div>

      <div class="tab-list">
        {#if shell.browserTabs.length === 0}
          <div class="empty-hint">No open tabs</div>
        {:else}
          {#each shell.browserTabs as tab (tab.id)}
            <div
              class={[
                "tab-row",
                tab.id === shell.browserActiveTabId && "active",
                tab.hibernated && tab.url !== "about:blank" && "hibernated",
              ]}
              role="button"
              tabindex="0"
              onclick={() => void shell.switchBrowserTab(tab.id)}
              onkeydown={(e) => e.key === "Enter" && void shell.switchBrowserTab(tab.id)}
            >
              <SiteFavicon url={tab.url} size={16} />
              <span class="tab-name" title={tab.url}>
                {tab.is_loading ? "Loading... " : ""}{tab.title || (tab.url === "about:blank" ? "New Tab" : tab.url)}
              </span>

              {#if tab.is_playing_audio}
                <span class="audio-pill" title="Playing audio (protected from freeze)">
                  <span class="audio-dot"></span>
                  <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
                    <path d="M2.5 5.2H4.8L7.6 2.8V11.2L4.8 8.8H2.5V5.2Z" fill="currentColor" />
                    <path d="M9.7 4.7C10.5 5.4 10.9 6.2 10.9 7C10.9 7.8 10.5 8.6 9.7 9.3" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" />
                  </svg>
                </span>
              {:else if tab.hibernated && tab.url !== "about:blank"}
                <span class="zzz-tag" title="Hibernated (0 MB WebView2 RAM)">💤</span>
              {/if}

              <div class="row-actions">
                {#if tab.id !== shell.browserActiveTabId && !tab.hibernated}
                  <button
                    type="button"
                    class="row-act"
                    title="Hibernate tab to free RAM"
                    onclick={(e) => {
                      e.stopPropagation();
                      void shell.hibernateBrowserTab(tab.id);
                    }}
                  >
                    z
                  </button>
                {/if}
                <button
                  type="button"
                  class="row-act"
                  title="Close tab"
                  onclick={(e) => {
                    e.stopPropagation();
                    void shell.closeBrowserTab(tab.id);
                  }}
                >
                  ×
                </button>
              </div>
            </div>
          {/each}
        {/if}
      </div>

      <div class="accordion">
        <!-- Bookmark -->
        <div class={["acc-card", openSection === "bookmark" && "open"]}>
          <button
            type="button"
            class="acc-head"
            aria-expanded={openSection === "bookmark"}
            onclick={() => void toggleSection("bookmark")}
          >
            <span class="acc-title">
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M4 2.5H12V13.8L8 10.9L4 13.8V2.5Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
              </svg>
              Bookmark
            </span>
            <span class="acc-count">{shell.bookmarks.length}</span>
          </button>

          {#if openSection === "bookmark"}
            <div class="acc-body">
              {#if canBookmarkActive}
                <button
                  type="button"
                  class="acc-action-btn"
                  onclick={() => void shell.bookmarkCurrentBrowserTab()}
                >
                  + Bookmark current page
                </button>
              {/if}
              {#if shell.bookmarks.length === 0}
                <div class="empty-hint">No bookmarks yet</div>
              {:else}
                {#each shell.bookmarks as bm (bm.id)}
                  <div
                    class="link-row"
                    role="button"
                    tabindex="0"
                    onclick={() => void shell.openBookmarkInBrowser(bm.url)}
                    onkeydown={(e) => e.key === "Enter" && void shell.openBookmarkInBrowser(bm.url)}
                  >
                    <SiteFavicon url={bm.url} size={15} />
                    <div class="link-meta">
                      <span class="link-title">{bm.title}</span>
                      <span class="link-host">{extractHostname(bm.url) || bm.url}</span>
                    </div>
                    <button
                      type="button"
                      class="row-act"
                      title="Remove bookmark"
                      onclick={(e) => {
                        e.stopPropagation();
                        void shell.deleteBookmark(bm.id);
                      }}
                    >
                      ×
                    </button>
                  </div>
                {/each}
              {/if}
            </div>
          {/if}
        </div>

        <!-- History -->
        <div class={["acc-card", openSection === "history" && "open"]}>
          <button
            type="button"
            class="acc-head"
            aria-expanded={openSection === "history"}
            onclick={() => void toggleSection("history")}
          >
            <span class="acc-title">
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <circle cx="8" cy="8" r="5.5" stroke="currentColor" stroke-width="1.35" />
                <path d="M8 5.2V8.2L10.2 9.4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" />
              </svg>
              History
            </span>
            <span class="acc-count">{historyItems.length}</span>
          </button>

          {#if openSection === "history"}
            <div class="acc-body">
              <div class="acc-toolbar">
                <button
                  type="button"
                  class={["acc-danger-btn", confirmClearHistory && "armed"]}
                  onclick={() => void handleClearHistory()}
                >
                  {confirmClearHistory ? "Sure? Clear History" : "Clear History"}
                </button>
              </div>
              {#if loadingHistory}
                <div class="empty-hint">Loading...</div>
              {:else if historyItems.length === 0}
                <div class="empty-hint">No browsing history</div>
              {:else}
                {#each historyItems as item (item.id)}
                  <button
                    type="button"
                    class="link-row btn-row"
                    onclick={() => void shell.openBookmarkInBrowser(item.url)}
                  >
                    <SiteFavicon url={item.url} size={15} />
                    <div class="link-meta">
                      <span class="link-title">{item.title || item.url}</span>
                      <span class="link-host">
                        {extractHostname(item.url)} · {formatRelativeTime(item.visited_at)}
                      </span>
                    </div>
                  </button>
                {/each}
              {/if}
            </div>
          {/if}
        </div>

        <!-- Cookies -->
        <div class={["acc-card", openSection === "cookies" && "open"]}>
          <button
            type="button"
            class="acc-head"
            aria-expanded={openSection === "cookies"}
            onclick={() => void toggleSection("cookies")}
          >
            <span class="acc-title">
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M13.3 8.9A5.5 5.5 0 1 1 7.1 2.7A3.1 3.1 0 0 0 10.6 6.2A3.1 3.1 0 0 0 13.3 8.9Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                <circle cx="6.3" cy="7.3" r="0.7" fill="currentColor" />
                <circle cx="9.2" cy="10.2" r="0.7" fill="currentColor" />
                <circle cx="6.4" cy="10.6" r="0.7" fill="currentColor" />
              </svg>
              Cookies
            </span>
            <span class="acc-count">{cookieDomains.length}</span>
          </button>

          {#if openSection === "cookies"}
            <div class="acc-body">
              <div class="acc-toolbar">
                <button
                  type="button"
                  class={["acc-danger-btn", confirmClearCookies && "armed"]}
                  onclick={() => void handleClearCookies()}
                >
                  {confirmClearCookies ? "Sure? Clear Cookies" : "Clear Cookies"}
                </button>
              </div>
              {#if loadingCookies}
                <div class="empty-hint">Reading cookies...</div>
              {:else if cookieDomains.length === 0}
                <div class="empty-hint">No stored cookies</div>
              {:else}
                {#each cookieDomains.slice(0, 30) as c (c.domain)}
                  <div class="cookie-row">
                    <SiteFavicon url={`https://${c.domain}`} size={14} />
                    <span class="cookie-domain">{c.domain}</span>
                    <span class="cookie-cnt">{c.count}</span>
                  </div>
                {/each}
              {/if}
            </div>
          {/if}
        </div>

        {#if notice}
          <p class="peek-notice">{notice}</p>
        {/if}
      </div>
    </div>
  {:else}
    <!-- Dashboard / Workspace: Recent Files -->
    <div class="peek-body">
      <div class="sec-head">
        <span>RECENT FILES</span>
        <button
          type="button"
          class="head-btn"
          onclick={() => switchModuleTo("note_work")}
        >
          All Files
        </button>
      </div>

      <div class="recent-list">
        {#if shell.recentFiles.length === 0}
          <div class="empty-hint">No recent notes or work boards yet.</div>
        {:else}
          {#each shell.recentFiles.slice(0, 14) as rf (rf.id)}
            <button
              type="button"
              class="file-row"
              onclick={() => {
                void shell.openWorkspaceFile(rf.path, rf.kind);
                if (shell.settings.edge_peek_enabled) shell.leftPeekOpen = false;
              }}
            >
              <span class="file-icon-box" aria-hidden="true">
                {#if rf.kind === "work"}
                  <svg viewBox="0 0 20 20" fill="none">
                    <path d="M10 3.2L16.2 6.6V13.4L10 16.8L3.8 13.4V6.6L10 3.2Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                    <path d="M3.8 6.6L10 10L16.2 6.6M10 10V16.8" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" />
                  </svg>
                {:else}
                  <svg viewBox="0 0 20 20" fill="none">
                    <path d="M5.5 2.8H11.8L15.2 6.2V16.5C15.2 17 14.8 17.4 14.3 17.4H5.5C5 17.4 4.6 17 4.6 16.5V3.7C4.6 3.2 5 2.8 5.5 2.8Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                    <path d="M11.6 2.8V6.4H15.2M7.2 10.2H12.6M7.2 13.2H11" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
                  </svg>
                {/if}
              </span>
              <div class="file-meta">
                <span class="file-title">{rf.title}</span>
                <span class="file-sub">
                  .{rf.kind} · {formatRelativeTime(rf.last_opened_at)}
                </span>
              </div>
            </button>
          {/each}
        {/if}
      </div>

      <div class="quick-create">
        <button
          type="button"
          class="qc-btn"
          onclick={() => {
            void shell.createNewNoteInWorkspace();
            if (shell.settings.edge_peek_enabled) shell.leftPeekOpen = false;
          }}
        >
          + Note
        </button>
        <button
          type="button"
          class="qc-btn"
          onclick={() => {
            void shell.createNewWorkInWorkspace();
            if (shell.settings.edge_peek_enabled) shell.leftPeekOpen = false;
          }}
        >
          + Work
        </button>
      </div>
    </div>
  {/if}
</aside>

<style>
  .left-peek {
    width: 286px;
    height: 100%;
    background: rgba(30, 31, 36, 0.95);
    border-right: 1px solid rgba(255, 255, 255, 0.1);
    backdrop-filter: blur(18px);
    display: flex;
    flex-direction: column;
    padding: 10px;
    gap: 10px;
    color: #f4f4f6;
    overflow: hidden;
  }

  .mod-switcher {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 4px;
    padding: 3px;
    border-radius: 9px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.08);
    flex-shrink: 0;
  }

  .mod-btn {
    padding: 6px 4px;
    border-radius: 7px;
    border: 1px solid transparent;
    background: transparent;
    color: #a1a1aa;
    font-size: 11px;
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    min-width: 0;
    white-space: nowrap;
  }

  .mod-btn svg {
    width: 13px;
    height: 13px;
    flex-shrink: 0;
  }

  .mod-btn span {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .mod-btn:hover {
    background: rgba(255, 255, 255, 0.06);
    border-color: transparent;
    color: #f4f4f6;
  }

  .mod-btn.active {
    background: #2f313a;
    border-color: rgba(255, 255, 255, 0.14);
    color: #ffffff;
  }

  .popout-chip {
    padding: 7px 10px;
    border-radius: 8px;
    background: #23242a;
    border: 1px solid rgba(255, 255, 255, 0.08);
    font-size: 12px;
    color: #d4d4d8;
    font-weight: 500;
  }

  .peek-body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
    overflow: hidden;
  }

  .sec-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.06em;
    color: #9ca3af;
    padding: 0 2px;
    flex-shrink: 0;
  }

  .head-btn {
    padding: 2px 8px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 500;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #e4e4e7;
  }

  .head-btn:hover {
    background: #33353e;
    border-color: rgba(255, 255, 255, 0.2);
  }

  .tab-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-height: 40%;
    overflow-y: auto;
    flex-shrink: 0;
  }

  .tab-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 8px;
    border-radius: 8px;
    background: #24252b;
    border: 1px solid transparent;
    cursor: pointer;
    user-select: none;
  }

  .tab-row:hover {
    background: #2d2f37;
    border-color: rgba(255, 255, 255, 0.08);
  }

  .tab-row.active {
    background: #31333d;
    border-color: rgba(255, 255, 255, 0.18);
  }

  .tab-row.hibernated {
    opacity: 0.72;
  }

  .tab-name {
    flex: 1;
    min-width: 0;
    font-size: 12.5px;
    color: #f4f4f6;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .audio-pill {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 2px 6px;
    border-radius: 999px;
    background: rgba(31, 157, 85, 0.22);
    border: 1px solid rgba(34, 197, 94, 0.4);
    color: #86efac;
    flex-shrink: 0;
  }

  .audio-pill svg {
    width: 11px;
    height: 11px;
  }

  .audio-dot {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: #22c55e;
  }

  .zzz-tag {
    font-size: 11px;
    flex-shrink: 0;
  }

  .row-actions {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    opacity: 0;
    transition: opacity 100ms ease;
    flex-shrink: 0;
  }

  .tab-row:hover .row-actions,
  .tab-row.active .row-actions,
  .link-row:hover .row-act {
    opacity: 1;
  }

  .row-act {
    width: 20px;
    height: 20px;
    padding: 0;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: #a1a1aa;
    font-size: 12px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .row-act:hover {
    background: rgba(255, 255, 255, 0.12);
    color: #ffffff;
  }

  .accordion {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .acc-card {
    background: #23242a;
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 9px;
    overflow: hidden;
    flex-shrink: 0;
  }

  .acc-head {
    width: 100%;
    padding: 8px 10px;
    border: none;
    border-radius: 0;
    background: transparent;
    color: #f4f4f6;
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 12.5px;
    font-weight: 500;
  }

  .acc-head:hover {
    background: rgba(255, 255, 255, 0.04);
    border-color: transparent;
  }

  .acc-title {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }

  .acc-title svg {
    width: 14px;
    height: 14px;
    color: #a1a1aa;
  }

  .acc-count {
    font-size: 11px;
    font-family: var(--font-mono);
    padding: 1px 7px;
    border-radius: 999px;
    background: #2e3038;
    color: #d4d4d8;
  }

  .acc-body {
    border-top: 1px solid rgba(255, 255, 255, 0.07);
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-height: 210px;
    overflow-y: auto;
  }

  .acc-toolbar {
    display: flex;
    justify-content: flex-end;
    margin-bottom: 2px;
  }

  .acc-action-btn,
  .acc-danger-btn {
    width: 100%;
    padding: 5px 8px;
    border-radius: 6px;
    font-size: 11.5px;
    background: #2a2c33;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #e4e4e7;
    text-align: center;
  }

  .acc-action-btn:hover,
  .acc-danger-btn:hover {
    background: #353740;
    border-color: rgba(255, 255, 255, 0.22);
  }

  .acc-danger-btn.armed {
    background: #dc2626;
    border-color: #ef4444;
    color: #ffffff;
    font-weight: 600;
  }

  .link-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 7px;
    border-radius: 7px;
    cursor: pointer;
    text-align: left;
  }

  .link-row.btn-row {
    width: 100%;
    border: none;
    background: transparent;
  }

  .link-row:hover {
    background: rgba(255, 255, 255, 0.07);
    border-color: transparent;
  }

  .link-meta {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .link-title {
    font-size: 12px;
    color: #f4f4f6;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .link-host {
    font-size: 10.5px;
    color: #9ca3af;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .cookie-row {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 5px 7px;
    border-radius: 6px;
    font-size: 11.5px;
  }

  .cookie-domain {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: #e4e4e7;
  }

  .cookie-cnt {
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: #9ca3af;
  }

  .peek-notice {
    margin: 2px 4px;
    font-size: 11px;
    color: #a1a1aa;
  }

  .recent-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .file-row {
    width: 100%;
    padding: 7px 8px;
    border-radius: 9px;
    border: 1px solid rgba(255, 255, 255, 0.07);
    background: #23242a;
    display: flex;
    align-items: center;
    gap: 10px;
    text-align: left;
  }

  .file-row:hover {
    background: #2c2e36;
    border-color: rgba(255, 255, 255, 0.16);
  }

  .file-icon-box {
    width: 34px;
    height: 34px;
    border-radius: 8px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #ffffff;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .file-icon-box svg {
    width: 18px;
    height: 18px;
  }

  .file-meta {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .file-title {
    font-size: 12.5px;
    font-weight: 500;
    color: #f4f4f6;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .file-sub {
    font-size: 11px;
    color: #9ca3af;
  }

  .quick-create {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
    padding-top: 6px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    flex-shrink: 0;
  }

  .qc-btn {
    padding: 8px 10px;
    border-radius: 8px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #f4f4f6;
    font-size: 12.5px;
    font-weight: 500;
  }

  .qc-btn:hover {
    background: #33353e;
    border-color: rgba(255, 255, 255, 0.24);
  }

  .empty-hint {
    padding: 10px 8px;
    font-size: 11.5px;
    color: #9ca3af;
    text-align: center;
  }
</style>
