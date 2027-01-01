<script lang="ts">
  import {
    p2pHostRoom,
    p2pJoinRoom,
    p2pKickPeer,
    p2pLeaveRoom,
    p2pRespondJoinRequest,
    p2pSendChat,
    p2pSetApprovalMode,
    p2pSetLocalMute,
    p2pSetPeerMuted,
    p2pSetPeerRole,
    p2pSetRoomLocked,
  } from "../lib/api";
  import type {
    JoinApprovalMode,
    P2pRoomSnapshot,
    PermissionTier,
    RoomDocKind,
  } from "../lib/types";

  const NAME_STORAGE_KEY = "meitnerium_p2p_display_name";

  function loadInitialName(): string {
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
      const trimmed = name.trim().slice(0, 40);
      if (trimmed) localStorage.setItem(NAME_STORAGE_KEY, trimmed);
    } catch {
      // ignore storage errors
    }
  }

  function roleLabel(role: PermissionTier | null): string {
    switch (role) {
      case "host":
        return "Host";
      case "co_editor":
        return "Co-Editor";
      case "view_only":
        return "Read-Only";
      default:
        return "Guest";
    }
  }

  function roleHint(role: PermissionTier): string {
    return role === "view_only"
      ? "Read-only live view + Room Chat"
      : "Full collaborative editing (cannot lock/mute/kick)";
  }

  function formatTime(ms: number): string {
    if (!ms) return "";
    const d = new Date(ms);
    const hh = String(d.getHours()).padStart(2, "0");
    const mm = String(d.getMinutes()).padStart(2, "0");
    return `${hh}:${mm}`;
  }

  let {
    docKind,
    room,
    hasUnsavedChanges = false,
    onClose,
    onNotice,
  }: {
    docKind: RoomDocKind;
    room: P2pRoomSnapshot;
    hasUnsavedChanges?: boolean;
    onClose: () => void;
    onNotice?: (msg: string) => void;
  } = $props();

  let setupTab = $state<"host" | "join">("host");
  let displayName = $state(loadInitialName());
  let defaultRole = $state<PermissionTier>("co_editor");
  let approvalMode = $state<JoinApprovalMode>("open");
  let hostPasscode = $state("");
  let ticketInput = $state("");
  let joinPasscode = $state("");
  let chatDraft = $state("");
  let busyLabel = $state<string | null>(null);
  let errorMsg = $state<string | null>(null);
  let copiedTicket = $state(false);
  let confirmKickPeerId = $state<string | null>(null);
  let chatFeedEl = $state<HTMLDivElement | undefined>(undefined);

  const isHost = $derived(room.active && room.my_role === "host");

  $effect(() => {
    const count = room.chat_messages.length;
    if (count > 0 && chatFeedEl) {
      chatFeedEl.scrollTop = chatFeedEl.scrollHeight;
    }
  });

  async function runBusy(label: string, fn: () => Promise<void>) {
    if (busyLabel) return;
    errorMsg = null;
    busyLabel = label;
    try {
      await fn();
    } catch (err) {
      errorMsg = String(err);
    } finally {
      busyLabel = null;
    }
  }

  async function handleHost() {
    const name = displayName.trim() || "Host";
    saveDisplayName(name);
    await runBusy("Starting iroh P2P room...", async () => {
      await p2pHostRoom(docKind, name, hostPasscode.trim() || null, defaultRole, approvalMode);
      hostPasscode = "";
      onNotice?.("Note Friend room live");
    });
  }

  async function handleJoin() {
    const ticket = ticketInput.trim();
    if (!ticket) {
      errorMsg = "Paste a Room Ticket (mtroom1:...) first.";
      return;
    }
    if (
      hasUnsavedChanges &&
      !window.confirm(
        "You have unsaved changes in your local Workspace. Joining a room will replace the shared document and discard unsaved local edits. Continue?",
      )
    ) {
      return;
    }
    const name = displayName.trim() || "Guest";
    saveDisplayName(name);
    await runBusy("Connecting / waiting for host...", async () => {
      await p2pJoinRoom(ticket, name, joinPasscode.trim() || null);
      ticketInput = "";
      joinPasscode = "";
      onNotice?.("Joined Note Friend room");
    });
  }

  async function handleLeave() {
    confirmKickPeerId = null;
    await runBusy("Closing room...", async () => {
      await p2pLeaveRoom();
      onNotice?.("Left Note Friend room");
    });
  }

  async function handleCopyTicket() {
    if (!room.ticket) return;
    try {
      await navigator.clipboard.writeText(room.ticket);
      copiedTicket = true;
      setTimeout(() => {
        copiedTicket = false;
      }, 1800);
    } catch {
      errorMsg = "Clipboard unavailable — select and copy the ticket manually.";
    }
  }

  async function handleToggleLock() {
    errorMsg = null;
    try {
      await p2pSetRoomLocked(!room.room_locked);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleApprovalModeChange(mode: JoinApprovalMode) {
    errorMsg = null;
    try {
      await p2pSetApprovalMode(mode);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleRespondJoin(peerId: string, approve: boolean) {
    errorMsg = null;
    try {
      await p2pRespondJoinRequest(peerId, approve);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleRoleChange(peerId: string, role: PermissionTier) {
    errorMsg = null;
    try {
      await p2pSetPeerRole(peerId, role);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleToggleMute(peerId: string, currentlyMuted: boolean) {
    errorMsg = null;
    try {
      await p2pSetPeerMuted(peerId, !currentlyMuted);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleKick(peerId: string) {
    if (confirmKickPeerId !== peerId) {
      confirmKickPeerId = peerId;
      return;
    }
    confirmKickPeerId = null;
    errorMsg = null;
    try {
      await p2pKickPeer(peerId, "Removed by host.");
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleToggleLocalMute() {
    errorMsg = null;
    try {
      await p2pSetLocalMute(!room.local_muted);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleSendChat(e: SubmitEvent) {
    e.preventDefault();
    const text = chatDraft.trim();
    if (!text || room.am_muted) return;
    chatDraft = "";
    errorMsg = null;
    try {
      await p2pSendChat(text);
    } catch (err) {
      errorMsg = String(err);
    }
  }
</script>

<aside class="nf-drawer" aria-label="Note Friend P2P Collaboration">
  <div class="nf-head">
    <div class="nf-title-row">
      {#if room.active}
        <span class="nf-live-dot" aria-hidden="true"></span>
      {/if}
      <strong>Note Friend</strong>
      {#if room.active}
        <span class="nf-badge">{roleLabel(room.my_role)}</span>
      {:else}
        <span class="nf-sub">P2P · iroh</span>
      {/if}
    </div>
    <button type="button" class="nf-close-btn" onclick={onClose} title="Close drawer" aria-label="Close Note Friend">
      <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
        <path d="M3.2 3.2L10.8 10.8M10.8 3.2L3.2 10.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
      </svg>
    </button>
  </div>

  {#if errorMsg}
    <div class="nf-alert err">
      <span>{errorMsg}</span>
      <button class="ghost" onclick={() => (errorMsg = null)}>x</button>
    </div>
  {/if}

  {#if room.last_notice}
    <div class="nf-alert info">
      <span>{room.last_notice}</span>
    </div>
  {/if}

  {#if !room.active}
    <div class="nf-setup">
      <label class="nf-field">
        <span>Display Name</span>
        <input
          type="text"
          maxlength="40"
          placeholder="Your name"
          bind:value={displayName}
          disabled={busyLabel !== null}
        />
      </label>

      <div class="nf-tabs">
        <button
          class={[setupTab === "host" && "primary"]}
          onclick={() => (setupTab = "host")}
          disabled={busyLabel !== null}
        >
          Host .{docKind}
        </button>
        <button
          class={[setupTab === "join" && "primary"]}
          onclick={() => (setupTab = "join")}
          disabled={busyLabel !== null}
        >
          Join Room
        </button>
      </div>

      {#if setupTab === "host"}
        <div class="nf-panel">
          <div class="nf-meta">
            Share the active <code>.{docKind}</code> document directly via P2P Star Topology (Host-Authoritative CRDT).
          </div>

          <label class="nf-field">
            <span>Default Joiner Tier</span>
            <select bind:value={defaultRole} disabled={busyLabel !== null}>
              <option value="view_only">Read-Only (View Only)</option>
              <option value="co_editor">Co-Editor</option>
            </select>
            <small>{roleHint(defaultRole)}</small>
          </label>

          <label class="nf-field">
            <span>Room Entry Policy</span>
            <select bind:value={approvalMode} disabled={busyLabel !== null}>
              <option value="open">Open (Anyone with Ticket)</option>
              <option value="require_approval">Require Host Approval</option>
            </select>
            <small>
              {approvalMode === "require_approval"
                ? "Peers wait until you click Approve."
                : "Peers enter immediately after ticket/passcode verification."}
            </small>
          </label>

          <label class="nf-field">
            <span>Room Passcode (Optional PBKDF2 + HMAC)</span>
            <input
              type="password"
              placeholder="Leave blank for ticket-only access"
              bind:value={hostPasscode}
              disabled={busyLabel !== null}
            />
          </label>

          <button class="primary nf-cta" onclick={handleHost} disabled={busyLabel !== null}>
            {busyLabel ?? `Start Hosting .${docKind}`}
          </button>
        </div>
      {:else}
        <div class="nf-panel">
          <label class="nf-field">
            <span>Room Ticket</span>
            <textarea
              rows="3"
              placeholder="Paste mtroom1:..."
              bind:value={ticketInput}
              disabled={busyLabel !== null}
            ></textarea>
          </label>

          <label class="nf-field">
            <span>Passcode (if required)</span>
            <input
              type="password"
              placeholder="Room passcode"
              bind:value={joinPasscode}
              disabled={busyLabel !== null}
            />
          </label>

          <button class="primary nf-cta" onclick={handleJoin} disabled={busyLabel !== null}>
            {busyLabel ?? "Join Room"}
          </button>
        </div>
      {/if}
    </div>
  {:else}
    <div class="nf-active">
      <div class="nf-room-card">
        <div class="nf-room-top">
          <div class="nf-room-name" title={room.room_title}>
            <span class="nf-doc-pill">.{room.doc_kind ?? docKind}</span>
            <span>{room.room_title || "Untitled Room"}</span>
          </div>
          <button
            class="nf-leave-btn"
            onclick={handleLeave}
            disabled={busyLabel !== null}
            title={isHost ? "Close room and disconnect all peers" : "Disconnect from room"}
          >
            {isHost ? "Close" : "Leave"}
          </button>
        </div>

        {#if room.doc_kind && room.doc_kind !== docKind}
          <div class="nf-mismatch">
            Active room syncs <code>.{room.doc_kind}</code> — switch tab to edit/view live.
          </div>
        {/if}

        <div class="nf-ticket-row">
          <input class="nf-ticket-box" type="text" readonly value={room.ticket} aria-label="Room ticket" />
          <button class="primary" onclick={handleCopyTicket}>
            {copiedTicket ? "Copied" : "Copy"}
          </button>
        </div>

        {#if isHost}
          <div class="nf-host-bar">
            <button
              class={[room.room_locked && "primary"]}
              onclick={handleToggleLock}
              title={room.room_locked ? "Unlock room to accept new joiners" : "Lock room to block all new joiners"}
            >
              {room.room_locked ? "Locked" : "Lock Room"}
            </button>
            <select
              aria-label="Entry policy"
              value={room.approval_mode}
              onchange={(e) =>
                handleApprovalModeChange(
                  (e.currentTarget as HTMLSelectElement).value as JoinApprovalMode,
                )}
            >
              <option value="open">Entry: Open</option>
              <option value="require_approval">Entry: Approval</option>
            </select>
          </div>
        {/if}
      </div>

      {#if isHost && room.pending_joins.length > 0}
        <div class="nf-section nf-pending-sec">
          <div class="nf-section-head">
            <span>Waiting Approval ({room.pending_joins.length})</span>
          </div>
          <div class="nf-peers">
            {#each room.pending_joins as req (req.peer_id)}
              <div class="nf-pending-row">
                <span class="nf-peer-name">{req.display_name}</span>
                <div class="nf-pending-btns">
                  <button class="primary" onclick={() => handleRespondJoin(req.peer_id, true)}>
                    Approve
                  </button>
                  <button onclick={() => handleRespondJoin(req.peer_id, false)}>Deny</button>
                </div>
              </div>
            {/each}
          </div>
        </div>
      {/if}

      <div class="nf-section">
        <div class="nf-section-head">
          <span>Peers ({room.peers.length})</span>
          {#if room.my_role === "view_only"}
            <span class="nf-muted-tag">Read-Only</span>
          {:else if room.my_role === "co_editor"}
            <span class="nf-muted-tag">Co-Editor</span>
          {/if}
        </div>
        <div class="nf-peers">
          {#each room.peers as peer (peer.peer_id)}
            <div class="nf-peer-row">
              <div class="nf-peer-info">
                <span class="nf-peer-name">
                  {peer.display_name}{#if peer.peer_id === room.my_peer_id} <em class="nf-you">(you)</em>{/if}
                </span>
                {#if !isHost || peer.role === "host"}
                  <span class="nf-role-chip">{roleLabel(peer.role)}</span>
                {/if}
                {#if peer.muted}
                  <span class="nf-mute-chip">muted</span>
                {/if}
              </div>

              {#if isHost && peer.role !== "host"}
                <div class="nf-peer-controls">
                  <select
                    aria-label={`Role for ${peer.display_name}`}
                    value={peer.role}
                    onchange={(e) =>
                      handleRoleChange(
                        peer.peer_id,
                        (e.currentTarget as HTMLSelectElement).value as PermissionTier,
                      )}
                  >
                    <option value="view_only">Read-Only</option>
                    <option value="co_editor">Co-Editor</option>
                  </select>
                  <button
                    class={[peer.muted && "primary"]}
                    onclick={() => handleToggleMute(peer.peer_id, peer.muted)}
                    title={peer.muted ? "Unmute in Room Chat" : "Mute in Room Chat"}
                  >
                    {peer.muted ? "Unmute" : "Mute"}
                  </button>
                  <button
                    class={[confirmKickPeerId === peer.peer_id && "primary"]}
                    onclick={() => handleKick(peer.peer_id)}
                    onblur={() => {
                      if (confirmKickPeerId === peer.peer_id) confirmKickPeerId = null;
                    }}
                    title="Kick & ban device from room"
                  >
                    {confirmKickPeerId === peer.peer_id ? "Sure?" : "Kick"}
                  </button>
                </div>
              {/if}
            </div>
          {/each}
        </div>
      </div>

      <div class="nf-chat">
        <div class="nf-section-head">
          <span>Room Chat (gossip)</span>
          <button
            class={["ghost nf-mini-btn", room.local_muted && "active"]}
            onclick={handleToggleLocalMute}
            title="Hide incoming chat locally"
          >
            {room.local_muted ? "Chat Hidden" : "Mute Local"}
          </button>
        </div>

        <div class="nf-chat-feed" bind:this={chatFeedEl}>
          {#if room.chat_messages.length === 0}
            <div class="nf-chat-empty">
              Ephemeral P2P chat (RAM-only, max 200 messages, signed over iroh-gossip).
            </div>
          {:else}
            {#each room.chat_messages as msg (msg.id)}
              <div class={["nf-msg", msg.is_system && "sys", msg.sender_id === room.my_peer_id && "mine"]}>
                {#if !msg.is_system}
                  <div class="nf-msg-head">
                    <strong>{msg.sender_name}</strong>
                    <span>{formatTime(msg.timestamp_ms)}</span>
                  </div>
                {/if}
                <div class="nf-msg-text">{msg.text}</div>
              </div>
            {/each}
          {/if}
        </div>

        <form class="nf-chat-form" onsubmit={handleSendChat}>
          <input
            type="text"
            maxlength="500"
            placeholder={room.am_muted ? "Muted by host" : "Message room (Enter to send)..."}
            bind:value={chatDraft}
            disabled={room.am_muted}
          />
          <button class="primary" type="submit" disabled={room.am_muted || !chatDraft.trim()}>
            Send
          </button>
        </form>
      </div>
    </div>
  {/if}
</aside>

<style>
  .nf-drawer {
    width: 304px;
    flex-shrink: 0;
    border-left: 1px solid rgba(255, 255, 255, 0.1);
    background: rgba(28, 29, 34, 0.96);
    backdrop-filter: blur(18px);
    display: flex;
    flex-direction: column;
    min-height: 0;
    color: #f4f4f6;
    font-size: 12px;
  }

  .nf-head {
    height: 44px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 12px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    flex-shrink: 0;
  }

  .nf-title-row {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 13px;
  }

  .nf-live-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #22c55e;
    flex-shrink: 0;
  }

  .nf-sub {
    font-size: 10.5px;
    font-family: var(--font-mono);
    color: #9ca3af;
    padding: 1px 6px;
    border-radius: 5px;
    background: #25262b;
    border: 1px solid rgba(255, 255, 255, 0.08);
  }

  .nf-badge {
    font-size: 10px;
    padding: 1px 6px;
    border-radius: 5px;
    background: rgba(31, 157, 85, 0.2);
    border: 1px solid rgba(34, 197, 94, 0.4);
    color: #86efac;
    font-family: var(--font-mono);
  }

  .nf-close-btn {
    width: 26px;
    height: 26px;
    padding: 0;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: #a1a1aa;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .nf-close-btn svg {
    width: 13px;
    height: 13px;
  }

  .nf-close-btn:hover {
    background: rgba(255, 255, 255, 0.08);
    border-color: rgba(255, 255, 255, 0.12);
    color: #ffffff;
  }

  .nf-alert {
    padding: 7px 12px;
    font-size: 11.5px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
  }

  .nf-alert.err {
    background: rgba(220, 38, 38, 0.18);
    color: #fca5a5;
  }

  .nf-alert.info {
    background: #23242a;
    color: #d4d4d8;
    font-size: 11px;
  }

  .nf-setup {
    padding: 12px;
    display: flex;
    flex-direction: column;
    gap: 11px;
    overflow-y: auto;
  }

  .nf-tabs {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 4px;
    padding: 3px;
    border-radius: 9px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.08);
  }

  .nf-tabs button {
    font-size: 11.5px;
    font-weight: 500;
    padding: 5px 8px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: #9ca3af;
  }

  .nf-tabs button:hover {
    color: #f4f4f6;
    background: rgba(255, 255, 255, 0.05);
    border-color: transparent;
  }

  .nf-tabs button.primary {
    background: #2f313a;
    border-color: rgba(255, 255, 255, 0.14);
    color: #ffffff;
  }

  .nf-panel {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .nf-meta {
    font-size: 11.5px;
    color: #9ca3af;
    line-height: 1.45;
  }

  .nf-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .nf-field span {
    font-size: 11px;
    font-weight: 500;
    color: #a1a1aa;
  }

  .nf-field small {
    font-size: 10.5px;
    color: #9ca3af;
    line-height: 1.35;
  }

  .nf-field input,
  .nf-field select,
  .nf-field textarea {
    width: 100%;
    box-sizing: border-box;
    padding: 6px 9px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.12);
    background: #1a1b20;
    color: #f4f4f6;
    font-size: 12px;
    resize: vertical;
  }

  .nf-field input:focus,
  .nf-field select:focus,
  .nf-field textarea:focus {
    outline: none;
    border-color: rgba(255, 255, 255, 0.34);
  }

  .nf-cta {
    width: 100%;
    padding: 8px 12px;
    border-radius: 8px;
    font-size: 12.5px;
    font-weight: 600;
  }

  .nf-active {
    flex: 1;
    min-height: 0;
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    overflow: hidden;
  }

  .nf-room-card {
    padding: 10px;
    border-radius: 10px;
    background: #25262b;
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    gap: 8px;
    flex-shrink: 0;
  }

  .nf-room-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .nf-room-name {
    display: flex;
    align-items: center;
    gap: 6px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .nf-doc-pill {
    font-family: var(--font-mono);
    font-size: 10px;
    padding: 1px 6px;
    border-radius: 5px;
    background: #1e1f24;
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #d4d4d8;
  }

  .nf-leave-btn {
    padding: 3px 8px;
    border-radius: 6px;
    font-size: 11px;
    background: rgba(220, 38, 38, 0.16);
    border: 1px solid rgba(248, 113, 113, 0.32);
    color: #fca5a5;
  }

  .nf-leave-btn:hover {
    background: rgba(220, 38, 38, 0.28);
    border-color: rgba(248, 113, 113, 0.55);
    color: #ffffff;
  }

  .nf-mismatch {
    font-size: 11px;
    color: #d4d4d8;
    border: 1px dashed rgba(255, 255, 255, 0.18);
    border-radius: 7px;
    padding: 5px 7px;
  }

  .nf-ticket-row {
    display: flex;
    gap: 5px;
  }

  .nf-ticket-box {
    flex: 1;
    min-width: 0;
    height: 28px;
    padding: 0 8px;
    border-radius: 7px;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: #1a1b20;
    color: #9ca3af;
    font-family: var(--font-mono);
    font-size: 10.5px;
  }

  .nf-ticket-row button {
    height: 28px;
    padding: 0 10px;
    border-radius: 7px;
    font-size: 11.5px;
    font-weight: 600;
  }

  .nf-host-bar {
    display: flex;
    gap: 6px;
    align-items: center;
  }

  .nf-host-bar button,
  .nf-host-bar select {
    height: 27px;
    padding: 0 8px;
    border-radius: 7px;
    font-size: 11px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #e4e4e7;
  }

  .nf-host-bar button:hover,
  .nf-host-bar select:hover {
    background: #33353e;
    border-color: rgba(255, 255, 255, 0.2);
  }

  .nf-host-bar button.primary {
    background: #ffffff;
    border-color: #ffffff;
    color: #18191e;
  }

  .nf-host-bar select {
    flex: 1;
    min-width: 0;
  }

  .nf-section {
    border-radius: 10px;
    background: #25262b;
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    max-height: 190px;
    overflow: hidden;
    flex-shrink: 0;
  }

  .nf-pending-sec {
    max-height: 130px;
  }

  .nf-pending-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 6px 8px;
    border-radius: 8px;
    background: #1e1f24;
    border: 1px solid rgba(255, 255, 255, 0.07);
  }

  .nf-pending-btns {
    display: flex;
    gap: 4px;
  }

  .nf-pending-btns button {
    padding: 3px 7px;
    border-radius: 6px;
    font-size: 10.5px;
  }

  .nf-section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 7px 10px;
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: #9ca3af;
    border-bottom: 1px solid rgba(255, 255, 255, 0.07);
  }

  .nf-muted-tag {
    font-size: 10px;
    font-family: var(--font-mono);
    text-transform: none;
    letter-spacing: 0;
    border-radius: 5px;
    background: #1e1f24;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #d4d4d8;
    padding: 1px 6px;
  }

  .nf-peers {
    overflow-y: auto;
    padding: 7px 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .nf-peer-row {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 6px 8px;
    border-radius: 8px;
    background: #1e1f24;
    border: 1px solid rgba(255, 255, 255, 0.07);
  }

  .nf-peer-info {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    flex-wrap: wrap;
  }

  .nf-peer-name {
    font-weight: 500;
    color: #f4f4f6;
  }

  .nf-you {
    font-style: normal;
    color: #9ca3af;
    font-size: 11px;
  }

  .nf-role-chip,
  .nf-mute-chip {
    font-size: 10px;
    font-family: var(--font-mono);
    padding: 1px 6px;
    border-radius: 5px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #d4d4d8;
  }

  .nf-peer-controls {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .nf-peer-controls select {
    flex: 1;
    min-width: 0;
    height: 24px;
    padding: 0 6px;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: #18191e;
    color: #e4e4e7;
    font-size: 10.5px;
  }

  .nf-peer-controls button {
    height: 24px;
    padding: 0 7px;
    border-radius: 6px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #e4e4e7;
    font-size: 10.5px;
  }

  .nf-peer-controls button.primary {
    background: #ffffff;
    border-color: #ffffff;
    color: #18191e;
  }

  .nf-chat {
    flex: 1;
    min-height: 0;
    border-radius: 10px;
    background: #23242a;
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .nf-mini-btn {
    padding: 2px 6px;
    border-radius: 5px;
    font-size: 10px;
    text-transform: none;
    letter-spacing: 0;
    color: #a1a1aa;
  }

  .nf-mini-btn.active {
    background: #2f313a;
    border: 1px solid rgba(255, 255, 255, 0.18);
    color: #ffffff;
  }

  .nf-chat-feed {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .nf-chat-empty {
    font-size: 11px;
    color: #9ca3af;
    line-height: 1.45;
  }

  .nf-msg {
    padding: 7px 9px;
    border-radius: 9px;
    border: 1px solid rgba(255, 255, 255, 0.07);
    background: #1b1c21;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .nf-msg.mine {
    background: #2e3039;
    border-color: rgba(255, 255, 255, 0.14);
  }

  .nf-msg.sys {
    border-style: dashed;
    background: transparent;
    color: #9ca3af;
    font-family: var(--font-mono);
    font-size: 10.5px;
  }

  .nf-msg-head {
    display: flex;
    justify-content: space-between;
    font-size: 10.5px;
    color: #9ca3af;
  }

  .nf-msg-head strong {
    color: #f4f4f6;
  }

  .nf-msg-text {
    font-size: 12px;
    line-height: 1.4;
    word-break: break-word;
    white-space: pre-wrap;
  }

  .nf-chat-form {
    padding: 8px;
    border-top: 1px solid rgba(255, 255, 255, 0.07);
    display: flex;
    gap: 5px;
  }

  .nf-chat-form input {
    flex: 1;
    min-width: 0;
    height: 30px;
    padding: 0 9px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.12);
    background: #1a1b20;
    color: #f4f4f6;
    font-size: 12px;
  }

  .nf-chat-form input:focus {
    outline: none;
    border-color: rgba(255, 255, 255, 0.32);
  }

  .nf-chat-form button {
    height: 30px;
    padding: 0 10px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 600;
  }
</style>
