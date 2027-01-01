<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import SiteFavicon from "../components/SiteFavicon.svelte";
  import {
    isTauriRuntime,
    onSpotlightRefresh,
    spotlightDispatch,
    spotlightGetContext,
  } from "../lib/api";
  import {
    extractHostname,
    normalizeSearchEngine,
    SEARCH_ENGINES,
    type SearchEngineId,
  } from "../lib/icons";
  import type {
    SpotlightContextSnapshot,
    SpotlightDispatchPayload,
  } from "../lib/types";

  interface ResultRow {
    id: string;
    group: "action" | "tab" | "file" | "bookmark";
    title: string;
    subtitle: string;
    url?: string;
    fileKind?: "note" | "work" | "pdf";
    badge?: string;
    payload: SpotlightDispatchPayload;
  }

  let query = $state("");
  let engine = $state<SearchEngineId>("duckduckgo");
  let ctx = $state<SpotlightContextSnapshot | null>(null);
  let selectedIdx = $state(0);
  let inputEl: HTMLInputElement | undefined;
  let unlistenRefresh: (() => void) | null = null;

  function looksLikeDirectUrl(raw: string): boolean {
    const t = raw.trim();
    if (!t || /\s/.test(t)) return false;
    if (/^https?:\/\//i.test(t) || /^localhost(:\d+)?/i.test(t)) return true;
    return /^[a-z0-9-]+(\.[a-z0-9-]+)+(\/.*)?$/i.test(t);
  }

  const results = $derived.by<ResultRow[]>(() => {
    const q = query.trim();
    const ql = q.toLowerCase();
    const rows: ResultRow[] = [];

    if (q) {
      const engLabel = SEARCH_ENGINES.find((e) => e.id === engine)?.label ?? "Search";
      const isUrl = looksLikeDirectUrl(q);
      rows.push({
        id: "action-search",
        group: "action",
        title: isUrl ? `Go to ${q}` : `Search "${q}" with ${engLabel}`,
        subtitle: isUrl ? "Open directly in Browser" : `Press Enter to search via ${engLabel}`,
        url: isUrl ? q : `https://${engine === "duckduckgo" ? "duckduckgo.com" : engine === "google" ? "google.com" : engine === "bing" ? "bing.com" : "search.brave.com"}`,
        payload: { kind: "search_web", query: q, engine },
      });
    }

    if (ctx) {
      const matchingTabs = ctx.tabs
        .filter((t) => {
          if (!ql) return true;
          return (
            t.title.toLowerCase().includes(ql) ||
            t.url.toLowerCase().includes(ql)
          );
        })
        .slice(0, 5);

      for (const tab of matchingTabs) {
        rows.push({
          id: `tab-${tab.id}`,
          group: "tab",
          title: tab.title || (tab.url === "about:blank" ? "New Tab" : tab.url),
          subtitle: tab.url === "about:blank" ? "Open tab" : extractHostname(tab.url) || tab.url,
          url: tab.url,
          badge: tab.is_playing_audio ? "Audio" : tab.hibernated ? "Hibernated" : "Tab",
          payload: { kind: "switch_tab", tab_id: tab.id },
        });
      }

      const matchingFiles = ctx.files
        .filter((f) => {
          if (!ql) return true;
          return (
            f.title.toLowerCase().includes(ql) ||
            f.kind.toLowerCase().includes(ql)
          );
        })
        .slice(0, 5);

      for (const file of matchingFiles) {
        rows.push({
          id: `file-${file.path}`,
          group: "file",
          title: file.title,
          subtitle: `.${file.kind}${file.pinned ? " · Pinned" : ""}`,
          fileKind: file.kind,
          badge: `.${file.kind}`,
          payload: { kind: "open_file", path: file.path, file_kind: file.kind },
        });
      }

      if (ql) {
        const seenUrl = new Set<string>();
        for (const bm of ctx.bookmarks) {
          if (seenUrl.size >= 4) break;
          if (
            bm.title.toLowerCase().includes(ql) ||
            bm.url.toLowerCase().includes(ql)
          ) {
            seenUrl.add(bm.url);
            rows.push({
              id: `bm-${bm.id}`,
              group: "bookmark",
              title: bm.title,
              subtitle: extractHostname(bm.url) || bm.url,
              url: bm.url,
              badge: "Bookmark",
              payload: { kind: "search_web", query: bm.url, engine: null },
            });
          }
        }
        for (const h of ctx.history) {
          if (seenUrl.size >= 6) break;
          if (
            !seenUrl.has(h.url) &&
            (h.title.toLowerCase().includes(ql) || h.url.toLowerCase().includes(ql))
          ) {
            seenUrl.add(h.url);
            rows.push({
              id: `hist-${h.id}`,
              group: "bookmark",
              title: h.title || h.url,
              subtitle: extractHostname(h.url) || h.url,
              url: h.url,
              badge: "History",
              payload: { kind: "search_web", query: h.url, engine: null },
            });
          }
        }
      }
    }

    return rows;
  });

  $effect(() => {
    if (selectedIdx >= results.length) {
      selectedIdx = Math.max(0, results.length - 1);
    }
  });

  async function refreshContext() {
    try {
      const snap = await spotlightGetContext();
      ctx = snap;
      engine = normalizeSearchEngine(snap.settings.default_search_engine);
    } catch {
      // ignore outside desktop
    }
    requestAnimationFrame(() => {
      inputEl?.focus();
      inputEl?.select();
    });
  }

  async function closeSelf() {
    if (isTauriRuntime()) {
      await getCurrentWindow().close();
    } else {
      window.close();
    }
  }

  async function runRow(row: ResultRow) {
    await spotlightDispatch(row.payload);
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === "Escape" || (e.altKey && e.code === "KeyF")) {
      e.preventDefault();
      void closeSelf();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      if (results.length > 0) {
        selectedIdx = (selectedIdx + 1) % results.length;
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (results.length > 0) {
        selectedIdx = (selectedIdx - 1 + results.length) % results.length;
      }
    } else if (e.key === "Enter") {
      e.preventDefault();
      const target = results[selectedIdx];
      if (target) {
        void runRow(target);
      } else if (query.trim()) {
        void spotlightDispatch({ kind: "search_web", query: query.trim(), engine });
      }
    }
  }

  function handleHeaderMouseDown(e: MouseEvent) {
    if (e.button !== 0 || !isTauriRuntime()) return;
    if ((e.target as HTMLElement | null)?.closest("button, input, select")) return;
    void getCurrentWindow().startDragging();
  }

  onMount(() => {
    void refreshContext();
    void onSpotlightRefresh(() => {
      query = "";
      selectedIdx = 0;
      void refreshContext();
    }).then((off) => {
      unlistenRefresh = off;
    });
  });

  onDestroy(() => {
    unlistenRefresh?.();
    unlistenRefresh = null;
  });
</script>

<svelte:window onkeydown={handleKeydown} />

<div class="spot-shell">
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header class="spot-top" onmousedown={handleHeaderMouseDown}>
    <div class="spot-search-row">
      <div class="eng-icon-pill" title="Select search engine">
        <SiteFavicon kind={engine} size={16} />
        <svg class="eng-chev" viewBox="0 0 12 12" fill="none" aria-hidden="true">
          <path d="M3 4.5L6 7.5L9 4.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
        <select
          class="eng-native-overlay"
          aria-label="Search engine"
          bind:value={engine}
        >
          {#each SEARCH_ENGINES as opt (opt.id)}
            <option value={opt.id}>{opt.label}</option>
          {/each}
        </select>
      </div>

      <input
        bind:this={inputEl}
        bind:value={query}
        class="spot-input"
        placeholder="Search web, enter URL, jump to tab or file..."
        spellcheck="false"
        autocomplete="off"
      />

      <button
        type="button"
        class="spot-close"
        title="Close (Esc)"
        aria-label="Close Search"
        onclick={() => void closeSelf()}
      >
        ×
      </button>
    </div>
  </header>

  <div class="spot-list" role="listbox" aria-label="Search results">
    {#if results.length === 0}
      <div class="spot-empty">Type a search query, URL, open tab, or Workspace file name.</div>
    {:else}
      {#each results as row, idx (row.id)}
        <button
          type="button"
          role="option"
          aria-selected={idx === selectedIdx}
          class={["spot-row", idx === selectedIdx && "selected"]}
          onmouseenter={() => (selectedIdx = idx)}
          onclick={() => void runRow(row)}
        >
          {#if row.fileKind}
            <span class="file-chip" aria-hidden="true">
              {#if row.fileKind === "work"}
                <svg viewBox="0 0 20 20" fill="none">
                  <path d="M10 3.2L16.2 6.6V13.4L10 16.8L3.8 13.4V6.6L10 3.2Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                  <path d="M3.8 6.6L10 10L16.2 6.6M10 10V16.8" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" />
                </svg>
              {:else}
                <svg viewBox="0 0 20 20" fill="none">
                  <path d="M5.5 2.8H11.8L15.2 6.2V16.5C15.2 17 14.8 17.4 14.3 17.4H5.5C5 17.4 4.6 17 4.6 16.5V3.7C4.6 3.2 5 2.8 5.5 2.8Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                  <path d="M11.6 2.8V6.4H15.2M7.2 10.6H12.6M7.2 13.4H11" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
                </svg>
              {/if}
            </span>
          {:else}
            <span class="ico-chip">
              <SiteFavicon url={row.url ?? ""} size={16} />
            </span>
          {/if}

          <div class="row-text">
            <span class="row-title">{row.title}</span>
            <span class="row-sub">{row.subtitle}</span>
          </div>

          {#if row.badge}
            <span class="row-badge">{row.badge}</span>
          {/if}
        </button>
      {/each}
    {/if}
  </div>

  <footer class="spot-foot">
    <span><kbd>↑↓</kbd> Navigate</span>
    <span><kbd>Enter</kbd> Open</span>
    <span><kbd>Alt+F</kbd> / <kbd>Esc</kbd> Close</span>
  </footer>
</div>

<style>
  .spot-shell {
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.14);
    color: #f4f4f6;
    overflow: hidden;
  }

  .spot-top {
    padding: 12px 12px 10px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    background: #202127;
    flex-shrink: 0;
  }

  .spot-search-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .eng-icon-pill {
    position: relative;
    height: 34px;
    padding: 0 8px 0 9px;
    border-radius: 9px;
    background: #292b33;
    border: 1px solid rgba(255, 255, 255, 0.14);
    color: #d4d4d8;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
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

  .spot-input {
    flex: 1;
    min-width: 0;
    height: 34px;
    padding: 0 8px;
    border: none;
    background: transparent;
    color: #ffffff;
    font-size: 15px;
  }

  .spot-input::placeholder {
    color: #71717a;
  }

  .spot-input:focus {
    outline: none;
    border-color: transparent;
  }

  .spot-close {
    width: 28px;
    height: 28px;
    padding: 0;
    border-radius: 7px;
    border: 1px solid transparent;
    background: transparent;
    color: #a1a1aa;
    font-size: 17px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .spot-close:hover {
    background: rgba(255, 255, 255, 0.08);
    color: #ffffff;
  }

  .spot-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .spot-row {
    width: 100%;
    padding: 8px 10px;
    border-radius: 8px;
    border: 1px solid transparent;
    background: transparent;
    display: flex;
    align-items: center;
    gap: 10px;
    text-align: left;
  }

  .spot-row.selected,
  .spot-row:hover {
    background: #2a2c34;
    border-color: rgba(255, 255, 255, 0.12);
  }

  .ico-chip,
  .file-chip {
    width: 28px;
    height: 28px;
    border-radius: 7px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #ffffff;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .file-chip svg {
    width: 15px;
    height: 15px;
  }

  .row-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .row-title {
    font-size: 13px;
    font-weight: 500;
    color: #f4f4f6;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .row-sub {
    font-size: 11px;
    color: #9ca3af;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .row-badge {
    font-size: 10.5px;
    font-family: var(--font-mono);
    padding: 2px 7px;
    border-radius: 5px;
    background: #23242a;
    border: 1px solid rgba(255, 255, 255, 0.08);
    color: #a1a1aa;
    flex-shrink: 0;
  }

  .spot-empty {
    padding: 28px 16px;
    text-align: center;
    font-size: 12.5px;
    color: #9ca3af;
  }

  .spot-foot {
    padding: 7px 12px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    background: #17181d;
    display: flex;
    align-items: center;
    gap: 14px;
    font-size: 11px;
    color: #9ca3af;
    flex-shrink: 0;
  }

  kbd {
    font-family: var(--font-mono);
    font-size: 10px;
    padding: 1px 5px;
    border-radius: 4px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #e4e4e7;
    margin-right: 4px;
  }
</style>
