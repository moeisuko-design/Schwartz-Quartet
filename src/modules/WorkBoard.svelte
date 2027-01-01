<script lang="ts">
  import { onDestroy, onMount, untrack, type Snippet } from "svelte";
  import {
    aiWorkCancel,
    aiWorkChat,
    onNoteStatus,
    onWorkAssetReady,
    onWorkDelta,
    workAddObject,
    workClearSelection,
    workCommitStroke,
    workConnectObjectIds,
    workConnectObjects,
    workDeleteConnectors,
    workDeleteObjects,
    workDeleteSelected,
    workDrainPendingBrowserNotes,
    workEraseAt,
    workExportPdf,
    workGetAsset,
    workGetState,
    workImportNote,
    workImportPhoto,
    workMarqueeSelect,
    workNewBoard,
    workOpenFile,
    workRedo,
    workResizeObject,
    workSaveFile,
    workSelectById,
    workSetGridSnap,
    workSetLayer,
    workSetTableCell,
    workSetTitle,
    workToggleChecklistItem,
    workTranslateSelection,
    workUndo,
    workUpdateObject,
  } from "../lib/api";
  import NoteFriendDrawer from "../components/NoteFriendDrawer.svelte";
  import TextContextMenu, { type TextStylePatch } from "../components/TextContextMenu.svelte";
  import { resolveTextFontCss } from "../lib/keybinds";
  import { shell } from "../lib/stores/shell.svelte";
  import type {
    AiChatMessage,
    CalendarEvent,
    EntityId,
    P2pRoomSnapshot,
    Point2D,
    Rect2D,
    StrokePoint,
    WorkDeltaPatch,
    WorkObject,
    WorkObjectKind,
    WorkStateSnapshot,
  } from "../lib/types";

  let {
    modeSwitch,
    p2pRoom,
    showFriends,
    hasUnsavedWorkspace = false,
    onDirtyChange,
    onToggleFriends,
    onCloseFriends,
    onOpenNoteFile,
  }: {
    modeSwitch?: Snippet;
    p2pRoom: P2pRoomSnapshot;
    showFriends: boolean;
    hasUnsavedWorkspace?: boolean;
    onDirtyChange?: (dirty: boolean) => void;
    onToggleFriends: () => void;
    onCloseFriends: () => void;
    onOpenNoteFile: (path: string) => void;
  } = $props();

  const isWorkReadOnly = $derived(
    p2pRoom.active && p2pRoom.doc_kind === "work" && p2pRoom.my_role === "view_only",
  );
  const aiAgentEnabled = $derived(
    shell.settings.developer_tools_enabled && shell.settings.ai_agent_enabled,
  );

  $effect(() => {
    if (!aiAgentEnabled && showAi) {
      showAi = false;
      if (aiBusy) {
        void cancelAiRequest();
      }
    }
  });

  const DRAG_THRESHOLD_PX = 5;
  const MIN_ZOOM = 0.25;
  const MAX_ZOOM = 3.0;
  const ERASER_SCREEN_RADIUS = 16;
  const CAMERA_MARGIN_WORLD = 2200;

  const POSTIT_COLORS = [
    { label: "Charcoal", bg: "#18181b" },
    { label: "Slate", bg: "#27272a" },
    { label: "Cream", bg: "#f5f5dc" },
    { label: "Butter", bg: "#fef08a" },
    { label: "Mint", bg: "#dcfce7" },
    { label: "Ice", bg: "#e0f2fe" },
  ];

  const MONTH_NAMES = [
    "Jan",
    "Feb",
    "Mar",
    "Apr",
    "May",
    "Jun",
    "Jul",
    "Aug",
    "Sep",
    "Oct",
    "Nov",
    "Dec",
  ];

  function makeSubItemId(): EntityId {
    if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
      return crypto.randomUUID().slice(0, 12);
    }
    return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
  }

  let board = $state.raw<WorkStateSnapshot | null>(null);
  let editingId = $state<EntityId | null>(null);
  let showLayers = $state(false);
  let showAi = $state(false);
  let aiPrompt = $state("");
  let aiBusy = $state(false);
  let aiCancelling = $state(false);
  let aiFeed = $state.raw<
    { id: number; role: "user" | "assistant"; content: string; actions?: string[] }[]
  >([]);
  let nextAiMsgId = 1;
  let eraserActive = $state(false);
  let inkMode = $state(false);
  let wireMode = $state(false);
  let wireHoverId = $state<EntityId | null>(null);
  let isPanning = $state(false);
  let busyMessage = $state<string | null>(null);
  let statusNotice = $state<string | null>(null);
  let localError = $state<string | null>(null);
  let unlistenStatus: (() => void) | null = null;
  let unlistenDelta: (() => void) | null = null;
  let unlistenAssetReady: (() => void) | null = null;
  let selectionOrder: EntityId[] = [];
  let contextMenu = $state<{
    x: number;
    y: number;
    worldX: number;
    worldY: number;
    hitConnectorId: EntityId | null;
    hitObjectId: EntityId | null;
  } | null>(null);
  let textContextMenu = $state<{ x: number; y: number; objectId: EntityId } | null>(null);
  let editingTitle = $state(false);

  const activeContextTextObj = $derived.by(() => {
    if (!textContextMenu || !board) return null;
    const found = board.objects.find((o) => o.id === textContextMenu!.objectId);
    if (!found || found.kind.kind !== "text_box") return null;
    return found;
  });

  const activeContextTextBox = $derived(
    activeContextTextObj?.kind.kind === "text_box" ? activeContextTextObj.kind : null,
  );
  let titleDraft = $state("");
  let fileMenuOpen = $state(false);
  let noteImportMenuOpen = $state(false);
  let showHints = $state(false);

  function stepZoom(factor: number) {
    zoom = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, zoom * factor));
    clampCamera();
    scheduleRender();
  }

  // Camera state (reactive so DOM overlay transform & Viewport Culling stay synced with Canvas 2D)
  let stageEl = $state<HTMLDivElement | undefined>(undefined);
  let canvasEl = $state<HTMLCanvasElement | undefined>(undefined);
  let canvasW = $state(960);
  let canvasH = $state(640);
  let panX = $state(0);
  let panY = $state(0);
  let zoom = $state(1.0);

  // Live optimistic interaction overlays (smooth 60-120fps drag/resize/marquee/wire/ink)
  let dragDelta = $state.raw<{ dx: number; dy: number } | null>(null);
  let resizePreview = $state.raw<{ id: EntityId; width: number; height: number } | null>(null);
  let marqueeBox = $state.raw<{ start: Point2D; current: Point2D } | null>(null);
  let wirePreview = $state.raw<{ from: Point2D; to: Point2D } | null>(null);

  // Calendar event quick-add state per card
  let calSelectedDay = $state.raw<Record<EntityId, number>>({});
  let calEventDraft = $state.raw<Record<EntityId, string>>({});
  let checklistDraft = $state.raw<Record<EntityId, string>>({});

  // Binary asset ObjectURL cache (`docGen:assetName` -> blob URL), cleaned up on doc switch / unmount
  let assetUrls = $state.raw<Record<string, string>>({});
  const inflightAssets = new Set<string>();
  let lastAssetDocGen = 0;

  // Precomputed per-snapshot caches (avoid rebuilding Maps / scanning bounds every frame)
  let objectById = new Map<EntityId, WorkObject>();
  let cachedBoardBounds = {
    minX: -CAMERA_MARGIN_WORLD,
    maxX: CAMERA_MARGIN_WORLD,
    minY: -CAMERA_MARGIN_WORLD,
    maxY: CAMERA_MARGIN_WORLD,
  };
  const calendarMetaCache = new Map<string, { leadingBlanks: number; days: number }>();

  let dpr = 1;
  let rafId: number | null = null;
  let dirtyRender = true;
  let disposed = false;
  let hoverScreen: Point2D | null = null;
  let lastEraseTime = 0;
  let eraseInFlight = false;
  let pendingErasePt: Point2D | null = null;

  let liveInk: { color: string; width: number; points: StrokePoint[] } | null = null;

  type ActivePointer =
    | {
        kind: "left_pending";
        pointerId: number;
        startScreen: Point2D;
        startWorld: Point2D;
        hitObjectId: EntityId | null;
        wasAlreadySelected: boolean;
        additive: boolean;
        forcePan: boolean;
      }
    | {
        kind: "pan";
        pointerId: number;
        lastScreen: Point2D;
      }
    | {
        kind: "drag_objects";
        pointerId: number;
        startWorld: Point2D;
        primaryOrigPos: Point2D | null;
      }
    | {
        kind: "resize";
        pointerId: number;
        objectId: EntityId;
        startWorld: Point2D;
        origW: number;
        origH: number;
      }
    | {
        kind: "right_pending";
        pointerId: number;
        startScreen: Point2D;
        startWorld: Point2D;
        shift: boolean;
        alt: boolean;
      }
    | {
        kind: "marquee";
        pointerId: number;
        startWorld: Point2D;
      }
    | {
        kind: "wire";
        pointerId: number;
        startWorld: Point2D;
        fromObjectId: EntityId | null;
      }
    | {
        kind: "erase";
        pointerId: number;
      }
    | {
        kind: "ink";
        pointerId: number;
      };

  let activePointer: ActivePointer | null = null;

  const selectedSet = $derived(new Set(board?.selected_object_ids ?? []));
  const zoomDisplay = $derived(Math.round(zoom * 100));

  // Viewport Culling: only mount DOM cards whose bounding rect intersects the visible world rect
  const visibleObjects = $derived.by(() => {
    if (!board) return [];
    const pad = 220 / zoom;
    const minX = (-panX - canvasW / 2) / zoom - pad;
    const maxX = (canvasW - panX - canvasW / 2) / zoom + pad;
    const minY = (-panY - canvasH / 2) / zoom - pad;
    const maxY = (canvasH - panY - canvasH / 2) / zoom + pad;

    return board.objects.filter((obj) => {
      if (!obj.visible) return false;
      const r = effectiveRect(obj);
      return r.x + r.width >= minX && r.x <= maxX && r.y + r.height >= minY && r.y <= maxY;
    });
  });

  // Precomputed view-models for visible cards (avoids deprecated `{@const}` in Svelte 5 runes)
  const visibleCards = $derived.by(() =>
    visibleObjects.map((obj) => {
      const rect = effectiveRect(obj);
      const isSelected = selectedSet.has(obj.id);
      const isEditing = editingId === obj.id && !obj.locked;
      const postitBg =
        obj.kind.kind === "post_it"
          ? obj.kind.color
          : obj.kind.kind === "text_box"
            ? obj.kind.bg_color
            : null;
      const lightCard = postitBg && postitBg !== "transparent" ? isLightHex(postitBg) : false;
      const displayH = obj.kind.kind === "folder" && obj.kind.collapsed ? 64 : rect.height;
      const calMeta =
        obj.kind.kind === "calendar"
          ? calendarDaysInMonth(obj.kind.year, obj.kind.month)
          : null;
      const calEventDays =
        obj.kind.kind === "calendar" ? new Set(obj.kind.events.map((ev) => ev.day)) : null;
      const assetName =
        obj.kind.kind === "photo"
          ? obj.kind.asset_name
          : obj.kind.kind === "note_import" && obj.kind.import.mode === "rendered_image"
            ? obj.kind.import.asset_name
            : null;
      const assetUrl =
        board && assetName ? assetUrls[`${board.doc_generation}:${assetName}`] : undefined;
      const textBox = obj.kind.kind === "text_box" ? obj.kind : null;
      return {
        obj,
        rect,
        isSelected,
        isEditing,
        postitBg,
        lightCard,
        displayH,
        calMeta,
        calEventDays,
        assetUrl,
        textBox,
      };
    }),
  );

  // Layer Inspector list ordered top-most z-index first (skipped completely when drawer is closed)
  const layerObjects = $derived.by(() => {
    if (!showLayers || !board) return [];
    return [...board.objects].sort((a, b) => b.z_index - a.z_index || b.id.localeCompare(a.id));
  });

  function effectiveRect(obj: WorkObject): Rect2D {
    let x = obj.rect.x;
    let y = obj.rect.y;
    let width = obj.rect.width;
    let height = obj.rect.height;
    if (dragDelta && selectedSet.has(obj.id) && !obj.locked) {
      x += dragDelta.dx;
      y += dragDelta.dy;
    }
    if (resizePreview && resizePreview.id === obj.id) {
      width = resizePreview.width;
      height = resizePreview.height;
    }
    return { x, y, width, height };
  }

  function screenToWorld(sx: number, sy: number): Point2D {
    return {
      x: (sx - panX - canvasW / 2) / zoom,
      y: (sy - panY - canvasH / 2) / zoom,
    };
  }

  function getLocalPos(e: PointerEvent | WheelEvent): Point2D {
    if (!stageEl) return { x: 0, y: 0 };
    const rect = stageEl.getBoundingClientRect();
    return { x: e.clientX - rect.left, y: e.clientY - rect.top };
  }

  function clampCamera() {
    const clampedZoom = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, zoom));
    if (Math.abs(clampedZoom - zoom) > 1e-4) {
      zoom = clampedZoom;
    }

    const { minX, maxX, minY, maxY } = cachedBoardBounds;

    // Only write panX/panY if actually out of bounds (avoids floating-point feedback churn)
    const rawCenterX = -panX / clampedZoom;
    const rawCenterY = -panY / clampedZoom;
    const clampedCenterX = Math.min(maxX, Math.max(minX, rawCenterX));
    const clampedCenterY = Math.min(maxY, Math.max(minY, rawCenterY));
    if (Math.abs(clampedCenterX - rawCenterX) > 1e-3) {
      panX = -clampedCenterX * clampedZoom;
    }
    if (Math.abs(clampedCenterY - rawCenterY) > 1e-3) {
      panY = -clampedCenterY * clampedZoom;
    }
  }

  function centerView() {
    if (!board || board.objects.length === 0) {
      panX = 0;
      panY = 0;
      zoom = 1.0;
      scheduleRender();
      return;
    }
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    let found = false;
    for (const o of board.objects) {
      if (!o.visible) continue;
      found = true;
      minX = Math.min(minX, o.rect.x);
      minY = Math.min(minY, o.rect.y);
      maxX = Math.max(maxX, o.rect.x + o.rect.width);
      maxY = Math.max(maxY, o.rect.y + o.rect.height);
    }
    if (!found) {
      panX = 0;
      panY = 0;
      zoom = 1.0;
      scheduleRender();
      return;
    }
    const contentW = Math.max(200, maxX - minX + 120);
    const contentH = Math.max(200, maxY - minY + 120);
    const fitZoom = Math.min(1.0, Math.max(MIN_ZOOM, Math.min(canvasW / contentW, canvasH / contentH)));
    zoom = fitZoom;
    const midX = (minX + maxX) * 0.5;
    const midY = (minY + maxY) * 0.5;
    panX = -midX * zoom;
    panY = -midY * zoom;
    clampCamera();
    scheduleRender();
  }

  function focusObject(obj: WorkObject) {
    const cx = obj.rect.x + obj.rect.width * 0.5;
    const cy = obj.rect.y + obj.rect.height * 0.5;
    panX = -cx * zoom;
    panY = -cy * zoom;
    clampCamera();
    scheduleRender();
  }

  function scheduleRender() {
    dirtyRender = true;
    if (rafId === null && !disposed) {
      rafId = requestAnimationFrame(renderCanvas);
    }
  }

  function revokeAllAssets() {
    for (const url of Object.values(assetUrls)) {
      URL.revokeObjectURL(url);
    }
    assetUrls = {};
    inflightAssets.clear();
  }

  function guessMime(name: string): string {
    const lower = name.toLowerCase();
    if (lower.endsWith(".jpg") || lower.endsWith(".jpeg")) return "image/jpeg";
    if (lower.endsWith(".webp")) return "image/webp";
    if (lower.endsWith(".gif")) return "image/gif";
    return "image/png";
  }

  function ensureAssetLoaded(docGen: number, assetName: string) {
    const key = `${docGen}:${assetName}`;
    if (assetUrls[key] || inflightAssets.has(key)) return;
    inflightAssets.add(key);

    void workGetAsset(docGen, assetName)
      .then((buf) => {
        if (disposed || !board || board.doc_generation !== docGen || buf.byteLength === 0) return;
        const url = URL.createObjectURL(new Blob([buf], { type: guessMime(assetName) }));
        assetUrls = { ...assetUrls, [key]: url };
      })
      .catch((err) => {
        if (!disposed) localError = String(err);
      })
      .finally(() => {
        inflightAssets.delete(key);
      });
  }

  function rebuildSnapshotCaches(snap: WorkStateSnapshot) {
    const map = new Map<EntityId, WorkObject>();
    let minX = -CAMERA_MARGIN_WORLD;
    let maxX = CAMERA_MARGIN_WORLD;
    let minY = -CAMERA_MARGIN_WORLD;
    let maxY = CAMERA_MARGIN_WORLD;

    for (const o of snap.objects) {
      map.set(o.id, o);
      if (o.rect.x - CAMERA_MARGIN_WORLD < minX) minX = o.rect.x - CAMERA_MARGIN_WORLD;
      if (o.rect.x + o.rect.width + CAMERA_MARGIN_WORLD > maxX)
        maxX = o.rect.x + o.rect.width + CAMERA_MARGIN_WORLD;
      if (o.rect.y - CAMERA_MARGIN_WORLD < minY) minY = o.rect.y - CAMERA_MARGIN_WORLD;
      if (o.rect.y + o.rect.height + CAMERA_MARGIN_WORLD > maxY)
        maxY = o.rect.y + o.rect.height + CAMERA_MARGIN_WORLD;
    }
    objectById = map;
    cachedBoardBounds = { minX, maxX, minY, maxY };
  }

  function applySnapshot(snap: WorkStateSnapshot, resetCamera = false) {
    if (snap.doc_generation !== lastAssetDocGen) {
      revokeAllAssets();
      lastAssetDocGen = snap.doc_generation;
      editingId = null;
      resetCamera = true;
    }
    rebuildSnapshotCaches(snap);
    board = snap;
    onDirtyChange?.(snap.dirty);
    const validSelected = new Set(snap.selected_object_ids);
    selectionOrder = selectionOrder.filter((id) => validSelected.has(id));
    if (snap.selected_object_ids.length > selectionOrder.length) {
      const missing = snap.objects
        .filter((o) => validSelected.has(o.id) && !selectionOrder.includes(o.id))
        .sort((a, b) => a.rect.x - b.rect.x || a.rect.y - b.rect.y)
        .map((o) => o.id);
      selectionOrder = [...selectionOrder, ...missing];
    }
    if (editingId !== null && !snap.objects.some((o) => o.id === editingId && !o.locked && o.visible)) {
      editingId = null;
    }
    if (resetCamera) {
      centerView();
    } else {
      clampCamera();
    }
    scheduleRender();
  }

  function applyDeltaPatch(patch: WorkDeltaPatch) {
    if (patch.full_snapshot) {
      applySnapshot(patch.full_snapshot);
      return;
    }
    if (!board || board.doc_generation !== patch.doc_generation) {
      void workGetState().then((snap) => {
        if (!disposed) applySnapshot(snap);
      });
      return;
    }

    let objects = board.objects;
    if (patch.removed_object_ids.length > 0 || patch.upserted_objects.length > 0) {
      const removed = new Set(patch.removed_object_ids);
      const upserts = new Map(patch.upserted_objects.map((o) => [o.id, o]));
      const next: WorkObject[] = [];
      for (const o of objects) {
        if (removed.has(o.id)) continue;
        const rep = upserts.get(o.id);
        if (rep) {
          next.push(rep);
          upserts.delete(o.id);
        } else {
          next.push(o);
        }
      }
      for (const added of upserts.values()) {
        next.push(added);
      }
      next.sort((a, b) => a.z_index - b.z_index || a.id.localeCompare(b.id));
      objects = next;
    }

    let connectors = board.connectors;
    if (patch.removed_connector_ids.length > 0 || patch.upserted_connectors.length > 0) {
      const removed = new Set(patch.removed_connector_ids);
      const upserts = new Map(patch.upserted_connectors.map((c) => [c.id, c]));
      const next = [];
      for (const c of connectors) {
        if (removed.has(c.id)) continue;
        const rep = upserts.get(c.id);
        if (rep) {
          next.push(rep);
          upserts.delete(c.id);
        } else {
          next.push(c);
        }
      }
      for (const added of upserts.values()) {
        next.push(added);
      }
      connectors = next;
    }

    let strokes = board.strokes;
    if (patch.removed_stroke_ids.length > 0 || patch.upserted_strokes.length > 0) {
      const removed = new Set(patch.removed_stroke_ids);
      const upserts = new Map(patch.upserted_strokes.map((s) => [s.id, s]));
      const next = [];
      for (const s of strokes) {
        if (removed.has(s.id)) continue;
        const rep = upserts.get(s.id);
        if (rep) {
          next.push(rep);
          upserts.delete(s.id);
        } else {
          next.push(s);
        }
      }
      for (const added of upserts.values()) {
        next.push(added);
      }
      strokes = next;
    }

    const nextSnap: WorkStateSnapshot = {
      ...board,
      title: patch.title !== null ? patch.title : board.title,
      snap_to_grid: patch.snap_to_grid !== null ? patch.snap_to_grid : board.snap_to_grid,
      pending_browser_notes_count:
        patch.pending_browser_notes_count !== null
          ? patch.pending_browser_notes_count
          : board.pending_browser_notes_count,
      dirty: patch.dirty,
      can_undo: patch.can_undo,
      can_redo: patch.can_redo,
      objects,
      connectors,
      strokes,
      selected_object_ids:
        patch.selected_object_ids !== null ? patch.selected_object_ids : board.selected_object_ids,
    };
    applySnapshot(nextSnap, false);
  }

  $effect(() => {
    if (!board) return;
    const gen = board.doc_generation;
    for (const obj of visibleObjects) {
      if (obj.kind.kind === "photo") {
        ensureAssetLoaded(gen, obj.kind.asset_name);
      } else if (obj.kind.kind === "note_import" && obj.kind.import.mode === "rendered_image") {
        ensureAssetLoaded(gen, obj.kind.import.asset_name);
      }
    }
  });

  $effect(() => {
    // Re-render Canvas 2D whenever reactive board/camera/preview state changes
    void board;
    void panX;
    void panY;
    void zoom;
    void canvasW;
    void canvasH;
    void dragDelta;
    void resizePreview;
    void marqueeBox;
    void wirePreview;
    void eraserActive;
    scheduleRender();
  });

  function isLightHex(hex: string): boolean {
    const clean = hex.replace("#", "");
    if (clean.length !== 6) return false;
    const r = parseInt(clean.slice(0, 2), 16);
    const g = parseInt(clean.slice(2, 4), 16);
    const b = parseInt(clean.slice(4, 6), 16);
    return (r * 299 + g * 587 + b * 114) / 1000 > 155;
  }

  function clipLineToRectEdge(from: Point2D, target: Rect2D): Point2D {
    const cx = target.x + target.width * 0.5;
    const cy = target.y + target.height * 0.5;
    const dx = from.x - cx;
    const dy = from.y - cy;
    if (Math.abs(dx) < 0.001 && Math.abs(dy) < 0.001) return { x: cx, y: cy };
    const hw = target.width * 0.5 + 3;
    const hh = target.height * 0.5 + 3;
    const tx = Math.abs(dx) > 0.001 ? hw / Math.abs(dx) : Infinity;
    const ty = Math.abs(dy) > 0.001 ? hh / Math.abs(dy) : Infinity;
    const t = Math.min(1, Math.min(tx, ty));
    return { x: cx + dx * t, y: cy + dy * t };
  }

  function drawArrow(
    ctx: CanvasRenderingContext2D,
    from: Point2D,
    to: Point2D,
    color: string,
    dashed = false,
    label = "",
    invScale = 1 / zoom,
  ) {
    ctx.save();
    ctx.strokeStyle = color;
    ctx.fillStyle = color;
    ctx.lineWidth = Math.max(1.5, 1.8 * invScale);
    if (dashed) {
      ctx.setLineDash([6 * invScale, 4 * invScale]);
    }
    ctx.beginPath();
    ctx.moveTo(from.x, from.y);
    ctx.lineTo(to.x, to.y);
    ctx.stroke();

    const angle = Math.atan2(to.y - from.y, to.x - from.x);
    const headLen = Math.max(8, 10 * invScale);
    ctx.setLineDash([]);
    ctx.beginPath();
    ctx.moveTo(to.x, to.y);
    ctx.lineTo(
      to.x - headLen * Math.cos(angle - Math.PI / 6),
      to.y - headLen * Math.sin(angle - Math.PI / 6),
    );
    ctx.lineTo(
      to.x - headLen * Math.cos(angle + Math.PI / 6),
      to.y - headLen * Math.sin(angle + Math.PI / 6),
    );
    ctx.closePath();
    ctx.fill();

    if (label.trim()) {
      const mx = (from.x + to.x) * 0.5;
      const my = (from.y + to.y) * 0.5;
      ctx.font = `${11 * invScale}px monospace`;
      const metrics = ctx.measureText(label);
      const padX = 5 * invScale;
      const boxH = 16 * invScale;
      ctx.fillStyle = "#0a0a0a";
      ctx.fillRect(mx - metrics.width / 2 - padX, my - boxH / 2, metrics.width + padX * 2, boxH);
      ctx.strokeStyle = color;
      ctx.lineWidth = 1 * invScale;
      ctx.strokeRect(mx - metrics.width / 2 - padX, my - boxH / 2, metrics.width + padX * 2, boxH);
      ctx.fillStyle = color;
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillText(label, mx, my);
    }
    ctx.restore();
  }

  function drawStroke(
    ctx: CanvasRenderingContext2D,
    points: StrokePoint[],
    color: string,
    width: number,
  ) {
    if (points.length === 0) return;
    ctx.save();
    ctx.strokeStyle = color;
    ctx.fillStyle = color;
    ctx.lineWidth = width;
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    if (points.length === 1) {
      ctx.beginPath();
      ctx.arc(points[0].x, points[0].y, Math.max(width * 0.5, 1), 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();
      return;
    }
    ctx.beginPath();
    ctx.moveTo(points[0].x, points[0].y);
    for (let i = 1; i < points.length - 1; i++) {
      const mx = (points[i].x + points[i + 1].x) * 0.5;
      const my = (points[i].y + points[i + 1].y) * 0.5;
      ctx.quadraticCurveTo(points[i].x, points[i].y, mx, my);
    }
    const last = points[points.length - 1];
    ctx.lineTo(last.x, last.y);
    ctx.stroke();
    ctx.restore();
  }

  function renderCanvas() {
    rafId = null;
    if (disposed || !canvasEl || !dirtyRender) return;
    dirtyRender = false;

    const ctx = canvasEl.getContext("2d");
    if (!ctx) return;

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = "#131418";
    ctx.fillRect(0, 0, canvasW, canvasH);

    const grid = board?.grid_size ?? 24;
    const topLeft = screenToWorld(0, 0);
    const botRight = screenToWorld(canvasW, canvasH);

    ctx.save();
    ctx.translate(panX + canvasW / 2, panY + canvasH / 2);
    ctx.scale(zoom, zoom);

    // 1. Infinite adaptive grid (minor lines when zoomed >= 0.55x, major 5x grid always)
    const majorStep = grid * 5;
    if (zoom >= 0.55) {
      const startX = Math.floor(topLeft.x / grid) * grid;
      const startY = Math.floor(topLeft.y / grid) * grid;
      ctx.strokeStyle = "rgba(255, 255, 255, 0.042)";
      ctx.lineWidth = 1 / zoom;
      ctx.beginPath();
      for (let x = startX; x <= botRight.x; x += grid) {
        ctx.moveTo(x, topLeft.y);
        ctx.lineTo(x, botRight.y);
      }
      for (let y = startY; y <= botRight.y; y += grid) {
        ctx.moveTo(topLeft.x, y);
        ctx.lineTo(botRight.x, y);
      }
      ctx.stroke();
    }

    const majStartX = Math.floor(topLeft.x / majorStep) * majorStep;
    const majStartY = Math.floor(topLeft.y / majorStep) * majorStep;
    ctx.strokeStyle = "rgba(255, 255, 255, 0.095)";
    ctx.lineWidth = 1 / zoom;
    ctx.beginPath();
    for (let x = majStartX; x <= botRight.x; x += majorStep) {
      ctx.moveTo(x, topLeft.y);
      ctx.lineTo(x, botRight.y);
    }
    for (let y = majStartY; y <= botRight.y; y += majorStep) {
      ctx.moveTo(topLeft.x, y);
      ctx.lineTo(botRight.x, y);
    }
    ctx.stroke();

    // Subtle origin crosshair at (0, 0)
    ctx.strokeStyle = "rgba(255, 255, 255, 0.22)";
    ctx.lineWidth = 1.2 / zoom;
    ctx.beginPath();
    ctx.moveTo(-14 / zoom, 0);
    ctx.lineTo(14 / zoom, 0);
    ctx.moveTo(0, -14 / zoom);
    ctx.lineTo(0, 14 / zoom);
    ctx.stroke();

    if (board) {
      // 2. Directional Connectors between visible objects (with viewport culling & cached lookup)
      for (const conn of board.connectors) {
        const fromObj = objectById.get(conn.from_object_id);
        const toObj = objectById.get(conn.to_object_id);
        if (!fromObj || !toObj || !fromObj.visible || !toObj.visible) continue;
        const fr = effectiveRect(fromObj);
        const tr = effectiveRect(toObj);
        const cMinX = Math.min(fr.x, tr.x);
        const cMaxX = Math.max(fr.x + fr.width, tr.x + tr.width);
        const cMinY = Math.min(fr.y, tr.y);
        const cMaxY = Math.max(fr.y + fr.height, tr.y + tr.height);
        if (cMaxX < topLeft.x || cMinX > botRight.x || cMaxY < topLeft.y || cMinY > botRight.y) {
          continue;
        }
        const fromCenter = { x: fr.x + fr.width * 0.5, y: fr.y + fr.height * 0.5 };
        const toCenter = { x: tr.x + tr.width * 0.5, y: tr.y + tr.height * 0.5 };
        const startEdge = clipLineToRectEdge(toCenter, fr);
        const endEdge = clipLineToRectEdge(fromCenter, tr);
        drawArrow(ctx, startEdge, endEdge, conn.color || "#e4e4e7", false, conn.label);
      }

      // 3. Vector Ink strokes (cull outside visible world bounds)
      for (const s of board.strokes) {
        const b = s.bbox;
        if (
          b.x + b.width < topLeft.x ||
          b.x > botRight.x ||
          b.y + b.height < topLeft.y ||
          b.y > botRight.y
        ) {
          continue;
        }
        drawStroke(ctx, s.points, s.color, s.width);
      }

      if (liveInk) {
        drawStroke(ctx, liveInk.points, liveInk.color, liveInk.width);
      }
    }

    // 4. Live Connector Wiring preview (Shift + Right-Drag)
    if (wirePreview) {
      drawArrow(ctx, wirePreview.from, wirePreview.to, "#60a5fa", true);
    }

    // 5. Live Marquee Selection box (Right-Drag)
    if (marqueeBox) {
      const x = Math.min(marqueeBox.start.x, marqueeBox.current.x);
      const y = Math.min(marqueeBox.start.y, marqueeBox.current.y);
      const w = Math.abs(marqueeBox.current.x - marqueeBox.start.x);
      const h = Math.abs(marqueeBox.current.y - marqueeBox.start.y);
      ctx.save();
      ctx.fillStyle = "rgba(255, 255, 255, 0.08)";
      ctx.strokeStyle = "#ffffff";
      ctx.lineWidth = 1.25 / zoom;
      ctx.setLineDash([5 / zoom, 4 / zoom]);
      ctx.fillRect(x, y, w, h);
      ctx.strokeRect(x, y, w, h);
      ctx.restore();
    }

    ctx.restore();

    // 6. Screen-space Safe Eraser cursor ring
    if (eraserActive && hoverScreen) {
      ctx.save();
      ctx.strokeStyle = "#ffffff";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.arc(hoverScreen.x, hoverScreen.y, ERASER_SCREEN_RADIUS, 0, Math.PI * 2);
      ctx.stroke();
      ctx.strokeStyle = "#000000";
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.arc(hoverScreen.x, hoverScreen.y, ERASER_SCREEN_RADIUS - 1.5, 0, Math.PI * 2);
      ctx.stroke();
      ctx.restore();
    }
  }

  function hitTestObjectAtWorld(pt: Point2D): WorkObject | null {
    if (!board) return null;
    // Check top-most z-index first
    for (let i = board.objects.length - 1; i >= 0; i--) {
      const o = board.objects[i];
      if (!o.visible) continue;
      const r = o.rect;
      if (pt.x >= r.x && pt.x <= r.x + r.width && pt.y >= r.y && pt.y <= r.y + r.height) {
        return o;
      }
    }
    return null;
  }

  function isInteractiveEditTarget(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    return target.closest("input, textarea, select, button, [data-interactive='true']") !== null;
  }

  function triggerEraseAt(worldPt: Point2D) {
    const now = performance.now();
    if (eraseInFlight || now - lastEraseTime < 24) {
      pendingErasePt = worldPt;
      return;
    }
    eraseInFlight = true;
    lastEraseTime = now;
    pendingErasePt = null;
    const radius = ERASER_SCREEN_RADIUS / zoom;
    void workEraseAt(worldPt.x, worldPt.y, radius)
      .then((patch) => {
        if (!disposed && patch) applyDeltaPatch(patch);
      })
      .catch((err) => {
        if (!disposed) localError = String(err);
      })
      .finally(() => {
        eraseInFlight = false;
        if (!disposed && pendingErasePt && activePointer?.kind === "erase") {
          const next = pendingErasePt;
          pendingErasePt = null;
          triggerEraseAt(next);
        }
      });
  }

  function pointToSegmentDist(p: Point2D, a: Point2D, b: Point2D): number {
    const abx = b.x - a.x;
    const aby = b.y - a.y;
    const lenSq = abx * abx + aby * aby;
    if (lenSq < 1e-6) return Math.hypot(p.x - a.x, p.y - a.y);
    const t = Math.min(1, Math.max(0, ((p.x - a.x) * abx + (p.y - a.y) * aby) / lenSq));
    return Math.hypot(p.x - (a.x + abx * t), p.y - (a.y + aby * t));
  }

  function hitTestConnectorAtWorld(pt: Point2D): EntityId | null {
    if (!board) return null;
    const threshold = Math.max(10, 12 / zoom);
    let bestId: EntityId | null = null;
    let bestDist = threshold;
    for (const conn of board.connectors) {
      const a = objectById.get(conn.from_object_id);
      const b = objectById.get(conn.to_object_id);
      if (!a || !b || !a.visible || !b.visible) continue;
      const ac = { x: a.rect.x + a.rect.width * 0.5, y: a.rect.y + a.rect.height * 0.5 };
      const bc = { x: b.rect.x + b.rect.width * 0.5, y: b.rect.y + b.rect.height * 0.5 };
      const p1 = clipLineToRectEdge(bc, a.rect);
      const p2 = clipLineToRectEdge(ac, b.rect);
      const d = pointToSegmentDist(pt, p1, p2);
      if (d < bestDist) {
        bestDist = d;
        bestId = conn.id;
      }
    }
    return bestId;
  }

  function cardShortLabel(id: EntityId): string {
    const o = objectById.get(id);
    if (!o) return id.slice(0, 6);
    switch (o.kind.kind) {
      case "post_it":
      case "checklist":
      case "table":
      case "calendar":
      case "link":
      case "folder":
        return (o.kind.title || o.kind.kind).slice(0, 14);
      case "photo":
        return (o.kind.caption || "Photo").slice(0, 14);
      case "note_import":
        return (o.kind.note_title || "Note").slice(0, 14);
      case "text_box":
        return (o.kind.text.trim() || "Text").slice(0, 14);
    }
  }

  const contextMenuWires = $derived.by(() => {
    if (!contextMenu || !board) return [];
    const ids = new Set<EntityId>();
    if (contextMenu.hitConnectorId) ids.add(contextMenu.hitConnectorId);
    const focusObjIds = new Set<EntityId>(board.selected_object_ids);
    if (contextMenu.hitObjectId) focusObjIds.add(contextMenu.hitObjectId);
    for (const c of board.connectors) {
      if (focusObjIds.has(c.from_object_id) || focusObjIds.has(c.to_object_id)) {
        ids.add(c.id);
      }
    }
    return board.connectors
      .filter((c) => ids.has(c.id))
      .map((c) => ({
        id: c.id,
        label: `${cardShortLabel(c.from_object_id)} → ${cardShortLabel(c.to_object_id)}`,
      }));
  });

  function deleteConnectorsByIds(ids: EntityId[]) {
    contextMenu = null;
    if (!board || ids.length === 0) return;
    if (isWorkReadOnly) {
      localError = "Read-Only room: cannot delete wires.";
      return;
    }
    void runWorkDelta(() => workDeleteConnectors(ids));
  }

  function deleteObjectsOptimistic(ids: EntityId[]) {
    if (!board || ids.length === 0) return;
    contextMenu = null;
    if (isWorkReadOnly) {
      localError = "Read-Only room: cannot delete items.";
      return;
    }
    const targetSet = new Set(ids);
    const removedSet = new Set<EntityId>();
    const keptObjects: WorkObject[] = [];
    for (const o of board.objects) {
      if (targetSet.has(o.id) && !o.locked) {
        removedSet.add(o.id);
      } else {
        keptObjects.push(o);
      }
    }
    if (removedSet.size === 0) return;

    if (editingId !== null && removedSet.has(editingId)) {
      editingId = null;
    }
    selectionOrder = selectionOrder.filter((id) => !removedSet.has(id));
    const optimistic: WorkStateSnapshot = {
      ...board,
      objects: keptObjects,
      connectors: board.connectors.filter(
        (c) => !removedSet.has(c.from_object_id) && !removedSet.has(c.to_object_id),
      ),
      selected_object_ids: board.selected_object_ids.filter((id) => !removedSet.has(id)),
      dirty: true,
    };
    rebuildSnapshotCaches(optimistic);
    board = optimistic;
    scheduleRender();
    void runWorkDelta(() => workDeleteObjects(ids), true);
  }

  function deleteSelectedOptimistic() {
    if (!board || board.selected_object_ids.length === 0) return;
    const ids = [...board.selected_object_ids];
    contextMenu = null;
    if (isWorkReadOnly) {
      localError = "Read-Only room: cannot delete items.";
      return;
    }
    const removedSet = new Set<EntityId>();
    const targetSet = new Set(ids);
    const keptObjects: WorkObject[] = [];
    for (const o of board.objects) {
      if (targetSet.has(o.id) && !o.locked) {
        removedSet.add(o.id);
      } else {
        keptObjects.push(o);
      }
    }
    if (removedSet.size === 0) return;

    if (editingId !== null && removedSet.has(editingId)) {
      editingId = null;
    }
    selectionOrder = selectionOrder.filter((id) => !removedSet.has(id));
    const optimistic: WorkStateSnapshot = {
      ...board,
      objects: keptObjects,
      connectors: board.connectors.filter(
        (c) => !removedSet.has(c.from_object_id) && !removedSet.has(c.to_object_id),
      ),
      selected_object_ids: board.selected_object_ids.filter((id) => !removedSet.has(id)),
      dirty: true,
    };
    rebuildSnapshotCaches(optimistic);
    board = optimistic;
    scheduleRender();
    void runWorkDelta(() => workDeleteSelected(), true);
  }

  function handleStagePointerDown(e: PointerEvent) {
    if (!stageEl || !board) return;
    contextMenu = null;
    textContextMenu = null;

    const screenPos = getLocalPos(e);
    hoverScreen = screenPos;
    const worldPos = screenToWorld(screenPos.x, screenPos.y);

    // Middle-Click -> Toggle Safe Eraser (ink & connectors ONLY)
    if (e.button === 1) {
      e.preventDefault();
      eraserActive = !eraserActive;
      if (eraserActive) {
        inkMode = false;
        editingId = null;
      }
      scheduleRender();
      return;
    }

    // Right-Click:
    //   Shift + Right-Click -> Start Wire immediately (never opens context menu)
    //   Alt + Right-Click Tap -> Toggle Layer Inspector
    //   Plain Right-Drag -> Marquee Select
    //   Plain Right-Tap -> Context Menu
    if (e.button === 2) {
      e.preventDefault();
      e.stopPropagation();
      if (document.activeElement instanceof HTMLElement) {
        document.activeElement.blur();
      }
      stageEl.setPointerCapture(e.pointerId);
      if (e.shiftKey) {
        const hitStart = findObjectFromEvent(e.target, worldPos);
        const startPt = hitStart
          ? {
              x: hitStart.rect.x + hitStart.rect.width * 0.5,
              y: hitStart.rect.y + hitStart.rect.height * 0.5,
            }
          : worldPos;
        wirePreview = { from: startPt, to: worldPos };
        wireHoverId = null;
        activePointer = {
          kind: "wire",
          pointerId: e.pointerId,
          startWorld: startPt,
          fromObjectId: hitStart ? hitStart.id : null,
        };
        return;
      }
      activePointer = {
        kind: "right_pending",
        pointerId: e.pointerId,
        startScreen: screenPos,
        startWorld: worldPos,
        shift: false,
        alt: e.altKey,
      };
      return;
    }

    if (e.button !== 0) return;

    // Allow clicking buttons/inputs inside cards or resize handles without intercepting
    const targetEl = e.target as HTMLElement | null;
    if (targetEl?.dataset.resizeId) {
      const id = targetEl.dataset.resizeId;
      const obj = board.objects.find((o) => o.id === id);
      if (obj && !obj.locked) {
        e.preventDefault();
        e.stopPropagation();
        stageEl.setPointerCapture(e.pointerId);
        activePointer = {
          kind: "resize",
          pointerId: e.pointerId,
          objectId: id,
          startWorld: worldPos,
          origW: obj.rect.width,
          origH: obj.rect.height,
        };
      }
      return;
    }

    // If user clicked an interactive control (e.g., button, checkbox, or input inside editing card),
    // let the native control handle it — unless Shift is held (forced pan) or Eraser/Ink/Wire is active.
    if (!e.shiftKey && !eraserActive && !inkMode && !wireMode && isInteractiveEditTarget(e.target)) {
      return;
    }

    // Wire tool mode: Left-Drag from one object to another to connect
    if (wireMode && !e.shiftKey) {
      e.preventDefault();
      stageEl.setPointerCapture(e.pointerId);
      const hitStart = findObjectFromEvent(e.target, worldPos);
      const startPt = hitStart
        ? {
            x: hitStart.rect.x + hitStart.rect.width * 0.5,
            y: hitStart.rect.y + hitStart.rect.height * 0.5,
          }
        : worldPos;
      wirePreview = { from: startPt, to: worldPos };
      wireHoverId = null;
      activePointer = {
        kind: "wire",
        pointerId: e.pointerId,
        startWorld: startPt,
        fromObjectId: hitStart ? hitStart.id : null,
      };
      return;
    }

    // Safe Eraser drag
    if (eraserActive) {
      e.preventDefault();
      stageEl.setPointerCapture(e.pointerId);
      activePointer = { kind: "erase", pointerId: e.pointerId };
      lastEraseTime = 0;
      triggerEraseAt(worldPos);
      return;
    }

    // Quick Board Ink draw
    if (inkMode && !e.shiftKey) {
      e.preventDefault();
      stageEl.setPointerCapture(e.pointerId);
      activePointer = { kind: "ink", pointerId: e.pointerId };
      liveInk = {
        color: "#f4f4f5",
        width: 2.5,
        points: [
          {
            x: worldPos.x,
            y: worldPos.y,
            pressure: e.pressure || 0.6,
            tilt_x: 0,
            tilt_y: 0,
            timestamp_ms: Math.round(e.timeStamp),
          },
        ],
      };
      scheduleRender();
      return;
    }

    // Detect if click landed on a DOM card (or world object via hit test)
    const cardEl = targetEl?.closest<HTMLElement>("[data-object-id]");
    const domHitId = cardEl?.dataset.objectId ?? null;
    const hitObj =
      domHitId !== null
        ? (board.objects.find((o) => o.id === domHitId) ?? null)
        : hitTestObjectAtWorld(worldPos);

    // If clicking inside the currently editing card (not Shift-pan), keep editing smoothly
    if (hitObj && editingId === hitObj.id && !e.shiftKey) {
      return;
    }

    // Flush any active input/textarea edit before preventing default focus blur
    if (document.activeElement instanceof HTMLElement) {
      document.activeElement.blur();
    }

    e.preventDefault();
    stageEl.setPointerCapture(e.pointerId);
    activePointer = {
      kind: "left_pending",
      pointerId: e.pointerId,
      startScreen: screenPos,
      startWorld: worldPos,
      hitObjectId: hitObj ? hitObj.id : null,
      wasAlreadySelected: hitObj ? selectedSet.has(hitObj.id) : false,
      additive: e.shiftKey,
      forcePan: e.shiftKey,
    };
  }

  function handleStagePointerMove(e: PointerEvent) {
    if (!stageEl || !board) return;
    const screenPos = getLocalPos(e);
    hoverScreen = screenPos;
    const worldPos = screenToWorld(screenPos.x, screenPos.y);

    if (!activePointer) {
      if (eraserActive) scheduleRender();
      return;
    }

    switch (activePointer.kind) {
      case "left_pending": {
        const dist = Math.hypot(
          screenPos.x - activePointer.startScreen.x,
          screenPos.y - activePointer.startScreen.y,
        );
        if (dist <= DRAG_THRESHOLD_PX) return;

        // Exceeded 5px Euclidean threshold: promote to Pan or Drag Objects
        if (activePointer.forcePan || activePointer.hitObjectId === null) {
          isPanning = true;
          panX += screenPos.x - activePointer.startScreen.x;
          panY += screenPos.y - activePointer.startScreen.y;
          clampCamera();
          activePointer = {
            kind: "pan",
            pointerId: activePointer.pointerId,
            lastScreen: screenPos,
          };
        } else {
          const hitObj = board.objects.find((o) => o.id === activePointer!.hitObjectId);
          if (!hitObj || hitObj.locked) {
            // Locked object -> fall back to panning gracefully
            isPanning = true;
            activePointer = {
              kind: "pan",
              pointerId: activePointer.pointerId,
              lastScreen: screenPos,
            };
            return;
          }
          editingId = null;
          if (!activePointer.wasAlreadySelected) {
            board = { ...board, selected_object_ids: [hitObj.id] };
            void workSelectById(hitObj.id, false);
          }
          activePointer = {
            kind: "drag_objects",
            pointerId: activePointer.pointerId,
            startWorld: activePointer.startWorld,
            primaryOrigPos: { x: hitObj.rect.x, y: hitObj.rect.y },
          };
          updateDragDelta(worldPos, activePointer.startWorld, activePointer.primaryOrigPos);
        }
        return;
      }

      case "pan": {
        panX += screenPos.x - activePointer.lastScreen.x;
        panY += screenPos.y - activePointer.lastScreen.y;
        clampCamera();
        activePointer = { ...activePointer, lastScreen: screenPos };
        return;
      }

      case "drag_objects": {
        updateDragDelta(worldPos, activePointer.startWorld, activePointer.primaryOrigPos);
        return;
      }

      case "resize": {
        const dx = worldPos.x - activePointer.startWorld.x;
        const dy = worldPos.y - activePointer.startWorld.y;
        let w = Math.max(140, activePointer.origW + dx);
        let h = Math.max(84, activePointer.origH + dy);
        if (board.snap_to_grid) {
          const g = board.grid_size || 24;
          w = Math.max(144, Math.round(w / g) * g);
          h = Math.max(96, Math.round(h / g) * g);
        }
        resizePreview = { id: activePointer.objectId, width: w, height: h };
        return;
      }

      case "right_pending": {
        const dist = Math.hypot(
          screenPos.x - activePointer.startScreen.x,
          screenPos.y - activePointer.startScreen.y,
        );
        if (dist <= DRAG_THRESHOLD_PX) return;

        if (activePointer.shift) {
          const hitStart = hitTestObjectAtWorld(activePointer.startWorld);
          wirePreview = { from: activePointer.startWorld, to: worldPos };
          activePointer = {
            kind: "wire",
            pointerId: activePointer.pointerId,
            startWorld: activePointer.startWorld,
            fromObjectId: hitStart ? hitStart.id : null,
          };
        } else {
          marqueeBox = { start: activePointer.startWorld, current: worldPos };
          activePointer = {
            kind: "marquee",
            pointerId: activePointer.pointerId,
            startWorld: activePointer.startWorld,
          };
        }
        return;
      }

      case "wire": {
        wirePreview = { from: activePointer.startWorld, to: worldPos };
        const hoverObj = hitTestObjectAtWorld(worldPos);
        wireHoverId =
          hoverObj && hoverObj.id !== activePointer.fromObjectId ? hoverObj.id : null;
        return;
      }

      case "marquee": {
        marqueeBox = { start: activePointer.startWorld, current: worldPos };
        return;
      }

      case "erase": {
        triggerEraseAt(worldPos);
        scheduleRender();
        return;
      }

      case "ink": {
        if (liveInk) {
          liveInk.points.push({
            x: worldPos.x,
            y: worldPos.y,
            pressure: e.pressure || 0.6,
            tilt_x: 0,
            tilt_y: 0,
            timestamp_ms: Math.round(e.timeStamp),
          });
          scheduleRender();
        }
        return;
      }
    }
  }

  function updateDragDelta(currentWorld: Point2D, startWorld: Point2D, origPos: Point2D | null) {
    let dx = currentWorld.x - startWorld.x;
    let dy = currentWorld.y - startWorld.y;
    if (board?.snap_to_grid && origPos) {
      const g = board.grid_size || 24;
      const snappedX = Math.round((origPos.x + dx) / g) * g;
      const snappedY = Math.round((origPos.y + dy) / g) * g;
      dx = snappedX - origPos.x;
      dy = snappedY - origPos.y;
    }
    dragDelta = { dx, dy };
  }

  function handleStagePointerUp(e: PointerEvent) {
    if (stageEl?.hasPointerCapture(e.pointerId)) {
      stageEl.releasePointerCapture(e.pointerId);
    }
    if (!activePointer || !board) return;
    const state = activePointer;
    activePointer = null;
    isPanning = false;

    const screenPos = getLocalPos(e);
    const worldPos = screenToWorld(screenPos.x, screenPos.y);

    switch (state.kind) {
      case "left_pending": {
        // Released within 5px Euclidean threshold -> Tap!
        if (state.hitObjectId === null) {
          editingId = null;
          selectionOrder = [];
          if (board.selected_object_ids.length > 0) {
            void runWorkDelta(() => workClearSelection());
          }
        } else {
          const hitObj = board.objects.find((o) => o.id === state.hitObjectId);
          if (hitObj) {
            if (state.wasAlreadySelected && !state.additive && !hitObj.locked) {
              // Two-stage Select -> Edit on second tap!
              editingId = hitObj.id;
            } else {
              editingId = null;
              if (state.additive) {
                if (selectionOrder.includes(hitObj.id)) {
                  selectionOrder = selectionOrder.filter((id) => id !== hitObj.id);
                } else {
                  selectionOrder = [...selectionOrder, hitObj.id];
                }
              } else {
                selectionOrder = [hitObj.id];
              }
              void runWorkDelta(() => workSelectById(hitObj.id, state.additive));
            }
          }
        }
        return;
      }

      case "drag_objects": {
        const delta = dragDelta;
        dragDelta = null;
        if (delta && (Math.abs(delta.dx) > 0.25 || Math.abs(delta.dy) > 0.25)) {
          void runWorkDelta(() => workTranslateSelection(delta.dx, delta.dy));
        }
        return;
      }

      case "resize": {
        const preview = resizePreview;
        resizePreview = null;
        if (preview) {
          void runWorkDelta(() => workResizeObject(preview.id, preview.width, preview.height));
        }
        return;
      }

      case "right_pending": {
        // Right-Click Tap (<= 5px): Alt+Right -> Layer Inspector; Right-Click on TextBox -> TextContextMenu; Plain Right -> Context Menu
        if (state.shift) {
          return;
        }
        if (state.alt) {
          showLayers = !showLayers;
        } else {
          const hitObj = hitTestObjectAtWorld(worldPos);
          if (hitObj && hitObj.kind.kind === "text_box") {
            contextMenu = null;
            textContextMenu = {
              x: e.clientX,
              y: e.clientY,
              objectId: hitObj.id,
            };
            return;
          }
          const hitConn = hitTestConnectorAtWorld(worldPos);
          contextMenu = {
            x: Math.min(e.clientX, window.innerWidth - 220),
            y: Math.min(e.clientY, window.innerHeight - 360),
            worldX: worldPos.x,
            worldY: worldPos.y,
            hitConnectorId: hitConn,
            hitObjectId: hitObj ? hitObj.id : null,
          };
        }
        return;
      }

      case "wire": {
        const from = state.startWorld;
        const fromId = state.fromObjectId;
        wirePreview = null;
        wireHoverId = null;
        const targetObj = hitTestObjectAtWorld(worldPos);
        if (fromId !== null && targetObj && targetObj.id !== fromId) {
          // Same-direction drag over an already-wired pair deletes (toggles off) that wire!
          const existing = board?.connectors.find(
            (c) => c.from_object_id === fromId && c.to_object_id === targetObj.id,
          );
          if (existing) {
            void runWorkDelta(() => workDeleteConnectors([existing.id]));
          } else {
            void runWorkDelta(() => workConnectObjectIds([fromId, targetObj.id]));
          }
        } else {
          void runWorkDelta(() => workConnectObjects(from.x, from.y, worldPos.x, worldPos.y));
        }
        return;
      }

      case "marquee": {
        const box = marqueeBox;
        marqueeBox = null;
        if (box) {
          const rect: Rect2D = {
            x: Math.min(box.start.x, box.current.x),
            y: Math.min(box.start.y, box.current.y),
            width: Math.abs(box.current.x - box.start.x),
            height: Math.abs(box.current.y - box.start.y),
          };
          editingId = null;
          void runWorkDelta(() => workMarqueeSelect(rect));
        }
        return;
      }

      case "ink": {
        const stroke = liveInk;
        liveInk = null;
        scheduleRender();
        if (stroke && stroke.points.length > 0) {
          void runWorkDelta(() => workCommitStroke(stroke.color, stroke.width, stroke.points));
        }
        return;
      }

      case "pan":
      case "erase":
        return;
    }
  }

  function handleWheel(e: WheelEvent) {
    // Allow native scrolling inside an actively edited card textarea/table
    if (editingId !== null && !e.ctrlKey) {
      const target = e.target as HTMLElement | null;
      const scrollable = target?.closest<HTMLElement>(".card-body, textarea");
      if (scrollable && scrollable.scrollHeight > scrollable.clientHeight + 2) {
        return;
      }
    }

    e.preventDefault();
    contextMenu = null;

    if (e.ctrlKey) {
      const pos = getLocalPos(e);
      const before = screenToWorld(pos.x, pos.y);
      const factor = e.deltaY < 0 ? 1.12 : 1 / 1.12;
      const nextZoom = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, zoom * factor));
      zoom = nextZoom;
      panX = pos.x - canvasW / 2 - before.x * nextZoom;
      panY = pos.y - canvasH / 2 - before.y * nextZoom;
      clampCamera();
    } else if (e.shiftKey) {
      panX -= e.deltaY;
      clampCamera();
    } else {
      panY -= e.deltaY;
      clampCamera();
    }
  }

  async function runWorkCall(
    task: () => Promise<WorkStateSnapshot | null>,
    busy: string | null = null,
    resetCamera = false,
  ) {
    localError = null;
    if (busy) busyMessage = busy;
    try {
      const snap = await task();
      if (!disposed && snap) applySnapshot(snap, resetCamera);
    } catch (err) {
      if (!disposed) localError = String(err);
    } finally {
      if (!disposed && busy) busyMessage = null;
    }
  }

  async function runWorkDelta(
    task: () => Promise<WorkDeltaPatch | null>,
    rollbackOnFailure = false,
  ) {
    localError = null;
    try {
      const patch = await task();
      if (!disposed && patch) applyDeltaPatch(patch);
    } catch (err) {
      if (!disposed) {
        localError = String(err);
        if (rollbackOnFailure) {
          try {
            const fresh = await workGetState();
            if (!disposed) applySnapshot(fresh, false);
          } catch {
            // ignore refresh failure
          }
        }
      }
    }
  }

  function viewportCenterWorld(): Point2D {
    return screenToWorld(canvasW * 0.5, canvasH * 0.5);
  }

  function defaultRectAt(x: number, y: number, width: number, height: number): Rect2D {
    let rx = x;
    let ry = y;
    if (board?.snap_to_grid) {
      const g = board.grid_size || 24;
      rx = Math.round(rx / g) * g;
      ry = Math.round(ry / g) * g;
    }
    return { x: rx, y: ry, width, height };
  }

  function createObject(type: WorkObjectKind["kind"], at?: Point2D) {
    contextMenu = null;
    const center = at ?? viewportCenterWorld();
    const jitter = ((board?.objects.length ?? 0) % 6) * 18;
    const baseX = at ? center.x : center.x - 130 + jitter;
    const baseY = at ? center.y : center.y - 90 + jitter;

    const now = new Date();
    let rect: Rect2D;
    let kind: WorkObjectKind;

    switch (type) {
      case "post_it":
        rect = defaultRectAt(baseX, baseY, 240, 168);
        kind = { kind: "post_it", title: "Note", body: "", color: "#18181b" };
        break;
      case "checklist":
        rect = defaultRectAt(baseX, baseY, 240, 192);
        kind = {
          kind: "checklist",
          title: "Checklist",
          items: [
            { id: makeSubItemId(), text: "Read chapter", checked: false },
            { id: makeSubItemId(), text: "Solve exercises", checked: false },
          ],
        };
        break;
      case "table":
        rect = defaultRectAt(baseX, baseY, 312, 192);
        kind = {
          kind: "table",
          title: "Table",
          headers: ["Topic", "Formula", "Note"],
          rows: [
            ["", "", ""],
            ["", "", ""],
          ],
        };
        break;
      case "calendar":
        rect = defaultRectAt(baseX, baseY, 264, 240);
        kind = {
          kind: "calendar",
          title: "Study Schedule",
          year: now.getFullYear(),
          month: now.getMonth() + 1,
          events: [{ id: makeSubItemId(), day: now.getDate(), label: "Today" }],
        };
        break;
      case "link":
        rect = defaultRectAt(baseX, baseY, 264, 144);
        kind = {
          kind: "link",
          title: "Reference Link",
          url: "https://doc.rust-lang.org",
          description: "Quick study bookmark",
        };
        break;
      case "folder":
        rect = defaultRectAt(baseX, baseY, 312, 216);
        kind = {
          kind: "folder",
          title: "Folder",
          child_ids: [],
          collapsed: false,
        };
        break;
      case "text_box":
        rect = defaultRectAt(baseX, baseY, 240, 84);
        kind = {
          kind: "text_box",
          text: "",
          color: "#000000",
          font_size: 16,
          font_family: "sans",
          bold: false,
          italic: false,
          underline: false,
          bg_color: "#f8f9fb",
        };
        break;
      case "photo":
        void runWorkCall(() => workImportPhoto(baseX, baseY), "Importing photo...");
        return;
      case "note_import":
        void runWorkCall(() => workImportNote("path", baseX, baseY), "Importing .note...");
        return;
    }

    void runWorkDelta(async () => {
      const patch = await workAddObject(rect, kind);
      if (!disposed && patch.selected_object_ids && patch.selected_object_ids.length === 1) {
        editingId = patch.selected_object_ids[0];
      }
      return patch;
    });
  }

  function handleImportNote(mode: "path" | "image", at?: Point2D) {
    contextMenu = null;
    const center = at ?? viewportCenterWorld();
    const x = at ? center.x : center.x - 135;
    const y = at ? center.y : center.y - 100;
    const label = mode === "image" ? "Rendering .note snapshot..." : "Linking .note...";
    void runWorkCall(() => workImportNote(mode, x, y), label);
  }

  function findObjectFromEvent(target: EventTarget | null, worldPos: Point2D): WorkObject | null {
    if (!board) return null;
    if (target instanceof HTMLElement) {
      const cardEl = target.closest<HTMLElement>("[data-object-id]");
      if (cardEl?.dataset.objectId) {
        const id = cardEl.dataset.objectId;
        const found = board.objects.find((o) => o.id === id);
        if (found) return found;
      }
    }
    return hitTestObjectAtWorld(worldPos);
  }

  function handleWindowContextMenu(e: MouseEvent) {
    // Allow native copy/paste menu inside non-textbox focused fields when Shift is NOT held
    if (!e.shiftKey && e.target instanceof HTMLElement) {
      if (e.target.closest("[data-textbox-editor='true']")) {
        e.preventDefault();
        return;
      }
      if (e.target.closest("input, textarea")) {
        return;
      }
    }
    e.preventDefault();
  }

  function autoFocusTextBox(node: HTMLTextAreaElement) {
    requestAnimationFrame(() => {
      node.focus();
      const len = node.value.length;
      node.setSelectionRange(len, len);
    });
  }

  function patchWorkTextBox(objectId: EntityId, patch: TextStylePatch) {
    if (!board || isWorkReadOnly) return;
    const obj = board.objects.find((o) => o.id === objectId);
    if (!obj || obj.locked || obj.kind.kind !== "text_box") return;
    commitObjectKind(obj.id, {
      ...obj.kind,
      color: patch.color ?? obj.kind.color,
      font_size: patch.font_size ?? obj.kind.font_size,
      font_family: patch.font_family ?? obj.kind.font_family,
      bold: patch.bold ?? obj.kind.bold,
      italic: patch.italic ?? obj.kind.italic,
      underline: patch.underline ?? obj.kind.underline,
      bg_color: patch.bg_color ?? obj.kind.bg_color,
    });
  }

  function duplicateWorkTextBox(objectId: EntityId) {
    if (!board || isWorkReadOnly) return;
    const obj = board.objects.find((o) => o.id === objectId);
    if (!obj || obj.kind.kind !== "text_box") return;
    const rect: Rect2D = {
      x: obj.rect.x + 24,
      y: obj.rect.y + 24,
      width: obj.rect.width,
      height: obj.rect.height,
    };
    void runWorkDelta(() => workAddObject(rect, { ...obj.kind }));
  }

  function wireSelectedObjects() {
    contextMenu = null;
    if (!board || board.selected_object_ids.length < 2) return;
    const selSet = new Set(board.selected_object_ids);
    const ordered = selectionOrder.filter((id) => selSet.has(id));
    if (ordered.length < board.selected_object_ids.length) {
      const rest = board.objects
        .filter((o) => selSet.has(o.id) && !ordered.includes(o.id))
        .sort((a, b) => a.rect.x - b.rect.x || a.rect.y - b.rect.y)
        .map((o) => o.id);
      ordered.push(...rest);
    }
    void runWorkDelta(() => workConnectObjectIds(ordered));
  }

  function handleDrainBrowserNotes() {
    const center = viewportCenterWorld();
    void runWorkCall(() => workDrainPendingBrowserNotes(center.x - 140, center.y - 100));
  }

  async function cancelAiRequest() {
    if (!aiBusy || aiCancelling) return;
    aiCancelling = true;
    try {
      await aiWorkCancel();
    } catch {
      // ignore if already finished
    }
  }

  async function submitAiPrompt(overrideText?: string) {
    const text = (overrideText ?? aiPrompt).trim();
    if (!text || aiBusy) return;
    aiPrompt = "";
    localError = null;
    aiBusy = true;
    aiCancelling = false;

    const history: AiChatMessage[] = aiFeed.map((m) => ({
      role: m.role,
      content: m.content,
    }));
    aiFeed = [...aiFeed, { id: nextAiMsgId++, role: "user", content: text }];

    const center = viewportCenterWorld();
    try {
      const res = await aiWorkChat(text, history, center.x - 160, center.y - 110);
      if (disposed) return;
      applySnapshot(res.work_snapshot);
      aiFeed = [
        ...aiFeed,
        {
          id: nextAiMsgId++,
          role: "assistant",
          content: res.reply,
          actions: res.applied_actions,
        },
      ];
    } catch (err) {
      if (!disposed) {
        const msg = String(err);
        aiFeed = [
          ...aiFeed,
          {
            id: nextAiMsgId++,
            role: "assistant",
            content: msg.toLowerCase().includes("cancelled") ? "Cancelled." : `Error: ${msg}`,
          },
        ];
      }
    } finally {
      if (!disposed) {
        aiBusy = false;
        aiCancelling = false;
      }
    }
  }

  function loadImageElement(url: string): Promise<HTMLImageElement | null> {
    return new Promise((resolve) => {
      const img = new Image();
      img.onload = () => resolve(img);
      img.onerror = () => resolve(null);
      img.src = url;
    });
  }

  function drawWrappedLines(
    ctx: CanvasRenderingContext2D,
    text: string,
    x: number,
    y: number,
    maxWidth: number,
    lineHeight: number,
    maxY: number,
  ) {
    let curY = y;
    for (const para of text.split("\n")) {
      let line = "";
      for (const ch of Array.from(para)) {
        const test = line + ch;
        if (ctx.measureText(test).width > maxWidth && line.length > 0) {
          if (curY > maxY) return;
          ctx.fillText(line, x, curY);
          curY += lineHeight;
          line = ch;
        } else {
          line = test;
        }
      }
      if (curY > maxY) return;
      ctx.fillText(line, x, curY);
      curY += lineHeight;
    }
  }

  async function renderWorkBoardToPng(): Promise<{
    bytes: Uint8Array;
    widthPt: number;
    heightPt: number;
  }> {
    if (!board) {
      throw new Error("no active .work board");
    }

    const visibleObjs = board.objects.filter((o) => o.visible);
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;

    for (const o of visibleObjs) {
      const h = o.kind.kind === "folder" && o.kind.collapsed ? 64 : o.rect.height;
      minX = Math.min(minX, o.rect.x);
      minY = Math.min(minY, o.rect.y);
      maxX = Math.max(maxX, o.rect.x + o.rect.width);
      maxY = Math.max(maxY, o.rect.y + h);
    }
    for (const s of board.strokes) {
      minX = Math.min(minX, s.bbox.x);
      minY = Math.min(minY, s.bbox.y);
      maxX = Math.max(maxX, s.bbox.x + s.bbox.width);
      maxY = Math.max(maxY, s.bbox.y + s.bbox.height);
    }
    if (!Number.isFinite(minX)) {
      minX = -300;
      minY = -200;
      maxX = 300;
      maxY = 200;
    }

    const pad = 48;
    const worldX = minX - pad;
    const worldY = minY - pad;
    const worldW = Math.max(360, maxX - minX + pad * 2);
    const worldH = Math.max(260, maxY - minY + pad * 2);

    // Preload any Photo / NoteImport snapshot assets needed for export
    const loadedImgs = new Map<string, HTMLImageElement>();
    for (const o of visibleObjs) {
      const assetName =
        o.kind.kind === "photo"
          ? o.kind.asset_name
          : o.kind.kind === "note_import" && o.kind.import.mode === "rendered_image"
            ? o.kind.import.asset_name
            : null;
      if (!assetName || loadedImgs.has(assetName)) continue;
      let url = assetUrls[`${board.doc_generation}:${assetName}`];
      let tempUrl: string | null = null;
      if (!url) {
        const buf = await workGetAsset(board.doc_generation, assetName);
        if (buf.byteLength > 0) {
          tempUrl = URL.createObjectURL(new Blob([buf], { type: guessMime(assetName) }));
          url = tempUrl;
        }
      }
      if (url) {
        const img = await loadImageElement(url);
        if (img) loadedImgs.set(assetName, img);
      }
      if (tempUrl) URL.revokeObjectURL(tempUrl);
    }

    const maxPx = 2800;
    const scale = Math.min(2, maxPx / Math.max(worldW, worldH));
    const pxW = Math.max(240, Math.round(worldW * scale));
    const pxH = Math.max(180, Math.round(worldH * scale));

    const offscreen = document.createElement("canvas");
    offscreen.width = pxW;
    offscreen.height = pxH;
    const ctx = offscreen.getContext("2d");
    if (!ctx) throw new Error("failed to create 2D export context");

    ctx.scale(scale, scale);
    ctx.fillStyle = "#0a0a0a";
    ctx.fillRect(0, 0, worldW, worldH);

    ctx.save();
    ctx.translate(-worldX, -worldY);

    // Grid
    const grid = board.grid_size || 24;
    ctx.strokeStyle = "rgba(255, 255, 255, 0.08)";
    ctx.lineWidth = 1;
    ctx.beginPath();
    for (let x = Math.floor(worldX / grid) * grid; x <= worldX + worldW; x += grid) {
      ctx.moveTo(x, worldY);
      ctx.lineTo(x, worldY + worldH);
    }
    for (let y = Math.floor(worldY / grid) * grid; y <= worldY + worldH; y += grid) {
      ctx.moveTo(worldX, y);
      ctx.lineTo(worldX + worldW, y);
    }
    ctx.stroke();

    // Connectors
    const objMap = new Map(visibleObjs.map((o) => [o.id, o]));
    for (const conn of board.connectors) {
      const a = objMap.get(conn.from_object_id);
      const b = objMap.get(conn.to_object_id);
      if (!a || !b) continue;
      const ac = { x: a.rect.x + a.rect.width * 0.5, y: a.rect.y + a.rect.height * 0.5 };
      const bc = { x: b.rect.x + b.rect.width * 0.5, y: b.rect.y + b.rect.height * 0.5 };
      drawArrow(
        ctx,
        clipLineToRectEdge(bc, a.rect),
        clipLineToRectEdge(ac, b.rect),
        conn.color || "#e4e4e7",
        false,
        conn.label,
        1,
      );
    }

    // Board vector ink
    for (const s of board.strokes) {
      drawStroke(ctx, s.points, s.color, s.width);
    }

    // Cards sorted by z_index
    const sorted = [...visibleObjs].sort((a, b) => a.z_index - b.z_index || a.id.localeCompare(b.id));
    for (const obj of sorted) {
      const r = obj.rect;
      if (obj.kind.kind === "text_box") {
        ctx.save();
        if (obj.kind.bg_color && obj.kind.bg_color !== "transparent") {
          ctx.fillStyle = obj.kind.bg_color;
          ctx.fillRect(r.x, r.y, r.width, r.height);
          ctx.strokeStyle = isLightHex(obj.kind.bg_color) ? "rgba(0,0,0,0.12)" : "rgba(255,255,255,0.12)";
          ctx.lineWidth = 1;
          ctx.strokeRect(r.x, r.y, r.width, r.height);
        }
        ctx.beginPath();
        ctx.rect(r.x, r.y, r.width, r.height);
        ctx.clip();
        const fSize = Math.max(10, obj.kind.font_size || 16);
        const fStyle = obj.kind.italic ? "italic" : "normal";
        const fWeight = obj.kind.bold ? "700" : "400";
        ctx.font = `${fStyle} ${fWeight} ${fSize}px ${resolveTextFontCss(obj.kind.font_family)}`;
        ctx.fillStyle = obj.kind.color || "#000000";
        ctx.textBaseline = "top";
        drawWrappedLines(ctx, obj.kind.text || "", r.x + 8, r.y + 8, r.width - 16, fSize * 1.38, r.y + r.height - 6);
        ctx.restore();
        continue;
      }

      const h = obj.kind.kind === "folder" && obj.kind.collapsed ? 64 : r.height;
      const bg =
        obj.kind.kind === "post_it"
          ? obj.kind.color
          : obj.kind.kind === "folder"
            ? "#18181b"
            : "#141416";
      const light = obj.kind.kind === "post_it" && isLightHex(bg);
      const fg = light ? "#111111" : "#f4f4f5";
      const mutedFg = light ? "#52525b" : "#a1a1aa";

      ctx.save();
      ctx.fillStyle = bg;
      ctx.strokeStyle = light ? "#a1a1aa" : "#3f3f46";
      ctx.lineWidth = 1.2;
      if (obj.kind.kind === "folder") ctx.setLineDash([5, 3]);
      ctx.fillRect(r.x, r.y, r.width, h);
      ctx.strokeRect(r.x, r.y, r.width, h);
      ctx.setLineDash([]);

      // Clip inside card
      ctx.beginPath();
      ctx.rect(r.x, r.y, r.width, h);
      ctx.clip();

      // Header bar
      ctx.strokeStyle = "rgba(128, 128, 128, 0.35)";
      ctx.beginPath();
      ctx.moveTo(r.x, r.y + 26);
      ctx.lineTo(r.x + r.width, r.y + 26);
      ctx.stroke();

      ctx.fillStyle = fg;
      ctx.font = "600 11px monospace, sans-serif";
      ctx.textBaseline = "middle";
      ctx.fillText(`[${kindShortTag(obj.kind.kind)}] ${objectLabel(obj)}`, r.x + 8, r.y + 13);

      const bx = r.x + 8;
      const by = r.y + 38;
      const bw = r.width - 16;
      const maxY = r.y + h - 8;
      ctx.textBaseline = "alphabetic";
      ctx.font = "12px 'Segoe UI', sans-serif";

      if (obj.kind.kind === "post_it") {
        ctx.fillStyle = fg;
        drawWrappedLines(ctx, obj.kind.body || "", bx, by, bw, 16, maxY);
      } else if (obj.kind.kind === "checklist") {
        let cy = by;
        for (const item of obj.kind.items) {
          if (cy > maxY) break;
          ctx.fillStyle = item.checked ? mutedFg : fg;
          ctx.fillText(`${item.checked ? "[x]" : "[ ]"} ${item.text}`, bx, cy);
          cy += 17;
        }
      } else if (obj.kind.kind === "table") {
        const cols = Math.max(1, obj.kind.headers.length);
        const colW = bw / cols;
        const rowH = 20;
        let cy = r.y + 32;
        ctx.font = "600 11px 'Segoe UI', sans-serif";
        for (let ci = 0; ci < cols; ci++) {
          ctx.strokeStyle = "#3f3f46";
          ctx.strokeRect(bx + ci * colW, cy, colW, rowH);
          ctx.fillStyle = fg;
          ctx.fillText(obj.kind.headers[ci] ?? "", bx + ci * colW + 4, cy + 14);
        }
        cy += rowH;
        ctx.font = "11px 'Segoe UI', sans-serif";
        for (const row of obj.kind.rows) {
          if (cy + rowH > r.y + h - 4) break;
          for (let ci = 0; ci < cols; ci++) {
            ctx.strokeStyle = "#3f3f46";
            ctx.strokeRect(bx + ci * colW, cy, colW, rowH);
            ctx.fillStyle = fg;
            ctx.fillText(row[ci] ?? "", bx + ci * colW + 4, cy + 14);
          }
          cy += rowH;
        }
      } else if (obj.kind.kind === "calendar") {
        ctx.fillStyle = fg;
        ctx.font = "600 11px monospace";
        ctx.fillText(
          `${MONTH_NAMES[(obj.kind.month - 1 + 12) % 12]} ${obj.kind.year}`,
          bx,
          by,
        );
        ctx.font = "11px 'Segoe UI', sans-serif";
        let cy = by + 18;
        for (const ev of obj.kind.events) {
          if (cy > maxY) break;
          ctx.fillText(`• Day ${ev.day}: ${ev.label}`, bx, cy);
          cy += 16;
        }
      } else if (obj.kind.kind === "link") {
        ctx.fillStyle = "#93c5fd";
        ctx.font = "11px monospace";
        drawWrappedLines(ctx, obj.kind.url, bx, by, bw, 15, maxY);
        if (obj.kind.description) {
          ctx.fillStyle = mutedFg;
          ctx.font = "11px 'Segoe UI', sans-serif";
          drawWrappedLines(ctx, obj.kind.description, bx, by + 22, bw, 15, maxY);
        }
      } else if (obj.kind.kind === "photo") {
        const img = loadedImgs.get(obj.kind.asset_name);
        if (img) {
          const frameH = Math.max(24, h - 46);
          const fit = Math.min(bw / img.naturalWidth, frameH / img.naturalHeight);
          const dw = img.naturalWidth * fit;
          const dh = img.naturalHeight * fit;
          ctx.drawImage(img, bx + (bw - dw) * 0.5, r.y + 32 + (frameH - dh) * 0.5, dw, dh);
        }
      } else if (obj.kind.kind === "folder") {
        ctx.fillStyle = mutedFg;
        ctx.fillText(obj.kind.collapsed ? "Collapsed folder" : "Folder container", bx, by);
      } else if (obj.kind.kind === "note_import") {
        if (obj.kind.import.mode === "path_ref") {
          ctx.fillStyle = mutedFg;
          ctx.font = "11px monospace";
          drawWrappedLines(ctx, obj.kind.import.path, bx, by, bw, 15, maxY);
        } else {
          const img = loadedImgs.get(obj.kind.import.asset_name);
          if (img) {
            const frameH = Math.max(24, h - 40);
            const fit = Math.min(bw / img.naturalWidth, frameH / img.naturalHeight);
            const dw = img.naturalWidth * fit;
            const dh = img.naturalHeight * fit;
            ctx.drawImage(img, bx + (bw - dw) * 0.5, r.y + 32 + (frameH - dh) * 0.5, dw, dh);
          }
        }
      }

      ctx.restore();
    }

    ctx.restore();

    const blob = await new Promise<Blob | null>((resolve) =>
      offscreen.toBlob((b) => resolve(b), "image/png"),
    );
    if (!blob) throw new Error("failed encoding board PNG");
    const bytes = new Uint8Array(await blob.arrayBuffer());

    // Scale PDF page neatly around A4 landscape/portrait proportions (72 pt/in)
    const maxPt = 842;
    const ptScale = Math.min(1.0, maxPt / Math.max(worldW, worldH));
    return {
      bytes,
      widthPt: Math.max(200, worldW * ptScale),
      heightPt: Math.max(160, worldH * ptScale),
    };
  }

  async function handleExportPdf() {
    contextMenu = null;
    statusNotice = null;
    localError = null;
    busyMessage = "Exporting .work as PDF...";
    try {
      const { bytes, widthPt, heightPt } = await renderWorkBoardToPng();
      const savedPath = await workExportPdf(bytes, widthPt, heightPt);
      if (!disposed && savedPath) {
        const name = savedPath.split(/[/\\]/).pop() ?? savedPath;
        statusNotice = `Exported ${name}`;
      }
    } catch (err) {
      if (!disposed) localError = String(err);
    } finally {
      if (!disposed) busyMessage = null;
    }
  }

  function confirmDiscardDirty(): boolean {
    if (!board?.dirty) return true;
    return window.confirm("You have unsaved changes in this .work board. Continue without saving?");
  }

  function handleNewBoard() {
    if (!confirmDiscardDirty()) return;
    void runWorkCall(() => workNewBoard("Untitled Work"), null, true);
  }

  function handleOpenBoard() {
    if (!confirmDiscardDirty()) return;
    void runWorkCall(() => workOpenFile(null), "Opening .work...", true);
  }

  function commitObjectKind(id: EntityId, kind: WorkObjectKind) {
    void runWorkDelta(() => workUpdateObject(id, kind));
  }

  function toggleChecklistItem(obj: WorkObject, itemId: EntityId) {
    if (obj.kind.kind !== "checklist" || obj.locked) return;
    void runWorkDelta(() => workToggleChecklistItem(obj.id, itemId));
  }

  function addChecklistItem(obj: WorkObject) {
    if (obj.kind.kind !== "checklist" || obj.locked) return;
    const text = (checklistDraft[obj.id] ?? "").trim();
    if (!text) return;
    const nextId = makeSubItemId();
    checklistDraft = { ...checklistDraft, [obj.id]: "" };
    commitObjectKind(obj.id, {
      ...obj.kind,
      items: [...obj.kind.items, { id: nextId, text, checked: false }],
    });
  }

  function removeChecklistItem(obj: WorkObject, itemId: EntityId) {
    if (obj.kind.kind !== "checklist" || obj.locked) return;
    commitObjectKind(obj.id, {
      ...obj.kind,
      items: obj.kind.items.filter((i) => i.id !== itemId),
    });
  }

  function calendarDaysInMonth(year: number, month: number): { leadingBlanks: number; days: number } {
    const key = `${year}-${month}`;
    const cached = calendarMetaCache.get(key);
    if (cached) return cached;
    const firstDay = new Date(year, month - 1, 1).getDay();
    const days = new Date(year, month, 0).getDate();
    const val = { leadingBlanks: firstDay, days };
    calendarMetaCache.set(key, val);
    return val;
  }

  function shiftCalendarMonth(obj: WorkObject, delta: number) {
    if (obj.kind.kind !== "calendar" || obj.locked) return;
    let month = obj.kind.month + delta;
    let year = obj.kind.year;
    if (month < 1) {
      month = 12;
      year -= 1;
    } else if (month > 12) {
      month = 1;
      year += 1;
    }
    commitObjectKind(obj.id, { ...obj.kind, year, month });
  }

  function addCalendarEvent(obj: WorkObject) {
    if (obj.kind.kind !== "calendar" || obj.locked) return;
    const label = (calEventDraft[obj.id] ?? "").trim();
    if (!label) return;
    const day = calSelectedDay[obj.id] ?? 1;
    const nextId = makeSubItemId();
    const nextEvents: CalendarEvent[] = [...obj.kind.events, { id: nextId, day, label }];
    calEventDraft = { ...calEventDraft, [obj.id]: "" };
    commitObjectKind(obj.id, { ...obj.kind, events: nextEvents });
  }

  function removeCalendarEvent(obj: WorkObject, eventId: EntityId) {
    if (obj.kind.kind !== "calendar" || obj.locked) return;
    commitObjectKind(obj.id, {
      ...obj.kind,
      events: obj.kind.events.filter((ev) => ev.id !== eventId),
    });
  }

  function updateTableHeader(obj: WorkObject, colIdx: number, val: string) {
    if (obj.kind.kind !== "table" || obj.locked) return;
    const headers = [...obj.kind.headers];
    headers[colIdx] = val;
    commitObjectKind(obj.id, { ...obj.kind, headers });
  }

  function updateTableCell(obj: WorkObject, rowIdx: number, colIdx: number, val: string) {
    if (obj.kind.kind !== "table" || obj.locked) return;
    void runWorkDelta(() => workSetTableCell(obj.id, rowIdx, colIdx, val));
  }

  function mutateTableShape(obj: WorkObject, action: "add_row" | "add_col" | "del_row" | "del_col") {
    if (obj.kind.kind !== "table" || obj.locked) return;
    const t = obj.kind;
    if (action === "add_row") {
      commitObjectKind(obj.id, { ...t, rows: [...t.rows, t.headers.map(() => "")] });
    } else if (action === "add_col") {
      commitObjectKind(obj.id, {
        ...t,
        headers: [...t.headers, `Col ${t.headers.length + 1}`],
        rows: t.rows.map((r) => [...r, ""]),
      });
    } else if (action === "del_row" && t.rows.length > 1) {
      commitObjectKind(obj.id, { ...t, rows: t.rows.slice(0, -1) });
    } else if (action === "del_col" && t.headers.length > 1) {
      commitObjectKind(obj.id, {
        ...t,
        headers: t.headers.slice(0, -1),
        rows: t.rows.map((r) => r.slice(0, -1)),
      });
    }
  }

  function updateLinkField(obj: WorkObject, field: "url" | "description", val: string) {
    if (obj.kind.kind !== "link" || obj.locked) return;
    commitObjectKind(obj.id, { ...obj.kind, [field]: val });
  }

  function updatePhotoCaption(obj: WorkObject, caption: string) {
    if (obj.kind.kind !== "photo" || obj.locked) return;
    commitObjectKind(obj.id, { ...obj.kind, caption });
  }

  function toggleFolderCollapse(obj: WorkObject) {
    if (obj.kind.kind !== "folder" || obj.locked) return;
    commitObjectKind(obj.id, { ...obj.kind, collapsed: !obj.kind.collapsed });
  }

  function objectLabel(obj: WorkObject): string {
    switch (obj.kind.kind) {
      case "post_it":
        return obj.kind.title || "Post-it";
      case "checklist":
        return obj.kind.title || "Checklist";
      case "table":
        return obj.kind.title || "Table";
      case "calendar":
        return obj.kind.title || "Calendar";
      case "link":
        return obj.kind.title || obj.kind.url || "Link";
      case "photo":
        return obj.kind.caption || "Photo";
      case "folder":
        return obj.kind.title || "Folder";
      case "note_import":
        return obj.kind.note_title || "Note";
      case "text_box":
        return (obj.kind.text.trim() || "Text").slice(0, 28);
    }
  }

  function kindShortTag(kind: WorkObjectKind["kind"]): string {
    switch (kind) {
      case "post_it":
        return "POST";
      case "checklist":
        return "LIST";
      case "table":
        return "TBL";
      case "calendar":
        return "CAL";
      case "link":
        return "LINK";
      case "photo":
        return "IMG";
      case "folder":
        return "DIR";
      case "note_import":
        return "NOTE";
      case "text_box":
        return "TEXT";
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.code === "Escape") {
      contextMenu = null;
      textContextMenu = null;
      fileMenuOpen = false;
      noteImportMenuOpen = false;
      showHints = false;
      if (eraserActive) {
        eraserActive = false;
      } else if (wireMode) {
        wireMode = false;
      } else if (inkMode) {
        inkMode = false;
      } else if (editingId !== null) {
        if (document.activeElement instanceof HTMLElement) {
          document.activeElement.blur();
        }
        editingId = null;
      } else if (showLayers) {
        showLayers = false;
      } else if (showAi) {
        showAi = false;
      } else if (board && board.selected_object_ids.length > 0) {
        void runWorkDelta(() => workClearSelection());
      }
      return;
    }

    const activeTag = (document.activeElement as HTMLElement | null)?.tagName ?? "";
    const inTextField = activeTag === "INPUT" || activeTag === "TEXTAREA" || activeTag === "SELECT";

    if ((e.code === "Delete" || e.code === "Backspace") && !inTextField) {
      if (e.repeat) return;
      if (board && board.selected_object_ids.length > 0) {
        e.preventDefault();
        deleteSelectedOptimistic();
      }
      return;
    }

    if (!e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.code === "KeyS") {
      e.preventDefault();
      if (document.activeElement instanceof HTMLElement) {
        document.activeElement.blur();
      }
      void runWorkCall(() => workSaveFile(e.shiftKey), "Saving .work...");
      return;
    }
    if (inTextField) return;
    if (e.code === "KeyZ" && !e.shiftKey) {
      e.preventDefault();
      void runWorkCall(() => workUndo());
    } else if (e.code === "KeyY" || (e.code === "KeyZ" && e.shiftKey)) {
      e.preventDefault();
      void runWorkCall(() => workRedo());
    }
  }

  function syncCanvasSize() {
    if (!stageEl || !canvasEl) return;
    const rect = stageEl.getBoundingClientRect();
    const nextW = Math.max(1, Math.floor(rect.width));
    const nextH = Math.max(1, Math.floor(rect.height));
    const nextDpr = window.devicePixelRatio || 1;
    const nextPxW = Math.floor(nextW * nextDpr);
    const nextPxH = Math.floor(nextH * nextDpr);

    let resized = false;
    if (canvasW !== nextW) {
      canvasW = nextW;
      resized = true;
    }
    if (canvasH !== nextH) {
      canvasH = nextH;
      resized = true;
    }
    if (dpr !== nextDpr) {
      dpr = nextDpr;
      resized = true;
    }
    if (canvasEl.width !== nextPxW || canvasEl.height !== nextPxH) {
      canvasEl.width = nextPxW;
      canvasEl.height = nextPxH;
      resized = true;
    }
    if (resized) {
      clampCamera();
      // Paint synchronously right after backing-store resize to prevent any black flash
      dirtyRender = true;
      renderCanvas();
    } else {
      scheduleRender();
    }
  }

  $effect(() => {
    const el = stageEl;
    const cv = canvasEl;
    if (!el || !cv || disposed) return;
    const ro = new ResizeObserver(() => {
      if (!disposed) syncCanvasSize();
    });
    ro.observe(el);
    // Untrack so ResizeObserver setup NEVER subscribes to panX/panY/zoom/board!
    untrack(() => syncCanvasSize());
    return () => {
      ro.disconnect();
    };
  });

  onMount(async () => {
    disposed = false;
    window.addEventListener("keydown", handleKeydown);
    window.addEventListener("contextmenu", handleWindowContextMenu, { capture: true });

    const offStatus = await onNoteStatus((msg) => {
      if (!disposed) busyMessage = msg || null;
    });
    if (disposed) {
      offStatus();
      return;
    }
    unlistenStatus = offStatus;

    const offDelta = await onWorkDelta((patch) => {
      if (!disposed) applyDeltaPatch(patch);
    });
    if (disposed) {
      offDelta();
      return;
    }
    unlistenDelta = offDelta;

    const offAssetReady = await onWorkAssetReady((assetName) => {
      if (!disposed && board && assetName) {
        ensureAssetLoaded(board.doc_generation, assetName);
      }
    });
    if (disposed) {
      offAssetReady();
      return;
    }
    unlistenAssetReady = offAssetReady;

    const pendingPath = shell.pendingWorkOpenPath;
    shell.pendingWorkOpenPath = null;

    if (pendingPath) {
      await runWorkCall(() => workOpenFile(pendingPath), "Opening .work...", true);
    } else {
      await runWorkCall(() => workGetState(), null, true);
    }
    workMounted = true;
  });

  let workMounted = $state(false);

  $effect(() => {
    if (!workMounted) return;
    const nextPath = shell.pendingWorkOpenPath;
    if (nextPath) {
      shell.pendingWorkOpenPath = null;
      void runWorkCall(() => workOpenFile(nextPath), "Opening .work...", true);
    }
  });

  onDestroy(() => {
    disposed = true;
    unlistenStatus?.();
    unlistenStatus = null;
    unlistenDelta?.();
    unlistenDelta = null;
    unlistenAssetReady?.();
    unlistenAssetReady = null;
    window.removeEventListener("keydown", handleKeydown);
    window.removeEventListener("contextmenu", handleWindowContextMenu, { capture: true });
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
    revokeAllAssets();
  });
