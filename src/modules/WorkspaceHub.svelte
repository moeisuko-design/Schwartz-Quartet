<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import {
    noteNewBlank,
    noteOpenFile,
    onP2pStateChanged,
    p2pGetStatus,
    p2pHostRoom,
    p2pJoinRoom,
    p2pLeaveRoom,
    revealFileInFolder,
    workNewBoard,
    workOpenFile,
    workspaceDeleteFiles,
    workspaceHasUnsaved,
    workspaceImportFile,
    workspaceListFiles,
    workspaceOpenSaveFolder,
    workspaceRenameFile,
    workspaceTogglePin,
  } from "../lib/api";
  import { formatFileSize } from "../lib/icons";
  import { shell } from "../lib/stores/shell.svelte";
  import type {
    JoinApprovalMode,
    P2pRoomSnapshot,
    PermissionTier,
    RoomDocKind,
    WorkspaceFileItem,
  } from "../lib/types";

  type FilterTab = "all" | "pinned" | "note" | "work" | "pdf";
  type QuickPickMode = "none" | "rename" | "pin";

  const NAME_STORAGE_KEY = "meitnerium_p2p_display_name";

  function loadDisplayName(): string {
    try {
      const saved = localStorage.getItem(NAME_STORAGE_KEY);
      if (saved && saved.trim()) return saved.trim().slice(0, 40);
    } catch {
      // ignore storage errors
    }
    return "Student";
  }

  function saveDisplayName(name: string) {
    try {
      const clean = name.trim().slice(0, 40);
      if (clean) localStorage.setItem(NAME_STORAGE_KEY, clean);
    } catch {
      // ignore storage errors
    }
  }

  function formatShortDate(ms: number): string {
    if (!ms || ms <= 0) return "";
    const d = new Date(ms);
    const dd = String(d.getDate()).padStart(2, "0");
    const mm = String(d.getMonth() + 1).padStart(2, "0");
    return `${dd}/${mm}`;
  }

  let files = $state<WorkspaceFileItem[]>([]);
  let loading = $state(true);
  let search = $state("");
  let filter = $state<FilterTab>("all");
  let viewMode = $state<"grid" | "list">("grid");
  let quickMenuOpen = $state(false);
  let selectMode = $state(false);
  let quickPickMode = $state<QuickPickMode>("none");
  let selectedPaths = $state<Set<string>>(new Set());
  let confirmBulkDelete = $state(false);
  let localError = $state<string | null>(null);

  let menuTarget = $state<{ file: WorkspaceFileItem; x: number; y: number } | null>(null);
  let renameTarget = $state<WorkspaceFileItem | null>(null);
  let renameDraft = $state("");
  let renameInputEl = $state<HTMLInputElement | undefined>(undefined);
  let deleteConfirmTarget = $state<WorkspaceFileItem | null>(null);

  // Embedded Host / Join Room state
  let roomTab = $state<"host" | "join">("host");
  let hostDocKind = $state<RoomDocKind>("note");
  let displayName = $state(loadDisplayName());
  let defaultRole = $state<PermissionTier>("co_editor");
  let approvalMode = $state<JoinApprovalMode>("open");
  let hostPasscode = $state("");
  let ticketInput = $state("");
  let joinPasscode = $state("");
  let roomBusy = $state<string | null>(null);
  let roomError = $state<string | null>(null);
  let copiedTicket = $state(false);

  let p2pRoom = $state.raw<P2pRoomSnapshot>({
    active: false,
    doc_kind: null,
    room_title: "",
    ticket: "",
    my_peer_id: "",
    display_name: "",
    my_role: null,
    am_muted: false,
    local_muted: false,
    room_locked: false,
    approval_mode: "open",
    pending_joins: [],
    peers: [],
    chat_messages: [],
    last_notice: null,
  });

  let unlistenP2p: (() => void) | null = null;
  let disposed = false;

  const menuFile = $derived(menuTarget?.file ?? null);

  const selectedFiles = $derived(files.filter((f) => selectedPaths.has(f.path)));
  const singleSelectedHostFile = $derived.by(() => {
    if (selectedFiles.length !== 1) return null;
    const f = selectedFiles[0];
    return f.kind === hostDocKind ? f : null;
  });

  $effect(() => {
    if (renameTarget && renameInputEl) {
      renameInputEl.focus();
      renameInputEl.select();
    }
  });

  const filteredFiles = $derived.by(() => {
    const q = search.trim().toLowerCase();
    return files.filter((f) => {
      if (filter === "pinned" && !f.pinned) return false;
      if (filter === "note" && f.kind !== "note") return false;
      if (filter === "work" && f.kind !== "work") return false;
      if (filter === "pdf" && f.kind !== "pdf") return false;
      if (q && !f.title.toLowerCase().includes(q) && !f.kind.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
  });

  const ONE_DAY_MS = 24 * 60 * 60 * 1000;

  const groupedSections = $derived.by(() => {
    const now = Date.now();
    const pinned: WorkspaceFileItem[] = [];
    const today: WorkspaceFileItem[] = [];
    const earlier: WorkspaceFileItem[] = [];

    for (const f of filteredFiles) {
      if (f.pinned) {
        pinned.push(f);
      } else if (f.modified_ms > 0 && now - f.modified_ms <= ONE_DAY_MS) {
        today.push(f);
      } else {
        earlier.push(f);
      }
    }

    const groups: { id: string; label: string; items: WorkspaceFileItem[] }[] = [];
    if (pinned.length > 0) groups.push({ id: "pinned", label: "Pinned", items: pinned });
    if (today.length > 0) groups.push({ id: "today", label: "Today", items: today });
    if (earlier.length > 0) groups.push({ id: "earlier", label: "Earlier", items: earlier });
    return groups;
  });

  async function loadFiles() {
    loading = true;
    localError = null;
    try {
      files = await workspaceListFiles();
    } catch (err) {
      localError = String(err);
    } finally {
      loading = false;
    }
  }

  function clearModes() {
    selectMode = false;
    quickPickMode = "none";
    selectedPaths = new Set();
    confirmBulkDelete = false;
  }

  async function handleImport() {
    quickMenuOpen = false;
    localError = null;
    try {
      const added = await workspaceImportFile();
      if (added) {
        await loadFiles();
        await shell.refreshSnapshot();
      }
    } catch (err) {
      localError = String(err);
    }
  }

  async function handleTogglePin(file: WorkspaceFileItem) {
    menuTarget = null;
    localError = null;
    try {
      files = await workspaceTogglePin(file.path);
    } catch (err) {
      localError = String(err);
    }
  }

  function startRename(file: WorkspaceFileItem) {
    menuTarget = null;
    quickPickMode = "none";
    renameTarget = file;
    renameDraft = file.title;
  }

  async function submitRename(e: SubmitEvent) {
    e.preventDefault();
    if (!renameTarget) return;
    const target = renameTarget;
    const nextName = renameDraft.trim();
    if (!nextName) return;
    localError = null;
    try {
      files = await workspaceRenameFile(target.path, nextName);
      renameTarget = null;
      await shell.refreshSnapshot();
    } catch (err) {
      localError = String(err);
    }
  }

  async function confirmDeleteSingle() {
    if (!deleteConfirmTarget) return;
    const target = deleteConfirmTarget;
    deleteConfirmTarget = null;
    localError = null;
    try {
      files = await workspaceDeleteFiles([target.path]);
      await shell.refreshSnapshot();
    } catch (err) {
      localError = String(err);
    }
  }

  function toggleSelectPath(path: string) {
    const next = new Set(selectedPaths);
    if (next.has(path)) next.delete(path);
    else next.add(path);
    selectedPaths = next;
    confirmBulkDelete = false;
  }

  function handleSelectAllToggle() {
    quickMenuOpen = false;
    quickPickMode = "none";
    if (!selectMode) {
      selectMode = true;
      selectedPaths = new Set(filteredFiles.map((f) => f.path));
      confirmBulkDelete = false;
      return;
    }
    if (selectedPaths.size === filteredFiles.length && filteredFiles.length > 0) {
      clearModes();
    } else {
      selectedPaths = new Set(filteredFiles.map((f) => f.path));
      confirmBulkDelete = false;
    }
  }

  function handleQuickRename() {
    quickMenuOpen = false;
    if (selectedFiles.length === 1) {
      startRename(selectedFiles[0]);
      return;
    }
    selectMode = false;
    selectedPaths = new Set();
    quickPickMode = "rename";
  }

  async function handleQuickPin() {
    quickMenuOpen = false;
    if (selectedFiles.length > 0) {
      localError = null;
      try {
        let updated = files;
        for (const f of selectedFiles) {
          updated = await workspaceTogglePin(f.path);
        }
        files = updated;
        clearModes();
      } catch (err) {
        localError = String(err);
      }
      return;
    }
    selectMode = false;
    selectedPaths = new Set();
    quickPickMode = "pin";
  }

  function handleQuickDelete() {
    quickMenuOpen = false;
    quickPickMode = "none";
    if (selectedPaths.size > 0) {
      void handleBulkDelete();
      return;
    }
    selectMode = true;
    selectedPaths = new Set();
    confirmBulkDelete = false;
  }

  async function handleBulkDelete() {
    if (selectedPaths.size === 0) return;
    if (!confirmBulkDelete) {
      confirmBulkDelete = true;
      return;
    }
    const paths = Array.from(selectedPaths);
    confirmBulkDelete = false;
    localError = null;
    try {
      files = await workspaceDeleteFiles(paths);
      clearModes();
      await shell.refreshSnapshot();
    } catch (err) {
      localError = String(err);
    }
  }

  function openMenuFor(file: WorkspaceFileItem, x: number, y: number) {
    quickMenuOpen = false;
    const clampedX = Math.min(x, window.innerWidth - 180);
    const clampedY = Math.min(y, window.innerHeight - 210);
    menuTarget = { file, x: Math.max(8, clampedX), y: Math.max(36, clampedY) };
  }

  function handleCardClick(file: WorkspaceFileItem) {
    menuTarget = null;
    quickMenuOpen = false;
    if (quickPickMode === "rename") {
      startRename(file);
      return;
    }
    if (quickPickMode === "pin") {
      quickPickMode = "none";
      void handleTogglePin(file);
      return;
    }
    if (selectMode) {
      toggleSelectPath(file.path);
      return;
    }
    void shell.openWorkspaceFile(file.path, file.kind);
  }

  // Embedded Host / Join Room actions
  async function handleHostRoom(e: SubmitEvent) {
    e.preventDefault();
    if (roomBusy) return;
    roomError = null;
    if (!(await shell.confirmDiscardIfDirty(hostDocKind))) {
      return;
    }
    const name = displayName.trim() || "Host";
    saveDisplayName(name);
    roomBusy = "Starting room...";
    try {
      // Option A: if user explicitly selected 1 matching file, load it;
      // otherwise always start a fresh blank document so stale private notes in RAM are never shared.
      if (singleSelectedHostFile) {
        if (hostDocKind === "note") {
          await noteOpenFile(singleSelectedHostFile.path);
        } else {
          await workOpenFile(singleSelectedHostFile.path);
        }
      } else if (hostDocKind === "note") {
        await noteNewBlank("Shared Note", "ruled");
      } else {
        await workNewBoard("Shared Work");
      }
      await p2pHostRoom(
        hostDocKind,
        name,
        hostPasscode.trim() || null,
        defaultRole,
        approvalMode,
      );
      hostPasscode = "";
      shell.pendingNoteWorkTab = hostDocKind;
      shell.pendingOpenFriends = true;
      shell.workspaceView = "editor";
    } catch (err) {
      roomError = String(err);
    } finally {
      roomBusy = null;
    }
  }

  async function handleJoinRoom(e: SubmitEvent) {
    e.preventDefault();
    if (roomBusy) return;
    roomError = null;
    const ticket = ticketInput.trim();
    if (!ticket) {
      roomError = "Paste a Room Ticket (mtroom1:...) first.";
      return;
    }
    const unsaved = await workspaceHasUnsaved();
    if (
      unsaved &&
      !window.confirm(
        "You have unsaved changes in your local Workspace. Joining a room will replace the shared document and discard unsaved local edits. Continue?",
      )
    ) {
      return;
    }
    const name = displayName.trim() || "Guest";
    saveDisplayName(name);
    roomBusy = "Joining room...";
    try {
      const snap = await p2pJoinRoom(ticket, name, joinPasscode.trim() || null);
      ticketInput = "";
      joinPasscode = "";
      shell.pendingNoteWorkTab = snap.doc_kind ?? "note";
      shell.pendingOpenFriends = true;
      shell.workspaceView = "editor";
    } catch (err) {
      roomError = String(err);
    } finally {
      roomBusy = null;
    }
  }

  async function handleLeaveActiveRoom() {
    if (roomBusy) return;
    roomError = null;
    roomBusy = "Closing...";
    try {
      p2pRoom = await p2pLeaveRoom();
    } catch (err) {
      roomError = String(err);
    } finally {
      roomBusy = null;
    }
  }

  async function handleCopyActiveTicket() {
    if (!p2pRoom.ticket || !navigator.clipboard) return;
    try {
      await navigator.clipboard.writeText(p2pRoom.ticket);
      copiedTicket = true;
      setTimeout(() => (copiedTicket = false), 1600);
    } catch {
      roomError = "Clipboard unavailable.";
    }
  }

  function openActiveRoomEditor() {
    shell.pendingNoteWorkTab = p2pRoom.doc_kind ?? "note";
    shell.pendingOpenFriends = true;
    shell.workspaceView = "editor";
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      menuTarget = null;
      quickMenuOpen = false;
      renameTarget = null;
      deleteConfirmTarget = null;
      clearModes();
    }
  }

  onMount(async () => {
    disposed = false;
    void loadFiles();
    try {
      const snap = await p2pGetStatus();
      if (!disposed) p2pRoom = snap;
    } catch {
      // ignore outside desktop
    }
    const off = await onP2pStateChanged((snap) => {
      if (!disposed) p2pRoom = snap;
    });
    if (disposed) {
      off();
      return;
    }
    unlistenP2p = off;
  });

  onDestroy(() => {
    disposed = true;
    unlistenP2p?.();
    unlistenP2p = null;
  });
</script>

<svelte:window
  onkeydown={handleWindowKeydown}
  onclick={() => {
    menuTarget = null;
    quickMenuOpen = false;
  }}
/>

{#snippet fileOutlineIcon(kind: "note" | "work" | "pdf", large = false)}
  <span class={["file-icon-box", large && "large"]} aria-hidden="true">
    {#if kind === "work"}
      <svg viewBox="0 0 24 24" fill="none">
        <path d="M12 3.8L19.4 7.9V16.1L12 20.2L4.6 16.1V7.9L12 3.8Z" stroke="currentColor" stroke-width="1.65" stroke-linejoin="round" />
        <path d="M4.6 7.9L12 12L19.4 7.9M12 12V20.2" stroke="currentColor" stroke-width="1.55" stroke-linejoin="round" />
      </svg>
    {:else if kind === "pdf"}
      <svg viewBox="0 0 24 24" fill="none">
        <path d="M6.5 3.4H14.2L18.4 7.6V19.6C18.4 20.2 17.9 20.6 17.3 20.6H6.5C5.9 20.6 5.5 20.2 5.5 19.6V4.4C5.5 3.8 5.9 3.4 6.5 3.4Z" stroke="currentColor" stroke-width="1.65" stroke-linejoin="round" />
        <path d="M14 3.4V7.8H18.4" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" />
        <rect x="8.2" y="11" width="7.6" height="5.4" rx="1" stroke="currentColor" stroke-width="1.4" />
        <path d="M10.2 13.7H13.8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
      </svg>
    {:else}
      <svg viewBox="0 0 24 24" fill="none">
        <path d="M6.5 3.4H14.2L18.4 7.6V19.6C18.4 20.2 17.9 20.6 17.3 20.6H6.5C5.9 20.6 5.5 20.2 5.5 19.6V4.4C5.5 3.8 5.9 3.4 6.5 3.4Z" stroke="currentColor" stroke-width="1.65" stroke-linejoin="round" />
        <path d="M14 3.4V7.8H18.4M8.5 12H15.2M8.5 15.6H13.2" stroke="currentColor" stroke-width="1.55" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    {/if}
  </span>
{/snippet}

<section
  class="hub-root"
  style={`background-image: url(${shell.backgroundUrl})`}
  aria-label="Workspace Save All"
>
  <div class="hub-scrim" aria-hidden="true"></div>

  <div class="hub-split">
    <!-- LEFT COLUMN: Create Note/Work + Quick Chevron Menu (top) & Host/Join Room (bottom) -->
    <div class="left-col">
      <!-- Top-Left: Square Creation Tiles + '>' Action Popover -->
      <div class="create-cluster">
        <div class="create-squares">
          <button
            type="button"
            class="sq-create"
            onclick={() => void shell.createNewNoteInWorkspace()}
          >
            {@render fileOutlineIcon("note", true)}
            <span class="sq-label">Create Note</span>
          </button>

          <button
            type="button"
            class="sq-create"
            onclick={() => void shell.createNewWorkInWorkspace()}
          >
            {@render fileOutlineIcon("work", true)}
            <span class="sq-label">Create Work</span>
          </button>

          <div class="chev-wrap">
            <button
              type="button"
              class={["chev-btn", quickMenuOpen && "open"]}
              title="File actions"
              aria-label="Workspace file actions"
              aria-expanded={quickMenuOpen}
              onclick={(e) => {
                e.stopPropagation();
                menuTarget = null;
                quickMenuOpen = !quickMenuOpen;
              }}
            >
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path
                  d="M6 3.5L10.5 8L6 12.5"
                  stroke="currentColor"
                  stroke-width="1.8"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
            </button>

            {#if quickMenuOpen}
              <div
                class="qa-popover"
                role="menu"
                tabindex="-1"
                onclick={(e) => e.stopPropagation()}
                onkeydown={(e) => e.key === "Escape" && (quickMenuOpen = false)}
              >
                <button type="button" role="menuitem" class="qa-pill" onclick={() => void handleImport()}>
                  Import File
                </button>
                <button type="button" role="menuitem" class="qa-pill" onclick={handleSelectAllToggle}>
                  {selectMode && selectedPaths.size === filteredFiles.length && filteredFiles.length > 0
                    ? "Clear Select"
                    : "Select All"}
                </button>
                <button type="button" role="menuitem" class="qa-pill" onclick={handleQuickRename}>
                  Rename
                </button>
                <button type="button" role="menuitem" class="qa-pill" onclick={() => void handleQuickPin()}>
                  Pin File
                </button>
                <button type="button" role="menuitem" class="qa-pill danger" onclick={handleQuickDelete}>
                  Delete
                </button>
                <div class="qa-sep"></div>
                <button
                  type="button"
                  role="menuitem"
                  class="qa-pill"
                  onclick={() => {
                    quickMenuOpen = false;
                    void workspaceOpenSaveFolder();
                  }}
                >
                  Save Folder
                </button>
              </div>
            {/if}
          </div>
        </div>
      </div>

      <!-- Bottom-Left: Embedded Host / Join Room Card (from Workspace + Host/Join Room NEW) -->
      <div class="room-card" aria-label="Note Friend Room">
        {#if p2pRoom.active}
          <div class="room-live">
            <div class="room-live-head">
              <span class="live-dot"></span>
              <strong>.{p2pRoom.doc_kind ?? "note"} Room Live</strong>
            </div>
            <div class="room-live-title" title={p2pRoom.room_title}>
              {p2pRoom.room_title || "Untitled Room"}
            </div>
            <div class="room-live-meta">
              {p2pRoom.my_role === "host" ? "Host" : p2pRoom.my_role === "co_editor" ? "Co-Editor" : "Read-Only"} · {p2pRoom.peers.length} {p2pRoom.peers.length === 1 ? "peer" : "peers"}
            </div>
            <div class="room-live-actions">
              <button type="button" class="room-btn primary" onclick={openActiveRoomEditor}>
                Open Room
              </button>
              <button type="button" class="room-btn" onclick={() => void handleCopyActiveTicket()}>
                {copiedTicket ? "Copied" : "Copy Ticket"}
              </button>
              <button
                type="button"
                class="room-btn danger"
                disabled={roomBusy !== null}
                onclick={() => void handleLeaveActiveRoom()}
              >
                {p2pRoom.my_role === "host" ? "Close Room" : "Leave Room"}
              </button>
            </div>
          </div>
        {:else}
          <div class="room-seg" role="tablist" aria-label="Room mode">
            <button
              type="button"
              role="tab"
              aria-selected={roomTab === "host"}
              class={["seg-btn", roomTab === "host" && "active"]}
              onclick={() => {
                roomTab = "host";
                roomError = null;
              }}
            >
              Host
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={roomTab === "join"}
              class={["seg-btn", roomTab === "join" && "active"]}
              onclick={() => {
                roomTab = "join";
                roomError = null;
              }}
            >
              Join
            </button>
          </div>

          {#if roomTab === "host"}
            <form class="room-form" onsubmit={handleHostRoom}>
              <div class="room-heading">Host Room</div>

              <label class="rf-field">
                <span>Display Name</span>
                <input
                  type="text"
                  maxlength="40"
                  placeholder="Your name"
                  bind:value={displayName}
                  disabled={roomBusy !== null}
                />
              </label>

              <div class="doc-kind-row">
                <button
                  type="button"
                  class={["dk-btn", hostDocKind === "note" && "active"]}
                  onclick={() => (hostDocKind = "note")}
                  disabled={roomBusy !== null}
                >
                  Host Note
                </button>
                <button
                  type="button"
                  class={["dk-btn", hostDocKind === "work" && "active"]}
                  onclick={() => (hostDocKind = "work")}
                  disabled={roomBusy !== null}
                >
                  Host Work
                </button>
              </div>

              {#if singleSelectedHostFile}
                <div class="rf-hint" title={singleSelectedHostFile.path}>
                  File: {singleSelectedHostFile.title}.{singleSelectedHostFile.kind}
                </div>
              {:else}
                <div class="rf-hint">
                  File: New blank {hostDocKind === "note" ? "note" : "work board"}
                </div>
              {/if}

              <label class="rf-field">
                <span>Joiner Tier</span>
                <select bind:value={defaultRole} disabled={roomBusy !== null}>
                  <option value="co_editor">Co-Editor</option>
                  <option value="view_only">Read-Only</option>
                </select>
              </label>

              <label class="rf-field">
                <span>Room Entry Policy</span>
                <select bind:value={approvalMode} disabled={roomBusy !== null}>
                  <option value="open">Anyone With Ticket</option>
                  <option value="require_approval">Require Host Approval</option>
                </select>
              </label>

              <label class="rf-field">
                <span>Room passcode</span>
                <input
                  type="password"
                  placeholder="Optional"
                  bind:value={hostPasscode}
                  disabled={roomBusy !== null}
                />
              </label>

              {#if roomError}
                <div class="room-err">{roomError}</div>
              {/if}

              <button type="submit" class="room-cta" disabled={roomBusy !== null}>
                {roomBusy ?? "Host"}
              </button>
            </form>
          {:else}
            <form class="room-form" onsubmit={handleJoinRoom}>
              <div class="room-heading">Join Room</div>

              <label class="rf-field">
                <span>Display Name</span>
                <input
                  type="text"
                  maxlength="40"
                  placeholder="Your name"
                  bind:value={displayName}
                  disabled={roomBusy !== null}
                />
              </label>

              <label class="rf-field">
                <span>Room Ticket</span>
                <input
                  type="text"
                  placeholder="Paste mtroom1:..."
                  bind:value={ticketInput}
                  disabled={roomBusy !== null}
                />
              </label>

              <label class="rf-field">
                <span>Room passcode</span>
                <input
                  type="password"
                  placeholder="Optional"
                  bind:value={joinPasscode}
                  disabled={roomBusy !== null}
                />
              </label>

              {#if roomError}
                <div class="room-err">{roomError}</div>
              {/if}

              <button type="submit" class="room-cta" disabled={roomBusy !== null}>
                {roomBusy ?? "Join"}
              </button>
            </form>
          {/if}
        {/if}
      </div>
    </div>

    <!-- RIGHT COLUMN: Large Frosted Save All Panel -->
    <div class="save-sheet">
      <div class="sheet-top">
        <div class="sheet-title-wrap">
          <h1 class="sheet-title">Save All</h1>
          <span class="sheet-count">{filteredFiles.length}</span>
        </div>

        <div class="sheet-controls">
          <input
            type="text"
            class="sheet-search"
            placeholder="Search files..."
            aria-label="Search Workspace files"
            bind:value={search}
          />

          <div class="filter-pills" role="tablist" aria-label="Filter files">
            {#each [
              { id: "all", label: "All" },
              { id: "pinned", label: "Pinned" },
              { id: "note", label: ".note" },
              { id: "work", label: ".work" },
              { id: "pdf", label: ".pdf" },
            ] as tab (tab.id)}
              <button
                type="button"
                role="tab"
                aria-selected={filter === tab.id}
                class={["f-pill", filter === tab.id && "active"]}
                onclick={() => (filter = tab.id as FilterTab)}
              >
                {tab.label}
              </button>
            {/each}
          </div>

          <div class="view-toggle" role="group" aria-label="View layout">
            <button
              type="button"
              class={["vt-btn", viewMode === "grid" && "active"]}
              title="Grid view"
              aria-label="Grid view"
              onclick={() => (viewMode = "grid")}
            >
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <rect x="2.2" y="2.2" width="4.8" height="4.8" rx="1" stroke="currentColor" stroke-width="1.35" />
                <rect x="9" y="2.2" width="4.8" height="4.8" rx="1" stroke="currentColor" stroke-width="1.35" />
                <rect x="2.2" y="9" width="4.8" height="4.8" rx="1" stroke="currentColor" stroke-width="1.35" />
                <rect x="9" y="9" width="4.8" height="4.8" rx="1" stroke="currentColor" stroke-width="1.35" />
              </svg>
            </button>
            <button
              type="button"
              class={["vt-btn", viewMode === "list" && "active"]}
              title="List view"
              aria-label="List view"
              onclick={() => (viewMode = "list")}
            >
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M2.5 4.2H13.5M2.5 8H13.5M2.5 11.8H13.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
            </button>
          </div>
        </div>
      </div>

      {#if localError}
        <div class="hub-error">
          <span>{localError}</span>
          <button type="button" onclick={() => (localError = null)}>×</button>
        </div>
      {/if}

      {#if quickPickMode !== "none" || selectMode}
        <div class="mode-strip">
          {#if quickPickMode === "rename"}
            <span>Click a file below to rename it.</span>
          {:else if quickPickMode === "pin"}
            <span>Click a file below to pin or unpin it.</span>
          {:else}
            <span>Selected {selectedPaths.size} file{selectedPaths.size === 1 ? "" : "s"}</span>
          {/if}

          <div class="mode-actions">
            {#if selectMode && selectedPaths.size === 1}
              <button type="button" class="m-btn" onclick={handleQuickRename}>Rename</button>
            {/if}
            {#if selectMode && selectedPaths.size > 0}
              <button type="button" class="m-btn" onclick={() => void handleQuickPin()}>Pin</button>
              <button
                type="button"
                class={["m-btn danger", confirmBulkDelete && "armed"]}
                onclick={() => void handleBulkDelete()}
              >
                {confirmBulkDelete ? `Sure? Delete (${selectedPaths.size})` : `Delete (${selectedPaths.size})`}
              </button>
            {/if}
            <button type="button" class="m-btn" onclick={clearModes}>Done</button>
          </div>
        </div>
      {/if}

      <div class="sheet-body">
        {#if loading}
          <div class="sheet-empty">Loading saved workspace files...</div>
        {:else if groupedSections.length === 0}
          <div class="sheet-empty">
            {#if files.length === 0}
              No saved .note, .work, or .pdf files yet. Click Create Note, Create Work, or Import File on the left.
            {:else}
              No files match your filter.
            {/if}
          </div>
        {:else}
          {#each groupedSections as group (group.id)}
            <div class="file-group">
              <div class="group-label">{group.label}</div>

              <div class={[viewMode === "grid" ? "files-grid" : "files-list"]}>
                {#each group.items as file (file.path)}
                  {#if viewMode === "grid"}
                    <div
                      class={[
                        "tile-card",
                        selectedPaths.has(file.path) && "selected",
                      ]}
                      role="button"
                      tabindex="0"
                      onclick={() => handleCardClick(file)}
                      onkeydown={(e) => e.key === "Enter" && handleCardClick(file)}
                      oncontextmenu={(e) => {
                        e.preventDefault();
                        openMenuFor(file, e.clientX, e.clientY);
                      }}
                    >
                      <div class="tile-top">
                        {#if selectMode}
                          <span
                            class={["sel-check", selectedPaths.has(file.path) && "checked"]}
                            aria-hidden="true"
                          >
                            {selectedPaths.has(file.path) ? "✓" : ""}
                          </span>
                        {:else if file.pinned}
                          <span class="pin-mark" title="Pinned" aria-label="Pinned">
                            <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
                              <path d="M5 2.4H9L8.4 6.2L10.4 7.8V8.8H7.5V12L6.5 12V8.8H3.6V7.8L5.6 6.2L5 2.4Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" />
                            </svg>
                          </span>
                        {:else}
                          <span></span>
                        {/if}

                        <button
                          type="button"
                          class="card-dots"
                          title="File options"
                          aria-label={`Options for ${file.title}`}
                          onclick={(e) => {
                            e.stopPropagation();
                            const r = e.currentTarget.getBoundingClientRect();
                            openMenuFor(file, r.left - 120, r.bottom + 4);
                          }}
                        >
                          •••
                        </button>
                      </div>

                      {@render fileOutlineIcon(file.kind, true)}

                      <div class="tile-name" title={`${file.title}.${file.kind}`}>
                        {file.title}.{file.kind}
                      </div>
                      <div class="tile-sub">
                        {formatShortDate(file.modified_ms)}{file.size_bytes
                          ? ` · ${formatFileSize(file.size_bytes)}`
                          : ""}
                      </div>
                    </div>
                  {:else}
                    <div
                      class={[
                        "list-card",
                        selectedPaths.has(file.path) && "selected",
                      ]}
                      role="button"
                      tabindex="0"
                      onclick={() => handleCardClick(file)}
                      onkeydown={(e) => e.key === "Enter" && handleCardClick(file)}
                      oncontextmenu={(e) => {
                        e.preventDefault();
                        openMenuFor(file, e.clientX, e.clientY);
                      }}
                    >
                      {#if selectMode}
                        <span
                          class={["sel-check", selectedPaths.has(file.path) && "checked"]}
                          aria-hidden="true"
                        >
                          {selectedPaths.has(file.path) ? "✓" : ""}
                        </span>
                      {/if}

                      {@render fileOutlineIcon(file.kind, false)}

                      <div class="card-info">
                        <div class="card-title-row">
                          <span class="card-title" title={file.title}>{file.title}.{file.kind}</span>
                          {#if file.pinned}
                            <span class="pin-mark" title="Pinned" aria-label="Pinned">
                              <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
                                <path d="M5 2.4H9L8.4 6.2L10.4 7.8V8.8H7.5V12L6.5 12V8.8H3.6V7.8L5.6 6.2L5 2.4Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" />
                              </svg>
                            </span>
                          {/if}
                        </div>
                        <div class="card-meta">
                          {formatShortDate(file.modified_ms)} · {formatFileSize(file.size_bytes)}
                        </div>
                      </div>

                      <button
                        type="button"
                        class="card-dots"
                        title="File options"
                        aria-label={`Options for ${file.title}`}
                        onclick={(e) => {
                          e.stopPropagation();
                          const r = e.currentTarget.getBoundingClientRect();
                          openMenuFor(file, r.left - 120, r.bottom + 4);
                        }}
                      >
                        •••
                      </button>
                    </div>
                  {/if}
                {/each}
              </div>
            </div>
          {/each}
        {/if}
      </div>
    </div>
  </div>

  <!-- Context / Options Menu -->
  {#if menuTarget && menuFile}
    <div
      class="ctx-menu"
      style={`left:${menuTarget.x}px;top:${menuTarget.y}px`}
      role="menu"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
      onkeydown={(e) => e.key === "Escape" && (menuTarget = null)}
    >
      <button
        type="button"
        role="menuitem"
        onclick={() => {
          const f = menuFile;
          menuTarget = null;
          void shell.openWorkspaceFile(f.path, f.kind);
        }}
      >
        Open
      </button>
      <button
        type="button"
        role="menuitem"
        onclick={() => void handleTogglePin(menuFile)}
      >
        {menuFile.pinned ? "Unpin" : "Pin"}
      </button>
      <button type="button" role="menuitem" onclick={() => startRename(menuFile)}>
        Rename
      </button>
      <button
        type="button"
        role="menuitem"
        onclick={() => {
          const f = menuFile;
          menuTarget = null;
          void revealFileInFolder(f.path);
        }}
      >
        Show in Folder
      </button>
      <div class="ctx-sep"></div>
      <button
        type="button"
        role="menuitem"
        class="ctx-danger"
        onclick={() => {
          const f = menuFile;
          menuTarget = null;
          deleteConfirmTarget = f;
        }}
      >
        Delete
      </button>
    </div>
  {/if}

  <!-- Rename Modal -->
  {#if renameTarget}
    <div
      class="modal-backdrop"
      role="presentation"
      onclick={() => (renameTarget = null)}
    >
      <div
        class="modal-box"
        role="dialog"
        aria-label="Rename workspace file"
        tabindex="-1"
        onclick={(e) => e.stopPropagation()}
        onkeydown={(e) => e.key === "Escape" && (renameTarget = null)}
      >
        <form class="modal-form" onsubmit={submitRename}>
          <h3>Rename .{renameTarget.kind} file</h3>
          <input
            type="text"
            class="modal-input"
            bind:this={renameInputEl}
            bind:value={renameDraft}
            placeholder="New file name"
          />
          <div class="modal-actions">
            <button type="button" onclick={() => (renameTarget = null)}>Cancel</button>
            <button type="submit" class="modal-primary">Rename</button>
          </div>
        </form>
      </div>
    </div>
  {/if}

  <!-- Delete Confirm Modal -->
  {#if deleteConfirmTarget}
    <div
      class="modal-backdrop"
      role="presentation"
      onclick={() => (deleteConfirmTarget = null)}
    >
      <div
        class="modal-box"
        role="dialog"
        aria-label="Confirm file deletion"
        tabindex="-1"
        onclick={(e) => e.stopPropagation()}
        onkeydown={(e) => e.key === "Escape" && (deleteConfirmTarget = null)}
      >
        <h3>Delete "{deleteConfirmTarget.title}.{deleteConfirmTarget.kind}"?</h3>
        <p class="modal-text">This permanently deletes the file from disk.</p>
        <div class="modal-actions">
          <button type="button" onclick={() => (deleteConfirmTarget = null)}>Cancel</button>
          <button type="button" class="modal-danger" onclick={() => void confirmDeleteSingle()}>
            Delete
          </button>
        </div>
      </div>
    </div>
  {/if}
</section>

<style>
  .hub-root {
    position: relative;
    width: 100%;
    height: 100%;
    background-size: cover;
    background-position: center 44%;
    overflow: hidden;
  }

  .hub-scrim {
    position: absolute;
    inset: 0;
    background: linear-gradient(
      180deg,
      rgba(16, 20, 28, 0.34) 0%,
      rgba(16, 20, 28, 0.22) 45%,
      rgba(14, 16, 22, 0.5) 100%
    );
    pointer-events: none;
  }

  .hub-split {
    position: relative;
    z-index: 2;
    width: 100%;
    height: 100%;
    padding: 16px 18px;
    display: flex;
    gap: 16px;
    overflow: hidden;
  }

  /* LEFT COLUMN */
  .left-col {
    width: 244px;
    flex-shrink: 0;
    height: 100%;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 12px;
    min-height: 0;
  }

  .create-cluster {
    position: relative;
    flex-shrink: 0;
  }

  .create-squares {
    display: flex;
    align-items: flex-start;
    gap: 10px;
  }

  .sq-create {
    width: 88px;
    padding: 10px 6px 8px;
    border-radius: 13px;
    background: rgba(24, 25, 30, 0.78);
    border: 1px solid rgba(255, 255, 255, 0.16);
    backdrop-filter: blur(14px);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 7px;
    transition: background 130ms ease, border-color 130ms ease, transform 120ms ease;
  }

  .sq-create:hover {
    background: rgba(34, 36, 44, 0.9);
    border-color: rgba(255, 255, 255, 0.3);
    transform: translateY(-1px);
  }

  .sq-label {
    font-size: 11px;
    font-weight: 500;
    color: #f4f4f6;
    white-space: nowrap;
  }

  .chev-wrap {
    position: relative;
    padding-top: 20px;
  }

  .chev-btn {
    width: 28px;
    height: 28px;
    padding: 0;
    border-radius: 8px;
    background: rgba(24, 25, 30, 0.72);
    border: 1px solid rgba(255, 255, 255, 0.16);
    backdrop-filter: blur(10px);
    color: #f4f4f6;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .chev-btn svg {
    width: 15px;
    height: 15px;
    transition: transform 140ms ease;
  }

  .chev-btn.open svg {
    transform: rotate(90deg);
  }

  .chev-btn:hover {
    background: rgba(38, 40, 48, 0.92);
    border-color: rgba(255, 255, 255, 0.3);
  }

  .qa-popover {
    position: absolute;
    top: 52px;
    left: 0;
    z-index: 45;
    width: 140px;
    padding: 7px;
    border-radius: 13px;
    background: rgba(28, 29, 35, 0.96);
    border: 1px solid rgba(255, 255, 255, 0.16);
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.5);
    backdrop-filter: blur(16px);
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .qa-pill {
    width: 100%;
    padding: 5px 10px;
    border-radius: 999px;
    background: #27282e;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #f4f4f6;
    font-size: 11.5px;
    text-align: center;
  }

  .qa-pill:hover {
    background: #353740;
    border-color: rgba(255, 255, 255, 0.24);
  }

  .qa-pill.danger {
    color: #fca5a5;
  }

  .qa-pill.danger:hover {
    background: rgba(220, 38, 38, 0.24);
    border-color: rgba(248, 113, 113, 0.4);
  }

  .qa-sep {
    height: 1px;
    background: rgba(255, 255, 255, 0.08);
    margin: 1px 4px;
  }

  /* Dark charcoal-grey #27282d file icon tile + crisp white outline SVG */
  .file-icon-box {
    width: 36px;
    height: 36px;
    border-radius: 9px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.14);
    color: #ffffff;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .file-icon-box svg {
    width: 19px;
    height: 19px;
  }

  .file-icon-box.large {
    width: 48px;
    height: 48px;
    border-radius: 12px;
  }

  .file-icon-box.large svg {
    width: 24px;
    height: 24px;
  }

  /* BOTTOM-LEFT: EMBEDDED HOST / JOIN ROOM CARD */
  .room-card {
    padding: 12px;
    border-radius: 14px;
    background: rgba(24, 25, 30, 0.86);
    border: 1px solid rgba(255, 255, 255, 0.15);
    backdrop-filter: blur(18px);
    box-shadow: 0 12px 30px rgba(0, 0, 0, 0.34);
    display: flex;
    flex-direction: column;
    gap: 9px;
    overflow-y: auto;
    max-height: calc(100% - 116px);
  }

  .room-seg {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }

  .seg-btn {
    padding: 5px 8px;
    border-radius: 7px;
    background: #23242a;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #a1a1aa;
    font-size: 12px;
    font-weight: 500;
  }

  .seg-btn:hover {
    background: #2e3038;
    color: #f4f4f6;
  }

  .seg-btn.active {
    background: #ffffff;
    border-color: #ffffff;
    color: #16171b;
    font-weight: 600;
  }

  .room-form {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .room-heading {
    font-size: 13.5px;
    font-weight: 600;
    color: #ffffff;
    text-align: center;
    margin-bottom: 1px;
  }

  .rf-field {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .rf-field span {
    font-size: 11px;
    color: #a1a1aa;
  }

  .rf-field input,
  .rf-field select {
    width: 100%;
    padding: 5px 8px;
    border-radius: 7px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #f4f4f6;
    font-size: 12px;
  }

  .rf-field input:focus,
  .rf-field select:focus {
    border-color: rgba(255, 255, 255, 0.34);
  }

  .doc-kind-row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
    margin-top: 1px;
  }

  .dk-btn {
    padding: 5px 6px;
    border-radius: 7px;
    background: #23242a;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #d4d4d8;
    font-size: 11.5px;
  }

  .dk-btn.active {
    background: #363842;
    border-color: rgba(255, 255, 255, 0.34);
    color: #ffffff;
    font-weight: 600;
  }

  .rf-hint {
    font-size: 10.5px;
    color: #9ca3af;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .room-err {
    font-size: 11px;
    color: #fca5a5;
    background: rgba(64, 24, 28, 0.72);
    border: 1px solid rgba(248, 113, 113, 0.3);
    border-radius: 6px;
    padding: 4px 7px;
  }

  .room-cta {
    margin-top: 2px;
    width: 100%;
    padding: 7px 10px;
    border-radius: 8px;
    background: #ffffff;
    border: 1px solid #ffffff;
    color: #16171b;
    font-size: 13px;
    font-weight: 600;
  }

  .room-cta:hover:not(:disabled) {
    background: #e4e4e7;
    border-color: #e4e4e7;
  }

  .room-cta:disabled {
    opacity: 0.55;
    cursor: not-allowed;
  }

  .room-live {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .room-live-head {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12.5px;
    color: #ffffff;
  }

  .live-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #22c55e;
  }

  .room-live-title {
    font-size: 13px;
    font-weight: 600;
    color: #f4f4f6;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .room-live-meta {
    font-size: 11.5px;
    color: #a1a1aa;
  }

  .room-live-actions {
    display: flex;
    flex-direction: column;
    gap: 5px;
    margin-top: 2px;
  }

  .room-btn {
    width: 100%;
    padding: 6px 8px;
    border-radius: 7px;
    background: #27282e;
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #f4f4f6;
    font-size: 12px;
  }

  .room-btn.primary {
    background: #ffffff;
    border-color: #ffffff;
    color: #16171b;
    font-weight: 600;
  }

  .room-btn.danger {
    color: #fca5a5;
  }

  /* RIGHT COLUMN: SAVE ALL SHEET */
  .save-sheet {
    flex: 1;
    min-width: 0;
    min-height: 0;
    border-radius: 14px;
    background: rgba(24, 25, 30, 0.86);
    border: 1px solid rgba(255, 255, 255, 0.14);
    backdrop-filter: blur(18px);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .sheet-top {
    padding: 12px 16px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px;
    flex-shrink: 0;
  }

  .sheet-title-wrap {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .sheet-title {
    margin: 0;
    font-size: 17px;
    font-weight: 600;
    color: #ffffff;
    letter-spacing: 0.01em;
  }

  .sheet-count {
    font-size: 11px;
    font-family: var(--font-mono);
    padding: 1px 7px;
    border-radius: 999px;
    background: #27282d;
    color: #d4d4d8;
  }

  .sheet-controls {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .sheet-search {
    width: 170px;
    height: 30px;
    padding: 0 10px;
    border-radius: 8px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #f4f4f6;
    font-size: 12.5px;
  }

  .filter-pills {
    display: flex;
    align-items: center;
    gap: 3px;
    padding: 2px;
    border-radius: 8px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.08);
  }

  .f-pill {
    padding: 3px 9px;
    border-radius: 6px;
    border: none;
    background: transparent;
    color: #a1a1aa;
    font-size: 11.5px;
    font-weight: 500;
  }

  .f-pill:hover {
    background: rgba(255, 255, 255, 0.06);
    color: #f4f4f6;
  }

  .f-pill.active {
    background: #2f313a;
    color: #ffffff;
  }

  .view-toggle {
    display: inline-flex;
    padding: 2px;
    border-radius: 8px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.08);
  }

  .vt-btn {
    width: 26px;
    height: 24px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: #a1a1aa;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .vt-btn svg {
    width: 14px;
    height: 14px;
  }

  .vt-btn.active {
    background: #2f313a;
    color: #ffffff;
  }

  .hub-error {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 6px 14px;
    background: rgba(64, 24, 28, 0.9);
    border-bottom: 1px solid rgba(248, 113, 113, 0.35);
    color: #fca5a5;
    font-size: 12px;
    flex-shrink: 0;
  }

  .hub-error button {
    border: none;
    background: transparent;
    color: #fca5a5;
    padding: 0 4px;
  }

  .mode-strip {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 7px 14px;
    background: #23252c;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    font-size: 12px;
    color: #e4e4e7;
    flex-shrink: 0;
  }

  .mode-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .m-btn {
    padding: 3px 9px;
    border-radius: 6px;
    background: #2d3039;
    border: 1px solid rgba(255, 255, 255, 0.14);
    color: #f4f4f6;
    font-size: 11.5px;
  }

  .m-btn.danger {
    color: #fca5a5;
  }

  .m-btn.danger.armed {
    background: #dc2626;
    border-color: #ef4444;
    color: #ffffff;
    font-weight: 600;
  }

  .sheet-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 14px 16px 18px;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .sheet-empty {
    padding: 40px 20px;
    text-align: center;
    font-size: 13px;
    color: #9ca3af;
  }

  .file-group {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .group-label {
    font-size: 11.5px;
    font-weight: 600;
    letter-spacing: 0.03em;
    color: #a1a1aa;
  }

  .files-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(126px, 1fr));
    gap: 12px;
  }

  .files-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .tile-card {
    padding: 8px 10px 10px;
    border-radius: 12px;
    background: rgba(34, 35, 42, 0.85);
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    cursor: pointer;
    user-select: none;
    transition: background 120ms ease, border-color 120ms ease;
  }

  .tile-card:hover {
    background: rgba(44, 46, 55, 0.94);
    border-color: rgba(255, 255, 255, 0.2);
  }

  .tile-card.selected,
  .list-card.selected {
    background: rgba(49, 52, 64, 0.96);
    border-color: rgba(255, 255, 255, 0.48);
  }

  .tile-top {
    width: 100%;
    height: 18px;
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .tile-name {
    width: 100%;
    font-size: 12px;
    font-weight: 500;
    color: #f4f4f6;
    text-align: center;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tile-sub {
    font-size: 10.5px;
    color: #9ca3af;
    text-align: center;
  }

  .list-card {
    padding: 8px 12px;
    border-radius: 10px;
    background: #222329;
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    align-items: center;
    gap: 11px;
    cursor: pointer;
    user-select: none;
  }

  .list-card:hover {
    background: #2b2d35;
    border-color: rgba(255, 255, 255, 0.18);
  }

  .sel-check {
    width: 16px;
    height: 16px;
    border-radius: 4px;
    border: 1px solid rgba(255, 255, 255, 0.32);
    background: #1a1b20;
    color: #16171b;
    font-size: 10px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .sel-check.checked {
    background: #ffffff;
    border-color: #ffffff;
  }

  .card-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .card-title-row {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .card-title {
    font-size: 13px;
    font-weight: 500;
    color: #f4f4f6;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pin-mark {
    width: 13px;
    height: 13px;
    color: #d4d4d8;
    display: inline-flex;
    flex-shrink: 0;
  }

  .card-meta {
    font-size: 11px;
    color: #9ca3af;
  }

  .card-dots {
    width: 24px;
    height: 20px;
    padding: 0;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: #9ca3af;
    font-size: 10.5px;
    opacity: 0.55;
    flex-shrink: 0;
  }

  .tile-card:hover .card-dots,
  .list-card:hover .card-dots {
    opacity: 1;
  }

  .card-dots:hover {
    background: rgba(255, 255, 255, 0.12);
    color: #ffffff;
  }

  .ctx-menu {
    position: fixed;
    z-index: 60;
    width: 164px;
    padding: 5px;
    border-radius: 10px;
    background: #1e1f24;
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.52);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .ctx-menu button {
    width: 100%;
    padding: 7px 10px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: #e4e4e7;
    font-size: 12.5px;
    text-align: left;
  }

  .ctx-menu button:hover {
    background: rgba(255, 255, 255, 0.09);
    color: #ffffff;
  }

  .ctx-sep {
    height: 1px;
    background: rgba(255, 255, 255, 0.08);
    margin: 3px 0;
  }

  .ctx-menu button.ctx-danger {
    color: #fca5a5;
  }

  .ctx-menu button.ctx-danger:hover {
    background: rgba(220, 38, 38, 0.22);
    color: #fecaca;
  }

  .modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 70;
    background: rgba(0, 0, 0, 0.55);
    backdrop-filter: blur(4px);
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .modal-box {
    width: min(360px, calc(100% - 32px));
    padding: 16px;
    border-radius: 12px;
    background: #1e1f24;
    border: 1px solid rgba(255, 255, 255, 0.16);
    box-shadow: 0 18px 44px rgba(0, 0, 0, 0.56);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .modal-form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .modal-box h3 {
    margin: 0;
    font-size: 14.5px;
    color: #ffffff;
  }

  .modal-text {
    margin: 0;
    font-size: 12.5px;
    color: #a1a1aa;
  }

  .modal-input {
    width: 100%;
    padding: 8px 10px;
    border-radius: 8px;
    background: #141519;
    border: 1px solid rgba(255, 255, 255, 0.18);
    color: #ffffff;
    font-size: 13px;
  }

  .modal-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  .modal-primary {
    background: #ffffff;
    border-color: #ffffff;
    color: #16171b;
    font-weight: 600;
  }

  .modal-danger {
    background: #dc2626;
    border-color: #ef4444;
    color: #ffffff;
    font-weight: 600;
  }
</style>