</script>

<svelte:window
  onclick={() => {
    fileMenuOpen = false;
    noteImportMenuOpen = false;
    showHints = false;
    textContextMenu = null;
  }}
/>

<div class="work-root">
  <div class="work-toolbar">
    <div class="bar-left">
      {#if modeSwitch}
        {@render modeSwitch()}
        <div class="sep"></div>
      {/if}

      {#if editingTitle}
        <input
          class="title-input"
          bind:value={titleDraft}
          onblur={() => {
            editingTitle = false;
            if (titleDraft.trim()) void runWorkDelta(() => workSetTitle(titleDraft));
          }}
          onkeydown={(e) => {
            if (e.key === "Enter") (e.currentTarget as HTMLInputElement).blur();
            if (e.key === "Escape") editingTitle = false;
          }}
        />
      {:else}
        <div class="menu-anchor">
          <button
            type="button"
            class={["doc-chip", fileMenuOpen && "open"]}
            title="Board File options (double-click title in menu to rename)"
            aria-expanded={fileMenuOpen}
            onclick={(e) => {
              e.stopPropagation();
              fileMenuOpen = !fileMenuOpen;
              if (fileMenuOpen) {
                noteImportMenuOpen = false;
                showHints = false;
              }
            }}
          >
            <span class="doc-name">{board?.title ?? "Untitled Work"}</span>
            {#if board?.dirty}
              <span class="dirty-dot" title="Unsaved changes"></span>
            {/if}
            <svg class="chev-ico" viewBox="0 0 12 12" fill="none" aria-hidden="true">
              <path
                d="M3 4.5L6 7.5L9 4.5"
                stroke="currentColor"
                stroke-width="1.5"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
          </button>

          {#if fileMenuOpen}
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div
              class="drop-menu"
              role="menu"
              tabindex="-1"
              onclick={(e) => e.stopPropagation()}
              onkeydown={(e) => e.key === "Escape" && (fileMenuOpen = false)}
            >
              <button
                type="button"
                role="menuitem"
                class="drop-item"
                onclick={() => {
                  fileMenuOpen = false;
                  titleDraft = board?.title ?? "Untitled Work";
                  editingTitle = true;
                }}
              >
                <span class="drop-item-left">
                  <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                    <path d="M11 2.8L13.2 5L5.4 12.8L2.8 13.2L3.2 10.6L11 2.8Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                  </svg>
                  Rename Board
                </span>
              </button>
              <div class="drop-sep"></div>
              <button
                type="button"
                role="menuitem"
                class="drop-item"
                onclick={() => {
                  fileMenuOpen = false;
                  handleNewBoard();
                }}
              >
                <span class="drop-item-left">
                  <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                    <path d="M8 2.4L13.2 5.2V10.8L8 13.6L2.8 10.8V5.2L8 2.4Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                  </svg>
                  New Work Board
                </span>
              </button>
              <button
                type="button"
                role="menuitem"
                class="drop-item"
                onclick={() => {
                  fileMenuOpen = false;
                  handleOpenBoard();
                }}
              >
                <span class="drop-item-left">
                  <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                    <path d="M2.5 4.5H6.5L8 6H13.5V12.5H2.5V4.5Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                  </svg>
                  Open .work
                </span>
              </button>
              <div class="drop-sep"></div>
              <button
                type="button"
                role="menuitem"
                class="drop-item"
                onclick={() => {
                  fileMenuOpen = false;
                  void runWorkCall(() => workSaveFile(false), "Saving .work...");
                }}
              >
                <span class="drop-item-left">
                  <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                    <path d="M3.2 2.6H10.8L13.2 5V13.4H3.2V2.6Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                    <path d="M5.5 2.6V6H10V2.6" stroke="currentColor" stroke-width="1.25" />
                  </svg>
                  Save{board?.dirty ? "*" : ""}
                </span>
                <span class="drop-kbd">Ctrl+S</span>
              </button>
              <button
                type="button"
                role="menuitem"
                class="drop-item"
                onclick={() => {
                  fileMenuOpen = false;
                  void runWorkCall(() => workSaveFile(true), "Saving .work...");
                }}
              >
                <span class="drop-item-left">
                  <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                    <path d="M3.2 2.6H10.8L13.2 5V13.4H3.2V2.6Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                  </svg>
                  Save As...
                </span>
                <span class="drop-kbd">Ctrl+⇧+S</span>
              </button>
              <button
                type="button"
                role="menuitem"
                class="drop-item"
                onclick={() => {
                  fileMenuOpen = false;
                  void handleExportPdf();
                }}
              >
                <span class="drop-item-left">
                  <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                    <path d="M8 10.5V3M8 3L5.3 5.7M8 3L10.7 5.7M3 13H13" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" />
                  </svg>
                  Export PDF
                </span>
              </button>
            </div>
          {/if}
        </div>
      {/if}

      <button
        type="button"
        class={["tb-ico", board?.dirty && "dirty-save"]}
        onclick={() => void runWorkCall(() => workSaveFile(false), "Saving .work...")}
        title={board?.dirty ? "Save changes (Ctrl+S)" : "Save .work (Ctrl+S)"}
        aria-label="Save work board"
      >
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M3.2 2.6H10.8L13.2 5V13.4H3.2V2.6Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
          <path d="M5.5 2.6V6H10V2.6" stroke="currentColor" stroke-width="1.25" />
          <rect x="5.4" y="9" width="5.2" height="4.4" stroke="currentColor" stroke-width="1.25" />
        </svg>
      </button>
    </div>

    <div class="bar-center">
      <div class="ws-seg-track" role="group" aria-label="Board interaction mode">
        <button
          type="button"
          class={["ws-seg-item", !wireMode && !inkMode && !eraserActive && "active-white"]}
          title="Select &amp; Pan (Esc)"
          onclick={() => {
            wireMode = false;
            inkMode = false;
            eraserActive = false;
          }}
        >
          <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M3.5 2.5L12.6 8.2L8.4 9.2L6.8 13.2L3.5 2.5Z" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" />
          </svg>
          <span>Select</span>
        </button>

        {#if board && board.selected_object_ids.length >= 2}
          <button
            type="button"
            class="ws-seg-item active-white"
            title="Connect selected cards in order (Marquee or Shift+Left-Click)"
            onclick={wireSelectedObjects}
          >
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <circle cx="3.5" cy="12" r="1.8" stroke="currentColor" stroke-width="1.35" />
              <circle cx="12.5" cy="4" r="1.8" stroke="currentColor" stroke-width="1.35" />
              <path d="M5.2 10.8C7.8 9.2 8.2 6.8 10.8 5.2" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
            </svg>
            <span>Wire ({board.selected_object_ids.length})</span>
          </button>
        {:else}
          <button
            type="button"
            class={["ws-seg-item", wireMode && "active-white"]}
            title="Wire mode: drag from one card to another (or Shift+Right-Drag)"
            onclick={() => {
              wireMode = !wireMode;
              if (wireMode) {
                inkMode = false;
                eraserActive = false;
                editingId = null;
              }
            }}
          >
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <circle cx="3.5" cy="12" r="1.8" stroke="currentColor" stroke-width="1.35" />
              <circle cx="12.5" cy="4" r="1.8" stroke="currentColor" stroke-width="1.35" />
              <path d="M5.2 10.8C7.8 9.2 8.2 6.8 10.8 5.2" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
            </svg>
            <span>Wire</span>
          </button>
        {/if}

        <button
          type="button"
          class={["ws-seg-item", inkMode && "active-white"]}
          title="Draw vector ink on board (Esc to exit)"
          onclick={() => {
            inkMode = !inkMode;
            if (inkMode) {
              eraserActive = false;
              wireMode = false;
              editingId = null;
            }
          }}
        >
          <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M11.2 2.5L13.5 4.8L5.4 12.9L2.5 13.5L3.1 10.6L11.2 2.5Z" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" />
          </svg>
          <span>Ink</span>
        </button>

        <button
          type="button"
          class={["ws-seg-item", eraserActive && "active-white"]}
          title="Safe Eraser: Ink &amp; Connectors ONLY (Middle-Click / Esc)"
          onclick={() => {
            eraserActive = !eraserActive;
            if (eraserActive) {
              inkMode = false;
              wireMode = false;
              editingId = null;
            }
          }}
        >
          <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M9.4 3.2L13.3 7.1L7.8 12.6H4.6L2.7 10.7L9.4 3.2Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
          </svg>
          <span>Eraser</span>
        </button>
      </div>

      <button
        type="button"
        class={["ws-pill", board?.snap_to_grid && "active"]}
        title="Toggle Snap to Grid"
        onclick={() => void runWorkDelta(() => workSetGridSnap(!(board?.snap_to_grid ?? true)))}
      >
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M2.5 5.5H13.5M2.5 10.5H13.5M5.5 2.5V13.5M10.5 2.5V13.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" />
        </svg>
        <span>Snap</span>
      </button>
    </div>

    <div class="bar-right">
      {#if board && board.pending_browser_notes_count > 0}
        <button type="button" class="ws-pill primary" onclick={handleDrainBrowserNotes}>
          Import Browser ({board.pending_browser_notes_count})
        </button>
      {/if}

      {#if board && board.selected_object_ids.length > 0}
        <button
          type="button"
          class="ws-pill"
          onclick={deleteSelectedOptimistic}
          title="Delete selected (Del)"
        >
          Del ({board.selected_object_ids.length})
        </button>
      {/if}

      <button
        type="button"
        class="tb-ico"
        disabled={!board?.can_undo}
        onclick={() => void runWorkCall(() => workUndo())}
        title="Undo (Ctrl+Z)"
        aria-label="Undo"
      >
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M5.5 4.2L2.6 7.1L5.5 10" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
          <path d="M3.2 7.1H9.8A3.3 3.3 0 0 1 9.8 13.7H7.2" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" />
        </svg>
      </button>
      <button
        type="button"
        class="tb-ico"
        disabled={!board?.can_redo}
        onclick={() => void runWorkCall(() => workRedo())}
        title="Redo (Ctrl+Y)"
        aria-label="Redo"
      >
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M10.5 4.2L13.4 7.1L10.5 10" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
          <path d="M12.8 7.1H6.2A3.3 3.3 0 0 0 6.2 13.7H8.8" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" />
        </svg>
      </button>

      <div class="sep"></div>

      <button
        type="button"
        class={["ws-pill", showLayers && "active"]}
        title="Toggle Layer Inspector (Alt+Right-Click)"
        onclick={() => {
          showLayers = !showLayers;
          if (showLayers) {
            showAi = false;
            onCloseFriends();
          }
        }}
      >
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M8 2.6L13.5 5.6L8 8.6L2.5 5.6L8 2.6Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
          <path d="M2.5 8.4L8 11.4L13.5 8.4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" />
          <path d="M2.5 11.2L8 14.2L13.5 11.2" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
        <span>Layers</span>
        <span class="mini-tag">{board?.objects.length ?? 0}</span>
      </button>

      {#if aiAgentEnabled}
        <button
          type="button"
          class={["ws-pill", showAi && "active"]}
          title="AI Study Agent (creates Post-its, Checklists, Tables &amp; Connectors)"
          onclick={() => {
            showAi = !showAi;
            if (showAi) {
              showLayers = false;
              onCloseFriends();
            }
          }}
        >
          AI
        </button>
      {/if}

      <button
        type="button"
        class={[
          "ws-pill",
          p2pRoom.active && p2pRoom.doc_kind === "work"
            ? "live"
            : showFriends && "active",
        ]}
        title="Note Friend P2P Collaboration &amp; Room Chat"
        onclick={() => {
          if (!showFriends) {
            showLayers = false;
            showAi = false;
          }
          onToggleFriends();
        }}
      >
        {#if p2pRoom.active && p2pRoom.doc_kind === "work"}
          <span class="live-dot" aria-hidden="true"></span>
        {/if}
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <circle cx="6.2" cy="5.5" r="2.3" stroke="currentColor" stroke-width="1.35" />
          <path d="M2.4 13C2.7 10.6 4.2 9.5 6.2 9.5C8.2 9.5 9.7 10.6 10 13" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" />
          <circle cx="11.3" cy="6.2" r="1.7" stroke="currentColor" stroke-width="1.3" />
          <path d="M10.7 9.8C12.2 10 13.3 10.9 13.6 12.8" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" />
        </svg>
        <span>{p2pRoom.active ? `Friends (${p2pRoom.peers.length})` : "Friends"}</span>
      </button>
    </div>
  </div>

  {#if localError}
    <div class="banner err">
      <span>{localError}</span>
      <button type="button" class="banner-x" onclick={() => (localError = null)}>×</button>
    </div>
  {/if}

  <div class="work-body">
    <div class="work-canvas-wrap">
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class={[
          "work-stage",
          eraserActive && "eraser-cursor",
          (inkMode || wireMode) && "ink-cursor",
          isPanning && "pan-cursor",
        ]}
        bind:this={stageEl}
        onpointerdown={(e) => {
          fileMenuOpen = false;
          noteImportMenuOpen = false;
          showHints = false;
          handleStagePointerDown(e);
        }}
        onpointermove={handleStagePointerMove}
        onpointerup={handleStagePointerUp}
        onpointerleave={() => {
          hoverScreen = null;
          if (eraserActive) scheduleRender();
        }}
        onwheel={handleWheel}
        oncontextmenu={(e) => e.preventDefault()}
      >
      <canvas class="work-canvas" bind:this={canvasEl}></canvas>

      <!-- GPU-accelerated DOM Overlay with Viewport Culling -->
      <div
        class="dom-world"
        style={`transform: translate(${panX + canvasW / 2}px, ${panY + canvasH / 2}px) scale(${zoom});`}
      >
        {#each visibleCards as card (card.obj.id)}
          <div
            class={[
              "work-card",
              `kind-${card.obj.kind.kind}`,
              card.textBox?.bg_color === "transparent" && "transparent-box",
              card.isSelected && "selected",
              card.isEditing && "editing",
              wireHoverId === card.obj.id && "wire-target",
              card.obj.locked && "locked",
              card.lightCard && "light-card",
            ]}
            data-object-id={card.obj.id}
            style={`left: ${card.rect.x}px; top: ${card.rect.y}px; width: ${card.rect.width}px; height: ${card.displayH}px; z-index: ${card.obj.z_index};${card.postitBg ? ` background: ${card.postitBg};` : ""}`}
          >
            {#if card.textBox}
              <!-- Clean borderless/paper Text Box (Right-click for Size/Color/Style/Font) -->
              <div
                class={["textbox-wrap", card.textBox.bg_color === "transparent" && "transparent"]}
                oncontextmenu={(e) => {
                  e.preventDefault();
                  e.stopPropagation();
                  contextMenu = null;
                  textContextMenu = { x: e.clientX, y: e.clientY, objectId: card.obj.id };
                }}
              >
                {#if card.isEditing}
                  <textarea
                    class="textbox-editor"
                    data-textbox-editor="true"
                    {@attach autoFocusTextBox}
                    value={card.textBox.text}
                    placeholder="Type text..."
                    style={`color: ${card.textBox.color}; font-size: ${card.textBox.font_size}px; font-family: ${resolveTextFontCss(card.textBox.font_family)}; font-weight: ${card.textBox.bold ? 700 : 400}; font-style: ${card.textBox.italic ? "italic" : "normal"}; text-decoration: ${card.textBox.underline ? "underline" : "none"};`}
                    onchange={(e) =>
                      card.obj.kind.kind === "text_box" &&
                      commitObjectKind(card.obj.id, { ...card.obj.kind, text: e.currentTarget.value })}
                    oncontextmenu={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      if (card.obj.kind.kind === "text_box" && e.currentTarget.value !== card.obj.kind.text) {
                        commitObjectKind(card.obj.id, { ...card.obj.kind, text: e.currentTarget.value });
                      }
                      contextMenu = null;
                      textContextMenu = { x: e.clientX, y: e.clientY, objectId: card.obj.id };
                    }}
                  ></textarea>
                {:else}
                  <div
                    class={["textbox-read", !card.textBox.text && "placeholder"]}
                    style={`color: ${card.textBox.color}; font-size: ${card.textBox.font_size}px; font-family: ${resolveTextFontCss(card.textBox.font_family)}; font-weight: ${card.textBox.bold ? 700 : 400}; font-style: ${card.textBox.italic ? "italic" : "normal"}; text-decoration: ${card.textBox.underline ? "underline" : "none"};`}
                  >
                    {card.textBox.text || "Tap again to type (Right-click for style)"}
                  </div>
                {/if}
              </div>
            {:else}
            <!-- Card Header -->
            <div class="card-head">
              <span class="kind-pill">{kindShortTag(card.obj.kind.kind)}</span>
              {#if card.isEditing && card.obj.kind.kind !== "photo" && card.obj.kind.kind !== "note_import"}
                <input
                  class="card-title-input"
                  value={card.obj.kind.title}
                  onchange={(e) => {
                    const val = e.currentTarget.value;
                    if (card.obj.kind.kind === "post_it")
                      commitObjectKind(card.obj.id, { ...card.obj.kind, title: val });
                    else if (card.obj.kind.kind === "checklist")
                      commitObjectKind(card.obj.id, { ...card.obj.kind, title: val });
                    else if (card.obj.kind.kind === "table")
                      commitObjectKind(card.obj.id, { ...card.obj.kind, title: val });
                    else if (card.obj.kind.kind === "calendar")
                      commitObjectKind(card.obj.id, { ...card.obj.kind, title: val });
                    else if (card.obj.kind.kind === "link")
                      commitObjectKind(card.obj.id, { ...card.obj.kind, title: val });
                    else if (card.obj.kind.kind === "folder")
                      commitObjectKind(card.obj.id, { ...card.obj.kind, title: val });
                  }}
                />
              {:else}
                <span class="card-title">{objectLabel(card.obj)}</span>
              {/if}

              <div class="card-head-actions">
                {#if card.obj.locked}
                  <span class="lock-mark" title="Locked">L</span>
                {/if}
                {#if card.isEditing}
                  <button
                    class="mini-btn"
                    title="Finish editing (Esc)"
                    onclick={() => (editingId = null)}
                  >
                    Done
                  </button>
                {/if}
              </div>
            </div>

            <!-- Card Body by Object Kind -->
            <div class="card-body">
              {#if card.obj.kind.kind === "post_it"}
                {#if card.isEditing}
                  <div class="swatch-row">
                    {#each POSTIT_COLORS as c (c.bg)}
                      <button
                        class={["mini-swatch", card.obj.kind.color === c.bg && "active"]}
                        style={`background: ${c.bg}`}
                        title={c.label}
                        aria-label={c.label}
                        onclick={() =>
                          card.obj.kind.kind === "post_it" &&
                          commitObjectKind(card.obj.id, { ...card.obj.kind, color: c.bg })}
                      ></button>
                    {/each}
                  </div>
                  <textarea
                    class="postit-textarea"
                    value={card.obj.kind.body}
                    placeholder="Write note..."
                    onchange={(e) =>
                      card.obj.kind.kind === "post_it" &&
                      commitObjectKind(card.obj.id, { ...card.obj.kind, body: e.currentTarget.value })}
                  ></textarea>
                {:else}
                  <div class="postit-read">{card.obj.kind.body || "Tap again to edit..."}</div>
                {/if}
              {:else if card.obj.kind.kind === "checklist"}
                <ul class="check-list">
                  {#each card.obj.kind.items as item (item.id)}
                    <li class={[item.checked && "checked"]}>
                      <input
                        type="checkbox"
                        checked={item.checked}
                        disabled={card.obj.locked}
                        onchange={() => toggleChecklistItem(card.obj, item.id)}
                      />
                      {#if card.isEditing}
                        <input
                          class="check-text-input"
                          value={item.text}
                          onchange={(e) => {
                            if (card.obj.kind.kind !== "checklist") return;
                            const next = card.obj.kind.items.map((it) =>
                              it.id === item.id ? { ...it, text: e.currentTarget.value } : it,
                            );
                            commitObjectKind(card.obj.id, { ...card.obj.kind, items: next });
                          }}
                        />
                        <button class="mini-btn" onclick={() => removeChecklistItem(card.obj, item.id)}>
                          x
                        </button>
                      {:else}
                        <span>{item.text}</span>
                      {/if}
                    </li>
                  {/each}
                </ul>
                {#if card.isEditing}
                  <div class="inline-add">
                    <input
                      placeholder="Add item..."
                      value={checklistDraft[card.obj.id] ?? ""}
                      oninput={(e) =>
                        (checklistDraft = { ...checklistDraft, [card.obj.id]: e.currentTarget.value })}
                      onkeydown={(e) => {
                        if (e.key === "Enter") addChecklistItem(card.obj);
                      }}
                    />
                    <button class="mini-btn" onclick={() => addChecklistItem(card.obj)}>+</button>
                  </div>
                {/if}
              {:else if card.obj.kind.kind === "table"}
                <div class="table-wrap">
                  <table>
                    <thead>
                      <tr>
                        {#each card.obj.kind.headers as hdr, ci (ci)}
                          <th>
                            {#if card.isEditing}
                              <input
                                class="cell-input"
                                value={hdr}
                                onchange={(e) =>
                                  updateTableHeader(card.obj, ci, e.currentTarget.value)}
                              />
                            {:else}
                              {hdr}
                            {/if}
                          </th>
                        {/each}
                      </tr>
                    </thead>
                    <tbody>
                      {#each card.obj.kind.rows as row, ri (ri)}
                        <tr>
                          {#each row as cell, ci (ci)}
                            <td>
                              {#if card.isEditing}
                                <input
                                  class="cell-input"
                                  value={cell}
                                  onchange={(e) =>
                                    updateTableCell(card.obj, ri, ci, e.currentTarget.value)}
                                />
                              {:else}
                                {cell}
                              {/if}
                            </td>
                          {/each}
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                </div>
                {#if card.isEditing}
                  <div class="table-controls">
                    <button class="mini-btn" onclick={() => mutateTableShape(card.obj, "add_row")}>
                      +Row
                    </button>
                    <button class="mini-btn" onclick={() => mutateTableShape(card.obj, "add_col")}>
                      +Col
                    </button>
                    {#if card.obj.kind.rows.length > 1}
                      <button class="mini-btn" onclick={() => mutateTableShape(card.obj, "del_row")}>
                        -Row
                      </button>
                    {/if}
                    {#if card.obj.kind.headers.length > 1}
                      <button class="mini-btn" onclick={() => mutateTableShape(card.obj, "del_col")}>
                        -Col
                      </button>
                    {/if}
                  </div>
                {/if}
              {:else if card.obj.kind.kind === "calendar" && card.calMeta && card.calEventDays}
                <div class="cal-head">
                  <button class="mini-btn" onclick={() => shiftCalendarMonth(card.obj, -1)}>
                    &lt;
                  </button>
                  <span>
                    {MONTH_NAMES[(card.obj.kind.month - 1 + 12) % 12]} {card.obj.kind.year}
                  </span>
                  <button class="mini-btn" onclick={() => shiftCalendarMonth(card.obj, 1)}>
                    &gt;
                  </button>
                </div>
                <div class="cal-grid">
                  {#each ["S", "M", "T", "W", "T", "F", "S"] as wd, idx (idx)}
                    <span class="cal-wd">{wd}</span>
                  {/each}
                  {#each Array(card.calMeta.leadingBlanks) as _, idx (idx)}
                    <span></span>
                  {/each}
                  {#each Array(card.calMeta.days) as _, dIdx (dIdx)}
                    <button
                      class={[
                        "cal-day",
                        card.calEventDays.has(dIdx + 1) && "has-event",
                        (calSelectedDay[card.obj.id] ?? 1) === dIdx + 1 &&
                          card.isEditing &&
                          "picked",
                      ]}
                      onclick={() =>
                        (calSelectedDay = { ...calSelectedDay, [card.obj.id]: dIdx + 1 })}
                    >
                      {dIdx + 1}
                    </button>
                  {/each}
                </div>
                {#if card.obj.kind.events.length > 0}
                  <ul class="cal-events">
                    {#each card.obj.kind.events as ev (ev.id)}
                      <li>
                        <span><strong>{ev.day}</strong> {ev.label}</span>
                        {#if card.isEditing}
                          <button
                            class="mini-btn"
                            onclick={() => removeCalendarEvent(card.obj, ev.id)}
                          >
                            x
                          </button>
                        {/if}
                      </li>
                    {/each}
                  </ul>
                {/if}
                {#if card.isEditing}
                  <div class="inline-add">
                    <input
                      placeholder={`Day ${calSelectedDay[card.obj.id] ?? 1} event...`}
                      value={calEventDraft[card.obj.id] ?? ""}
                      oninput={(e) =>
                        (calEventDraft = { ...calEventDraft, [card.obj.id]: e.currentTarget.value })}
                      onkeydown={(e) => {
                        if (e.key === "Enter") addCalendarEvent(card.obj);
                      }}
                    />
                    <button class="mini-btn" onclick={() => addCalendarEvent(card.obj)}>+</button>
                  </div>
                {/if}
              {:else if card.obj.kind.kind === "link"}
                {#if card.isEditing}
                  <input
                    class="field-input"
                    value={card.obj.kind.url}
                    placeholder="https://..."
                    onchange={(e) => updateLinkField(card.obj, "url", e.currentTarget.value)}
                  />
                  <input
                    class="field-input"
                    value={card.obj.kind.description}
                    placeholder="Description..."
                    onchange={(e) =>
                      updateLinkField(card.obj, "description", e.currentTarget.value)}
                  />
                {:else}
                  <div class="link-url">{card.obj.kind.url}</div>
                  {#if card.obj.kind.description}
                    <div class="link-desc">{card.obj.kind.description}</div>
                  {/if}
                {/if}
                <button
                  class="mini-btn action-btn"
                  onclick={() =>
                    card.obj.kind.kind === "link" && shell.openBookmarkInBrowser(card.obj.kind.url)}
                >
                  Open in Browser ↗
                </button>
              {:else if card.obj.kind.kind === "photo"}
                <div class="photo-frame">
                  {#if card.assetUrl}
                    <img src={card.assetUrl} alt={card.obj.kind.caption} draggable="false" />
                  {:else}
                    <span class="muted">Loading image...</span>
                  {/if}
                </div>
                {#if card.isEditing}
                  <input
                    class="field-input"
                    value={card.obj.kind.caption}
                    placeholder="Caption..."
                    onchange={(e) => updatePhotoCaption(card.obj, e.currentTarget.value)}
                  />
                {:else if card.obj.kind.caption}
                  <div class="photo-caption">{card.obj.kind.caption}</div>
                {/if}
              {:else if card.obj.kind.kind === "folder"}
                <div class="folder-body">
                  <button class="mini-btn" onclick={() => toggleFolderCollapse(card.obj)}>
                    {card.obj.kind.collapsed ? "Expand" : "Collapse"}
                  </button>
                  <span class="muted">
                    {card.obj.kind.collapsed
                      ? "Folder collapsed"
                      : "Group container — drop notes inside"}
                  </span>
                </div>
              {:else if card.obj.kind.kind === "note_import"}
                {#if card.obj.kind.import.mode === "path_ref"}
                  <div class="note-path">{card.obj.kind.import.path}</div>
                  <button
                    class="mini-btn action-btn"
                    onclick={() => {
                      if (
                        card.obj.kind.kind === "note_import" &&
                        card.obj.kind.import.mode === "path_ref"
                      ) {
                        onOpenNoteFile(card.obj.kind.import.path);
                      }
                    }}
                  >
                    Open in .note ↗
                  </button>
                {:else}
                  <div class="photo-frame">
                    {#if card.assetUrl}
                      <img src={card.assetUrl} alt={card.obj.kind.note_title} draggable="false" />
                    {:else}
                      <span class="muted">Loading .note snapshot...</span>
                    {/if}
                  </div>
                  {#if card.obj.kind.import.source_note_path}
                    <button
                      class="mini-btn action-btn"
                      onclick={() => {
                        if (
                          card.obj.kind.kind === "note_import" &&
                          card.obj.kind.import.mode === "rendered_image" &&
                          card.obj.kind.import.source_note_path
                        ) {
                          onOpenNoteFile(card.obj.kind.import.source_note_path);
                        }
                      }}
                    >
                      Open Source .note ↗
                    </button>
                  {/if}
                {/if}
              {/if}
            </div>
            {/if}

            {#if card.isSelected && !card.obj.locked}
              <div class="resize-handle" data-resize-id={card.obj.id} title="Drag to resize"></div>
            {/if}
          </div>
        {/each}
      </div>
      </div>

      <!-- Floating Mode / Busy / P2P Toast (top-left of canvas, non-blocking) -->
      {#if editingId !== null || eraserActive || wireMode || inkMode || busyMessage || statusNotice || (p2pRoom.active && p2pRoom.doc_kind === "work")}
        <div class="board-toast">
          {#if p2pRoom.active && p2pRoom.doc_kind === "work"}
            <span class="toast-p2p">
              <span class="live-dot" aria-hidden="true"></span>
              P2P · {p2pRoom.peers.length} · {p2pRoom.my_role}
            </span>
          {/if}
          {#if editingId !== null}
            <span class="toast-mode">Editing card (Esc to finish)</span>
          {:else if eraserActive}
            <span class="toast-mode">Safe Eraser: Ink &amp; Wires only</span>
          {:else if wireMode}
            <span class="toast-mode">Wire Mode: Drag card → card (Esc to exit)</span>
          {:else if inkMode}
            <span class="toast-mode">Ink Draw (Esc to exit)</span>
          {/if}
          {#if busyMessage}
            <span>{busyMessage}</span>
          {:else if statusNotice}
            <span>{statusNotice}</span>
          {/if}
        </div>
      {/if}

      <!-- Bottom Overlay Row: Creation Dock + Board HUD (Zero Collision) -->
      <div class="work-bottom-bar">
        <div class="work-bottom-spacer"></div>
        <div class="work-dock" role="toolbar" aria-label="Add object to board">
          <button type="button" class="dock-btn" onclick={() => createObject("text_box")} title="Add Text (Default Black 16px)">
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M3.2 4V3H12.8V4M8 3V13M6.2 13H9.8" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
            <span>Text</span>
          </button>
          <button type="button" class="dock-btn" onclick={() => createObject("post_it")} title="Add Post-it">
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M3 2.5H13V10L10 13H3V2.5Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
              <path d="M10 13V10H13" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" />
            </svg>
            <span>Post-it</span>
          </button>
          <button type="button" class="dock-btn" onclick={() => createObject("checklist")} title="Add Checklist">
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <rect x="2.6" y="3.2" width="3.2" height="3.2" rx="0.8" stroke="currentColor" stroke-width="1.3" />
              <path d="M7.6 4.8H13.4M7.6 11.2H13.4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
              <rect x="2.6" y="9.6" width="3.2" height="3.2" rx="0.8" stroke="currentColor" stroke-width="1.3" />
            </svg>
            <span>Checklist</span>
          </button>
          <button type="button" class="dock-btn" onclick={() => createObject("table")} title="Add Table">
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <rect x="2.5" y="3" width="11" height="10" rx="1.4" stroke="currentColor" stroke-width="1.35" />
              <path d="M2.5 6.4H13.5M7.2 6.4V13" stroke="currentColor" stroke-width="1.3" />
            </svg>
            <span>Table</span>
          </button>
          <button type="button" class="dock-btn" onclick={() => createObject("calendar")} title="Add Calendar">
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <rect x="2.5" y="3.5" width="11" height="10" rx="1.5" stroke="currentColor" stroke-width="1.35" />
              <path d="M2.5 6.6H13.5M5.5 2V4M10.5 2V4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" />
            </svg>
            <span>Calendar</span>
          </button>
          <button type="button" class="dock-btn" onclick={() => createObject("link")} title="Add Link">
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M6.8 9.2L9.2 6.8M5.8 11.4L4.4 10A2.4 2.4 0 0 1 4.4 6.6L6.2 4.8A2.4 2.4 0 0 1 9.6 4.8L10.2 5.4M10.2 4.6L11.6 6A2.4 2.4 0 0 1 11.6 9.4L9.8 11.2A2.4 2.4 0 0 1 6.4 11.2L5.8 10.6" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" />
            </svg>
            <span>Link</span>
          </button>
          <button type="button" class="dock-btn" onclick={() => createObject("photo")} title="Import Photo">
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <rect x="2.5" y="3" width="11" height="10" rx="1.5" stroke="currentColor" stroke-width="1.35" />
              <circle cx="5.8" cy="6.2" r="1.1" stroke="currentColor" stroke-width="1.2" />
              <path d="M3 11.2L6.2 8.2L8.8 10.6L10.8 8.8L13.2 11.2" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
            <span>Photo</span>
          </button>
          <button type="button" class="dock-btn" onclick={() => createObject("folder")} title="Add Folder">
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M2.5 4.2H6.4L7.8 5.8H13.5V12.5H2.5V4.2Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
            </svg>
            <span>Folder</span>
          </button>

          <div class="dock-sep"></div>

          <div class="menu-anchor">
            <button
              type="button"
              class={["dock-btn", noteImportMenuOpen && "active"]}
              title="Import .note file"
              aria-expanded={noteImportMenuOpen}
              onclick={(e) => {
                e.stopPropagation();
                noteImportMenuOpen = !noteImportMenuOpen;
                if (noteImportMenuOpen) {
                  fileMenuOpen = false;
                  showHints = false;
                }
              }}
            >
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M4.2 2.4H9.6L12.4 5.2V13.6H4.2V2.4Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                <path d="M9.4 2.4V5.4H12.4" stroke="currentColor" stroke-width="1.3" />
              </svg>
              <span>+ Note ▾</span>
            </button>

            {#if noteImportMenuOpen}
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div
                class="drop-menu drop-up"
                role="menu"
                tabindex="-1"
                onclick={(e) => e.stopPropagation()}
                onkeydown={(e) => e.key === "Escape" && (noteImportMenuOpen = false)}
              >
                <button
                  type="button"
                  role="menuitem"
                  class="drop-item"
                  onclick={() => {
                    noteImportMenuOpen = false;
                    void handleImportNote("path");
                  }}
                >
                  Import .note (Path Link)
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="drop-item"
                  onclick={() => {
                    noteImportMenuOpen = false;
                    void handleImportNote("image");
                  }}
                >
                  Import .note (Page 1 Snapshot)
                </button>
              </div>
            {/if}
          </div>
        </div>

        <div class="work-hud-wrap">
          <div class="canvas-hud">
            <span class="hud-mono">{visibleObjects.length}/{board?.objects.length ?? 0} visible</span>
            <span class="hud-sep"></span>
            <button type="button" class="hud-btn" title="Zoom out" onclick={() => stepZoom(1 / 1.15)}>−</button>
            <button type="button" class="hud-btn" title="Fit / Center view" onclick={centerView}>{zoomDisplay}%</button>
            <button type="button" class="hud-btn" title="Zoom in" onclick={() => stepZoom(1.15)}>+</button>
            <span class="hud-sep"></span>
            <button
              type="button"
              class={["hud-btn", showHints && "active"]}
              title="Board controls"
              aria-label="Board controls"
              onclick={(e) => {
                e.stopPropagation();
                showHints = !showHints;
                if (showHints) {
                  fileMenuOpen = false;
                  noteImportMenuOpen = false;
                }
              }}
            >
              ?
            </button>
          </div>
        </div>
      </div>

      {#if showHints}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div
          class="hints-popover"
          role="dialog"
          aria-label="Board controls"
          tabindex="-1"
          onclick={(e) => e.stopPropagation()}
          onkeydown={(e) => e.key === "Escape" && (showHints = false)}
        >
          <div class="hints-title">Board Controls</div>
          <div class="hint-row"><span>Select / Edit Card</span><span class="hint-key">Tap</span></div>
          <div class="hint-row"><span>Multi-Select → Wire</span><span class="hint-key">Right-Drag</span></div>
          <div class="hint-row"><span>Quick Wire Card → Card</span><span class="hint-key">Shift + Right</span></div>
          <div class="hint-row"><span>Layer Inspector</span><span class="hint-key">Alt + Right</span></div>
          <div class="hint-row"><span>Safe Eraser</span><span class="hint-key">Mid-Click</span></div>
        </div>
      {/if}
    </div>

    {#if showLayers && board}
      <aside class="layer-drawer" aria-label="Layer Inspector">
        <div class="drawer-head">
          <div class="drawer-title">
            <strong>Layers</strong>
            <span class="mini-tag">{layerObjects.length}</span>
          </div>
          <button
            type="button"
            class="drawer-close"
            onclick={() => (showLayers = false)}
            title="Close Layers"
            aria-label="Close Layers"
          >
            <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
              <path d="M3.2 3.2L10.8 10.8M10.8 3.2L3.2 10.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </button>
        </div>
        {#if layerObjects.length === 0}
          <p class="drawer-empty">No objects on board yet.</p>
        {:else}
          <ul class="layer-list">
            {#each layerObjects as obj (obj.id)}
              <li class={[selectedSet.has(obj.id) && "selected"]}>
                <button
                  type="button"
                  class="layer-select"
                  onclick={() => {
                    void runWorkDelta(() => workSelectById(obj.id, false));
                    focusObject(obj);
                  }}
                >
                  <span class="kind-pill">{kindShortTag(obj.kind.kind)}</span>
                  <span class="layer-name">{objectLabel(obj)}</span>
                </button>
                <div class="layer-actions">
                  <button
                    type="button"
                    class={["layer-ico", obj.visible && "on"]}
                    title={obj.visible ? "Hide layer" : "Show layer"}
                    aria-label={obj.visible ? "Hide layer" : "Show layer"}
                    onclick={() =>
                      void runWorkDelta(() => workSetLayer(obj.id, !obj.visible, null, null))}
                  >
                    <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                      <path d="M1.8 8C3.2 5.2 5.4 4 8 4C10.6 4 12.8 5.2 14.2 8C12.8 10.8 10.6 12 8 12C5.4 12 3.2 10.8 1.8 8Z" stroke="currentColor" stroke-width="1.3" />
                      <circle cx="8" cy="8" r="1.7" stroke="currentColor" stroke-width="1.3" />
                    </svg>
                  </button>
                  <button
                    type="button"
                    class={["layer-ico", obj.locked && "on"]}
                    title={obj.locked ? "Unlock layer" : "Lock layer"}
                    aria-label={obj.locked ? "Unlock layer" : "Lock layer"}
                    onclick={() =>
                      void runWorkDelta(() => workSetLayer(obj.id, null, !obj.locked, null))}
                  >
                    <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                      <rect x="3.5" y="7" width="9" height="6.2" rx="1.4" stroke="currentColor" stroke-width="1.3" />
                      <path d="M5.6 7V5.2A2.4 2.4 0 0 1 10.4 5.2V7" stroke="currentColor" stroke-width="1.3" />
                    </svg>
                  </button>
                  <button
                    type="button"
                    class="layer-ico"
                    title="Bring forward"
                    aria-label="Bring forward"
                    onclick={() => void runWorkDelta(() => workSetLayer(obj.id, null, null, 1))}
                  >
                    <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                      <path d="M4.5 9.5L8 6L11.5 9.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
                    </svg>
                  </button>
                  <button
                    type="button"
                    class="layer-ico"
                    title="Send backward"
                    aria-label="Send backward"
                    onclick={() => void runWorkDelta(() => workSetLayer(obj.id, null, null, -1))}
                  >
                    <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                      <path d="M4.5 6.5L8 10L11.5 6.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
                    </svg>
                  </button>
                  <button
                    type="button"
                    class="layer-ico danger"
                    title="Delete layer"
                    aria-label="Delete layer"
                    disabled={obj.locked}
                    onclick={() => deleteObjectsOptimistic([obj.id])}
                  >
                    <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
                      <path d="M3.5 3.5L10.5 10.5M10.5 3.5L3.5 10.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
                    </svg>
                  </button>
                </div>
              </li>
            {/each}
          </ul>
        {/if}
      </aside>
    {/if}

    {#if showAi && aiAgentEnabled}
      <aside class="ai-drawer" aria-label="AI Study Assistant">
        <div class="drawer-head">
          <div class="ai-head-title">
            <strong>AI Agent</strong>
            <span class="tag">{shell.settings.ai_provider} · {shell.settings.ai_model}</span>
          </div>
          <div class="ai-head-btns">
            {#if aiFeed.length > 0}
              <button class="mini-btn" onclick={() => (aiFeed = [])}>Clear</button>
            {/if}
            <button class="mini-btn" onclick={() => (showAi = false)}>x</button>
          </div>
        </div>

        <div class="ai-feed">
          {#if aiFeed.length === 0}
            <p class="drawer-empty">
              Ask AI about this board or ask it to create Post-its, Checklists, Tables, Links, or connect cards.
            </p>
            <div class="ai-chips">
              <button
                class="mini-btn"
                onclick={() => submitAiPrompt("Summarize the current cards on this board into a Post-it.")}
              >
                Summarize board → Post-it
              </button>
              <button
                class="mini-btn"
                onclick={() => submitAiPrompt("Create a study checklist for the topics on this board.")}
              >
                + Study Checklist
              </button>
              <button
                class="mini-btn"
                onclick={() => submitAiPrompt("Create a comparison table summarizing key concepts here.")}
              >
                + Comparison Table
              </button>
            </div>
          {:else}
            {#each aiFeed as msg (msg.id)}
              <div class={["ai-bubble", msg.role === "user" ? "user" : "assistant"]}>
                <div class="ai-bubble-text">{msg.content}</div>
                {#if msg.actions && msg.actions.length > 0}
                  <div class="ai-action-list">
                    {#each msg.actions as act, idx (idx)}
                      <span class="ai-action-pill">{act}</span>
                    {/each}
                  </div>
                {/if}
              </div>
            {/each}
            {#if aiBusy}
              <div class="ai-bubble assistant">
                {aiCancelling ? "Cancelling..." : "Thinking..."}
              </div>
            {/if}
          {/if}
        </div>

        <form
          class="ai-composer"
          onsubmit={(e) => {
            e.preventDefault();
            void submitAiPrompt();
          }}
        >
          <textarea
            bind:value={aiPrompt}
            rows="2"
            placeholder="Ask AI or say 'create a table of...' (Enter to send)"
            disabled={aiBusy}
            onkeydown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                void submitAiPrompt();
              }
            }}
          ></textarea>
          {#if aiBusy}
            <button
              type="button"
              disabled={aiCancelling}
              onclick={cancelAiRequest}
              title="Cancel current AI request"
            >
              {aiCancelling ? "..." : "Cancel"}
            </button>
          {:else}
            <button class="primary" type="submit" disabled={!aiPrompt.trim()}>
              Send
            </button>
          {/if}
        </form>
      </aside>
    {:else if showFriends}
      <NoteFriendDrawer
        docKind="work"
        room={p2pRoom}
        hasUnsavedChanges={hasUnsavedWorkspace}
        onClose={onCloseFriends}
        onNotice={(msg) => (statusNotice = msg)}
      />
    {/if}
  </div>

  {#if contextMenu}
    <div
      class="ctx-menu"
      style={`left: ${contextMenu.x}px; top: ${contextMenu.y}px`}
      role="menu"
    >
      {#if contextMenuWires.length > 0}
        {#each contextMenuWires.slice(0, 4) as w (w.id)}
          <button class="ghost" onclick={() => deleteConnectorsByIds([w.id])}>
            Delete Wire: {w.label}
          </button>
        {/each}
        {#if contextMenuWires.length > 1}
          <button
            class="ghost"
            onclick={() => deleteConnectorsByIds(contextMenuWires.map((w) => w.id))}
          >
            Remove All Wires ({contextMenuWires.length})
          </button>
        {/if}
        <div class="ctx-sep"></div>
      {/if}
      {#if board && board.selected_object_ids.length >= 2}
        <button class="primary" onclick={wireSelectedObjects}>
          Wire Selected ({board.selected_object_ids.length}) →
        </button>
        <div class="ctx-sep"></div>
      {/if}
      <button
        class="primary"
        onclick={() =>
          contextMenu && createObject("text_box", { x: contextMenu.worldX, y: contextMenu.worldY })}
      >
        + Add Text
      </button>
      <div class="ctx-sep"></div>
      <button
        class="ghost"
        onclick={() =>
          contextMenu && createObject("post_it", { x: contextMenu.worldX, y: contextMenu.worldY })}
      >
        + Post-it
      </button>
      <button
        class="ghost"
        onclick={() =>
          contextMenu &&
          createObject("checklist", { x: contextMenu.worldX, y: contextMenu.worldY })}
      >
        + Checklist
      </button>
      <button
        class="ghost"
        onclick={() =>
          contextMenu && createObject("table", { x: contextMenu.worldX, y: contextMenu.worldY })}
      >
        + Table
      </button>
      <button
        class="ghost"
        onclick={() =>
          contextMenu && createObject("calendar", { x: contextMenu.worldX, y: contextMenu.worldY })}
      >
        + Calendar
      </button>
      <button
        class="ghost"
        onclick={() =>
          contextMenu && createObject("link", { x: contextMenu.worldX, y: contextMenu.worldY })}
      >
        + Link
      </button>
      <button
        class="ghost"
        onclick={() =>
          contextMenu && createObject("photo", { x: contextMenu.worldX, y: contextMenu.worldY })}
      >
        + Photo...
      </button>
      <button
        class="ghost"
        onclick={() =>
          contextMenu && createObject("folder", { x: contextMenu.worldX, y: contextMenu.worldY })}
      >
        + Folder
      </button>
      <div class="ctx-sep"></div>
      <button
        class="ghost"
        onclick={() =>
          contextMenu && handleImportNote("path", { x: contextMenu.worldX, y: contextMenu.worldY })}
      >
        Import .note (Path Link)...
      </button>
      <button
        class="ghost"
        onclick={() =>
          contextMenu &&
          handleImportNote("image", { x: contextMenu.worldX, y: contextMenu.worldY })}
      >
        Import .note (Snapshot Image)...
      </button>
      <div class="ctx-sep"></div>
      <button
        class="ghost"
        onclick={() => {
          contextMenu = null;
          showLayers = !showLayers;
        }}
      >
        {showLayers ? "Hide" : "Show"} Layer Inspector
      </button>
      {#if board && board.selected_object_ids.length > 0}
        <button class="ghost" onclick={deleteSelectedOptimistic}>
          Delete Selected ({board.selected_object_ids.length})
        </button>
      {/if}
      <button
        class="ghost"
        onclick={handleExportPdf}
      >
        Export as PDF...
      </button>
      <button
        class="ghost"
        disabled={!board?.can_undo}
        onclick={() => {
          contextMenu = null;
          void runWorkCall(() => workUndo());
        }}
      >
        Undo
      </button>
      <button
        class="ghost"
        disabled={!board?.can_redo}
        onclick={() => {
          contextMenu = null;
          void runWorkCall(() => workRedo());
        }}
      >
        Redo
      </button>
    </div>
  {/if}

  {#if textContextMenu && activeContextTextObj && activeContextTextBox}
    <TextContextMenu
      x={textContextMenu.x}
      y={textContextMenu.y}
      color={activeContextTextBox.color}
      fontSize={activeContextTextBox.font_size}
      fontFamily={activeContextTextBox.font_family}
      bold={activeContextTextBox.bold}
      italic={activeContextTextBox.italic}
      underline={activeContextTextBox.underline}
      bgColor={activeContextTextBox.bg_color}
      onEditText={() => {
        editingId = activeContextTextObj.id;
      }}
      onChange={(patch) => patchWorkTextBox(activeContextTextObj.id, patch)}
      onDuplicate={() => duplicateWorkTextBox(activeContextTextObj.id)}
      onDelete={() => deleteObjectsOptimistic([activeContextTextObj.id])}
      onClose={() => (textContextMenu = null)}
    />
  {/if}
</div>

<style>
  .work-root {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    min-height: 0;
    background: #141519;
    color: #f4f4f6;
    position: relative;
  }

  .work-toolbar {
    height: 46px;
    padding: 0 10px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.1);
    background: #1e1f24;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
    position: relative;
    z-index: 30;
  }

  .bar-left,
  .bar-center,
  .bar-right {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .bar-center {
    flex: 1;
    justify-content: center;
  }

  .sep {
    width: 1px;
    height: 18px;
    background: rgba(255, 255, 255, 0.1);
    flex-shrink: 0;
  }

  .tb-ico {
    width: 30px;
    height: 30px;
    padding: 0;
    border-radius: 8px;
    background: transparent;
    border: 1px solid transparent;
    color: #d4d4d8;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .tb-ico svg {
    width: 15px;
    height: 15px;
  }

  .tb-ico:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.08);
    border-color: rgba(255, 255, 255, 0.12);
    color: #ffffff;
  }

  .tb-ico.dirty-save {
    color: #ffffff;
    background: rgba(255, 255, 255, 0.08);
    border-color: rgba(255, 255, 255, 0.16);
  }

  .tb-ico:disabled {
    opacity: 0.35;
    cursor: not-allowed;
  }

  .menu-anchor {
    position: relative;
  }

  .doc-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 9px;
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.04);
    border: 1px solid transparent;
    max-width: 220px;
    color: #f4f4f6;
  }

  .doc-chip:hover,
  .doc-chip.open {
    background: rgba(255, 255, 255, 0.08);
    border-color: rgba(255, 255, 255, 0.12);
  }

  .doc-name {
    font-size: 12.5px;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .title-input {
    height: 28px;
    padding: 0 9px;
    border-radius: 8px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.28);
    font-size: 12.5px;
    color: #ffffff;
    width: 190px;
  }

  .dirty-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: #e4e4e7;
    flex-shrink: 0;
  }

  .mini-tag {
    font-size: 10px;
    font-family: var(--font-mono);
    padding: 1px 5px;
    border-radius: 5px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #d4d4d8;
    flex-shrink: 0;
  }

  .chev-ico {
    width: 11px;
    height: 11px;
    color: #9ca3af;
    flex-shrink: 0;
  }

  .live-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #22c55e;
    flex-shrink: 0;
  }

  .drop-menu {
    position: absolute;
    top: 36px;
    left: 0;
    z-index: 60;
    width: 214px;
    padding: 6px;
    border-radius: 11px;
    background: rgba(28, 29, 34, 0.97);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 18px 42px rgba(0, 0, 0, 0.55);
    backdrop-filter: blur(18px);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .drop-menu.drop-up {
    top: auto;
    bottom: 40px;
    left: auto;
    right: 0;
    width: 224px;
  }

  .drop-item {
    width: 100%;
    padding: 6px 9px;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: #d4d4d8;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 12px;
    text-align: left;
  }

  .drop-item:hover {
    background: rgba(255, 255, 255, 0.08);
    color: #ffffff;
  }

  .drop-item-left {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .drop-item-left svg {
    width: 14px;
    height: 14px;
    color: #9ca3af;
  }

  .drop-kbd {
    font-size: 10.5px;
    font-family: var(--font-mono);
    color: #9ca3af;
  }

  .drop-sep {
    height: 1px;
    background: rgba(255, 255, 255, 0.08);
    margin: 4px 2px;
  }

  .banner.err {
    padding: 6px 12px;
    background: #27282d;
    border-bottom: 1px solid rgba(255, 255, 255, 0.14);
    color: #fca5a5;
    font-size: 12px;
    display: flex;
    justify-content: space-between;
    align-items: center;
  }

  .banner-x {
    width: 22px;
    height: 22px;
    padding: 0;
    border: none;
    background: transparent;
    color: #e4e4e7;
  }

  .tag {
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 5px;
    padding: 1px 6px;
    font-size: 10px;
    font-family: var(--font-mono);
    background: #25262b;
    color: #d4d4d8;
    flex-shrink: 0;
  }

  .work-body {
    flex: 1;
    min-height: 0;
    display: flex;
    position: relative;
    overflow: hidden;
  }

  .work-canvas-wrap {
    flex: 1;
    min-width: 0;
    min-height: 0;
    position: relative;
    display: flex;
    overflow: hidden;
  }

  .work-stage {
    flex: 1;
    min-width: 0;
    min-height: 0;
    position: relative;
    overflow: hidden;
    background: #131418;
    user-select: none;
    touch-action: none;
  }

  .work-stage.eraser-cursor {
    cursor: none;
  }

  .work-stage.ink-cursor {
    cursor: crosshair;
  }

  .work-stage.pan-cursor {
    cursor: grabbing;
  }

  .work-canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    display: block;
    pointer-events: none;
  }

  .dom-world {
    position: absolute;
    left: 0;
    top: 0;
    transform-origin: 0 0;
  }

  .work-card {
    position: absolute;
    background: rgba(30, 31, 36, 0.96);
    color: #f4f4f6;
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 11px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.38);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    contain: layout style paint;
  }

  .work-card.light-card {
    color: #18191e;
    border-color: rgba(0, 0, 0, 0.16);
  }

  .work-card.light-card .card-head {
    border-bottom-color: rgba(0, 0, 0, 0.1);
  }

  .work-card.light-card .kind-pill {
    background: rgba(0, 0, 0, 0.07);
    border-color: rgba(0, 0, 0, 0.14);
    color: #3f3f46;
  }

  .work-card.light-card input,
  .work-card.light-card textarea {
    color: #18191e;
    background: rgba(255, 255, 255, 0.55);
    border-color: rgba(0, 0, 0, 0.18);
  }

  .work-card.kind-folder {
    background: rgba(24, 25, 30, 0.52);
    border: 1.5px dashed rgba(255, 255, 255, 0.18);
    box-shadow: none;
  }

  .work-card.selected {
    border-color: rgba(255, 255, 255, 0.88);
    box-shadow:
      0 0 0 1.5px rgba(255, 255, 255, 0.88),
      0 16px 40px rgba(0, 0, 0, 0.5);
  }

  .work-card.editing {
    border-color: #60a5fa;
    box-shadow:
      0 0 0 2px #60a5fa,
      0 16px 40px rgba(0, 0, 0, 0.5);
    user-select: text;
  }

  .work-card.wire-target {
    border-color: #60a5fa;
    box-shadow: 0 0 0 2.5px #60a5fa;
  }

  .work-card.locked {
    border-style: dotted;
    opacity: 0.92;
  }

  .card-head {
    height: 32px;
    padding: 0 10px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.07);
    display: flex;
    align-items: center;
    gap: 7px;
    flex-shrink: 0;
    font-size: 12px;
  }

  .kind-pill {
    font-size: 9.5px;
    font-family: var(--font-mono);
    font-weight: 600;
    letter-spacing: 0.04em;
    padding: 2px 6px;
    border-radius: 5px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #d4d4d8;
    flex-shrink: 0;
  }

  .card-title {
    flex: 1;
    min-width: 0;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .card-title-input {
    flex: 1;
    min-width: 0;
    height: 22px;
    padding: 0 6px;
    border-radius: 6px;
    font-size: 12px;
  }

  .card-head-actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .lock-mark {
    font-size: 10px;
    font-family: var(--font-mono);
    font-weight: 700;
    padding: 1px 5px;
    border: 1px solid currentColor;
    border-radius: 4px;
    opacity: 0.8;
  }

  .card-body {
    flex: 1;
    min-height: 0;
    padding: 9px 10px;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12.5px;
  }

  .swatch-row {
    display: flex;
    gap: 5px;
    flex-shrink: 0;
  }

  .mini-swatch {
    width: 15px;
    height: 15px;
    padding: 0;
    border-radius: 50%;
    border: 1px solid rgba(255, 255, 255, 0.25);
  }

  .mini-swatch.active {
    outline: 2px solid #60a5fa;
    outline-offset: 1px;
  }

  .postit-textarea {
    flex: 1;
    min-height: 70px;
    width: 100%;
    resize: none;
    font-size: 12.5px;
    padding: 6px;
    border-radius: 7px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.12);
    font-family: inherit;
  }

  .postit-read {
    white-space: pre-wrap;
    word-break: break-word;
    line-height: 1.48;
  }

  .work-card.kind-text_box {
    border-radius: 8px;
    border-color: rgba(255, 255, 255, 0.14);
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.28);
  }

  .work-card.kind-text_box.light-card {
    border-color: rgba(0, 0, 0, 0.14);
  }

  .work-card.kind-text_box.transparent-box {
    border-color: transparent;
    box-shadow: none;
  }

  .work-card.kind-text_box.transparent-box:hover {
    border-color: rgba(255, 255, 255, 0.22);
  }

  .work-card.kind-text_box.transparent-box.selected,
  .work-card.kind-text_box.transparent-box.editing {
    border-color: rgba(255, 255, 255, 0.55);
  }

  .textbox-wrap {
    flex: 1;
    min-height: 0;
    width: 100%;
    height: 100%;
    padding: 8px 10px;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
  }

  .textbox-wrap.transparent {
    background: transparent;
  }

  .textbox-editor {
    flex: 1;
    width: 100%;
    height: 100%;
    min-height: 36px;
    padding: 0;
    margin: 0;
    border: none;
    outline: none;
    background: transparent;
    resize: none;
    line-height: 1.38;
  }

  .textbox-read {
    width: 100%;
    height: 100%;
    white-space: pre-wrap;
    word-break: break-word;
    line-height: 1.38;
    overflow: hidden;
  }

  .textbox-read.placeholder {
    opacity: 0.45;
    font-size: 13px !important;
  }

  .check-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .check-list li {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12.5px;
  }

  .check-list li.checked span {
    text-decoration: line-through;
    opacity: 0.55;
  }

  .check-text-input {
    flex: 1;
    min-width: 0;
    height: 24px;
    padding: 0 6px;
    border-radius: 6px;
    font-size: 11.5px;
  }

  .inline-add {
    display: flex;
    gap: 4px;
    margin-top: auto;
  }

  .inline-add input {
    flex: 1;
    min-width: 0;
    height: 24px;
    padding: 0 7px;
    border-radius: 6px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.12);
    font-size: 11.5px;
  }

  .table-wrap {
    flex: 1;
    overflow: auto;
  }

  .table-wrap table {
    width: 100%;
    border-collapse: collapse;
    font-size: 11.5px;
  }

  .table-wrap th,
  .table-wrap td {
    border: 1px solid rgba(255, 255, 255, 0.1);
    padding: 4px 6px;
    text-align: left;
  }

  .table-wrap th {
    background: rgba(255, 255, 255, 0.05);
    font-weight: 600;
  }

  .cell-input {
    width: 100%;
    min-width: 36px;
    height: 22px;
    padding: 0 4px;
    border-radius: 4px;
    font-size: 11px;
  }

  .table-controls {
    display: flex;
    gap: 4px;
    flex-wrap: wrap;
  }

  .cal-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 12px;
    font-weight: 600;
  }

  .cal-grid {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    gap: 2px;
    text-align: center;
    font-size: 10.5px;
    font-family: var(--font-mono);
  }

  .cal-wd {
    opacity: 0.55;
    padding: 2px 0;
    font-size: 10px;
  }

  .cal-day {
    padding: 3px 0;
    font-size: 10.5px;
    border-radius: 5px;
    border: 1px solid transparent;
    background: transparent;
    color: inherit;
  }

  .cal-day.has-event {
    background: #ffffff;
    color: #18191e;
    font-weight: 700;
  }

  .cal-day.picked {
    border-color: #60a5fa;
  }

  .cal-events {
    list-style: none;
    margin: 2px 0 0;
    padding: 6px 0 0;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 11.5px;
  }

  .cal-events li {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 5px;
  }

  .field-input {
    width: 100%;
    height: 26px;
    padding: 0 7px;
    border-radius: 6px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.12);
    font-size: 11.5px;
  }

  .link-url,
  .note-path {
    font-family: var(--font-mono);
    font-size: 11px;
    color: #93c5fd;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .link-desc {
    font-size: 11.5px;
    color: #a1a1aa;
  }

  .action-btn {
    margin-top: auto;
    align-self: flex-start;
    padding: 4px 9px !important;
    border-radius: 7px !important;
    font-size: 11.5px !important;
    font-family: var(--font-sans) !important;
  }

  .photo-frame {
    flex: 1;
    min-height: 60px;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    background: #141519;
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 7px;
  }

  .photo-frame img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    pointer-events: none;
  }

  .photo-caption {
    font-size: 11.5px;
    opacity: 0.8;
    text-align: center;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .folder-body {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
  }

  .muted {
    font-size: 11.5px;
    color: #9ca3af;
  }

  .mini-btn {
    padding: 2px 7px;
    border-radius: 6px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #e4e4e7;
    font-size: 10.5px;
    font-family: var(--font-mono);
    line-height: 1.4;
  }

  .mini-btn:hover {
    background: #33353e;
    border-color: rgba(255, 255, 255, 0.24);
    color: #ffffff;
  }

  .resize-handle {
    position: absolute;
    right: 4px;
    bottom: 4px;
    width: 11px;
    height: 11px;
    cursor: nwse-resize;
    border-right: 2px solid rgba(255, 255, 255, 0.72);
    border-bottom: 2px solid rgba(255, 255, 255, 0.72);
    border-bottom-right-radius: 3px;
  }

  /* Floating Top-Left Mode / Status Toast */
  .board-toast {
    position: absolute;
    top: 12px;
    left: 14px;
    z-index: 25;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 5px 10px;
    border-radius: 9px;
    background: rgba(28, 29, 34, 0.92);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 10px 26px rgba(0, 0, 0, 0.4);
    backdrop-filter: blur(14px);
    font-size: 11.5px;
    color: #d4d4d8;
    pointer-events: none;
  }

  .toast-p2p {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-family: var(--font-mono);
    font-size: 11px;
    color: #bbf7d0;
  }

  .toast-mode {
    color: #ffffff;
    font-weight: 500;
  }

  /* Zero-Collision Bottom Overlay Row: Creation Dock + Board HUD */
  .work-bottom-bar {
    position: absolute;
    left: 16px;
    right: 16px;
    bottom: 14px;
    z-index: 28;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    pointer-events: none;
  }

  .work-bottom-spacer {
    flex: 1 1 0;
    min-width: 0;
  }

  .work-dock {
    pointer-events: auto;
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 4px 5px;
    border-radius: 12px;
    background: rgba(28, 29, 34, 0.94);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.52);
    backdrop-filter: blur(18px);
    flex-shrink: 0;
  }

  .dock-btn {
    height: 30px;
    padding: 0 8px;
    border-radius: 8px;
    background: transparent;
    border: 1px solid transparent;
    color: #d4d4d8;
    font-size: 11.5px;
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    white-space: nowrap;
    transition: background 110ms ease, color 110ms ease, border-color 110ms ease;
  }

  .dock-btn svg {
    width: 14px;
    height: 14px;
    color: #ffffff;
    opacity: 0.88;
  }

  .dock-btn:hover,
  .dock-btn.active {
    background: #27282d;
    border-color: rgba(255, 255, 255, 0.14);
    color: #ffffff;
  }

  .dock-sep {
    width: 1px;
    height: 18px;
    background: rgba(255, 255, 255, 0.1);
    margin: 0 2px;
  }

  .work-hud-wrap {
    flex: 1 1 0;
    min-width: 0;
    display: flex;
    justify-content: flex-end;
  }

  .canvas-hud {
    pointer-events: auto;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 4px 6px;
    border-radius: 10px;
    background: rgba(28, 29, 34, 0.9);
    border: 1px solid rgba(255, 255, 255, 0.12);
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.4);
    backdrop-filter: blur(14px);
    font-size: 11.5px;
    color: #d4d4d8;
    white-space: nowrap;
    flex-shrink: 0;
  }

  .hud-mono {
    font-family: var(--font-mono);
    font-size: 11px;
    padding: 0 6px;
    color: #d4d4d8;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .hud-btn {
    height: 24px;
    min-width: 24px;
    padding: 0 6px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: #d4d4d8;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    font-family: var(--font-mono);
    font-size: 11px;
  }

  .hud-btn:hover,
  .hud-btn.active {
    background: rgba(255, 255, 255, 0.12);
    color: #ffffff;
  }

  .hud-sep {
    width: 1px;
    height: 14px;
    background: rgba(255, 255, 255, 0.12);
    margin: 0 2px;
  }

  .hints-popover {
    position: absolute;
    right: 16px;
    bottom: 54px;
    z-index: 45;
    width: 274px;
    padding: 10px 12px;
    border-radius: 11px;
    background: rgba(28, 29, 34, 0.96);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 16px 38px rgba(0, 0, 0, 0.52);
    backdrop-filter: blur(16px);
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 11.5px;
  }

  .hints-title {
    font-weight: 600;
    color: #ffffff;
    margin-bottom: 2px;
  }

  .hint-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
    color: #d4d4d8;
  }

  .hint-key {
    font-family: var(--font-mono);
    font-size: 10.5px;
    padding: 2px 6px;
    border-radius: 5px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #ffffff;
  }

  /* Redesigned Layer Inspector Drawer */
  .layer-drawer {
    width: 278px;
    flex-shrink: 0;
    border-left: 1px solid rgba(255, 255, 255, 0.1);
    background: rgba(28, 29, 34, 0.96);
    backdrop-filter: blur(18px);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .drawer-head {
    height: 44px;
    padding: 0 12px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: 13px;
    flex-shrink: 0;
  }

  .drawer-title {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }

  .drawer-close {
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

  .drawer-close svg {
    width: 13px;
    height: 13px;
  }

  .drawer-close:hover {
    background: rgba(255, 255, 255, 0.08);
    border-color: rgba(255, 255, 255, 0.12);
    color: #ffffff;
  }

  .drawer-empty {
    padding: 12px;
    font-size: 12px;
    color: #9ca3af;
    margin: 0;
  }

  .layer-list {
    list-style: none;
    margin: 0;
    padding: 10px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .layer-list li {
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 9px;
    background: #25262b;
    padding: 6px 8px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .layer-list li.selected {
    background: #2d2f38;
    border-color: rgba(255, 255, 255, 0.28);
  }

  .layer-select {
    flex: 1;
    min-width: 0;
    padding: 2px 0;
    border: none;
    background: transparent;
    color: #f4f4f6;
    display: flex;
    align-items: center;
    gap: 7px;
    text-align: left;
    font-size: 12px;
  }

  .layer-select:hover {
    background: transparent;
    border-color: transparent;
  }

  .layer-name {
    flex: 1;
    min-width: 0;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .layer-actions {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    flex-shrink: 0;
  }

  .layer-ico {
    width: 24px;
    height: 24px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: #9ca3af;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .layer-ico svg {
    width: 13px;
    height: 13px;
  }

  .layer-ico:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.1);
    color: #ffffff;
  }

  .layer-ico.on {
    color: #ffffff;
  }

  .layer-ico.danger:hover:not(:disabled) {
    background: rgba(220, 38, 38, 0.24);
    color: #fca5a5;
  }

  .layer-ico:disabled {
    opacity: 0.3;
    cursor: not-allowed;
  }

  .ctx-menu {
    position: fixed;
    z-index: 60;
    min-width: 204px;
    background: rgba(28, 29, 34, 0.97);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 10px;
    box-shadow: 0 16px 38px rgba(0, 0, 0, 0.55);
    backdrop-filter: blur(16px);
    padding: 5px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .ctx-menu button {
    text-align: left;
    font-size: 12px;
    padding: 6px 9px;
    border: none;
    border-radius: 7px;
  }

  .ctx-sep {
    height: 1px;
    background: rgba(255, 255, 255, 0.08);
    margin: 3px 2px;
  }

  .ai-drawer {
    width: 304px;
    flex-shrink: 0;
    border-left: 1px solid rgba(255, 255, 255, 0.1);
    background: rgba(28, 29, 34, 0.96);
    backdrop-filter: blur(18px);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .ai-head-title {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .ai-head-title .tag {
    max-width: 150px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ai-head-btns {
    display: flex;
    gap: 4px;
  }

  .ai-feed {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .ai-chips {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 0 4px;
  }

  .ai-chips button {
    text-align: left;
    padding: 6px 8px;
  }

  .ai-bubble {
    padding: 8px 10px;
    border-radius: 9px;
    font-size: 12px;
    line-height: 1.45;
    border: 1px solid rgba(255, 255, 255, 0.08);
    user-select: text;
  }

  .ai-bubble.user {
    background: #2e3039;
    color: #ffffff;
    border-color: rgba(255, 255, 255, 0.16);
    align-self: flex-end;
    max-width: 90%;
  }

  .ai-bubble.assistant {
    background: #1b1c21;
    color: #f4f4f6;
    align-self: flex-start;
    max-width: 96%;
  }

  .ai-bubble-text {
    white-space: pre-wrap;
    word-break: break-word;
  }

  .ai-action-list {
    margin-top: 6px;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .ai-action-pill {
    font-family: var(--font-mono);
    font-size: 10px;
    padding: 2px 6px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 5px;
    background: #25262b;
  }

  .ai-composer {
    padding: 8px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    gap: 6px;
    align-items: flex-end;
  }

  .ai-composer textarea {
    flex: 1;
    min-width: 0;
    resize: none;
    font-size: 12px;
    padding: 6px 8px;
    border-radius: 8px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.12);
    font-family: inherit;
  }

  .ai-composer button {
    padding: 6px 11px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 600;
  }
</style>
