<script lang="ts">
  import { onDestroy, onMount, untrack } from "svelte";
  import {
    noteAddPage,
    noteClearSelection,
    noteCommitStroke,
    noteCutSelection,
    noteDeleteText,
    noteEraseAt,
    noteExportPdf,
    noteGetState,
    noteImportPdf,
    noteLassoSelect,
    noteNewBlank,
    noteOpenFile,
    noteRedo,
    noteRenderPdfPage,
    noteSaveFile,
    noteSetTool,
    noteTranslateSelection,
    noteUndo,
    noteUpsertText,
    onNoteDelta,
    onNoteStatus,
    onP2pStateChanged,
    p2pGetStatus,
    workNewBoard,
  } from "../lib/api";
  import ColorWheelPopover from "../components/ColorWheelPopover.svelte";
  import NoteFriendDrawer from "../components/NoteFriendDrawer.svelte";
  import TextContextMenu, { type TextStylePatch } from "../components/TextContextMenu.svelte";
  import { resolveTextFontCss } from "../lib/keybinds";
  import { shell } from "../lib/stores/shell.svelte";
  import WorkBoard from "./WorkBoard.svelte";
  import type {
    EntityId,
    InkStroke,
    NoteDeltaPatch,
    NotePage,
    NoteStateSnapshot,
    NoteTextItem,
    P2pRoomSnapshot,
    PenKind,
    Point2D,
    Rect2D,
    StrokePoint,
  } from "../lib/types";

  const PAGE_GAP = 24;
  const DRAG_THRESHOLD_PX = 5;
  const MAX_CLIENT_BITMAPS = 6;
  const ABSOLUTE_MIN_ZOOM = 0.45;
  const MAX_ZOOM = 4.0;
  const LASSO_BOX_PAD = 4;

  const COLOR_SLOTS_KEY = "meitnerium_note_color_slots_v1";
  const DEFAULT_COLOR_SLOTS = [
    "#111111",
    "#1d4ed8",
    "#dc2626",
    "#15803d",
    "#facc15",
    "#7c3aed",
    "#ea580c",
    "#ffffff",
  ];

  const WIDTH_SLOTS_KEY = "meitnerium_note_width_slots_v1";
  const DEFAULT_WIDTH_SLOTS = [1.5, 2.5, 5, 14];

  const ERASER_PREFS_KEY = "meitnerium_note_eraser_v1";
  const ERASER_SIZE_PRESETS = [10, 16, 28, 44];
  type EraserMode = "partial" | "stroke";

  function loadColorSlots(): string[] {
    try {
      const raw = localStorage.getItem(COLOR_SLOTS_KEY);
      if (raw) {
        const parsed = JSON.parse(raw);
        if (
          Array.isArray(parsed) &&
          parsed.length === DEFAULT_COLOR_SLOTS.length &&
          parsed.every((c) => typeof c === "string" && /^#[0-9a-fA-F]{6}$/.test(c))
        ) {
          return parsed;
        }
      }
    } catch {
      // ignore storage errors
    }
    return [...DEFAULT_COLOR_SLOTS];
  }

  function saveColorSlots(slots: string[]) {
    try {
      localStorage.setItem(COLOR_SLOTS_KEY, JSON.stringify(slots));
    } catch {
      // ignore storage errors
    }
  }

  function loadWidthSlots(): number[] {
    try {
      const raw = localStorage.getItem(WIDTH_SLOTS_KEY);
      if (raw) {
        const parsed = JSON.parse(raw);
        if (
          Array.isArray(parsed) &&
          parsed.length === DEFAULT_WIDTH_SLOTS.length &&
          parsed.every((n) => typeof n === "number" && Number.isFinite(n) && n >= 0.5 && n <= 48)
        ) {
          return parsed;
        }
      }
    } catch {
      // ignore storage errors
    }
    return [...DEFAULT_WIDTH_SLOTS];
  }

  function saveWidthSlots(slots: number[]) {
    try {
      localStorage.setItem(WIDTH_SLOTS_KEY, JSON.stringify(slots));
    } catch {
      // ignore storage errors
    }
  }

  function loadEraserPrefs(): { radius: number; mode: EraserMode } {
    try {
      const raw = localStorage.getItem(ERASER_PREFS_KEY);
      if (raw) {
        const parsed = JSON.parse(raw);
        const radius =
          typeof parsed?.radius === "number" && Number.isFinite(parsed.radius)
            ? Math.min(64, Math.max(6, Math.round(parsed.radius)))
            : 16;
        const mode: EraserMode = parsed?.mode === "stroke" ? "stroke" : "partial";
        return { radius, mode };
      }
    } catch {
      // ignore storage errors
    }
    return { radius: 16, mode: "partial" };
  }

  function saveEraserPrefs(radius: number, mode: EraserMode) {
    try {
      localStorage.setItem(ERASER_PREFS_KEY, JSON.stringify({ radius, mode }));
    } catch {
      // ignore storage errors
    }
  }

  function formatWidthLabel(w: number): string {
    const rounded = Math.round(w * 10) / 10;
    return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(1);
  }

  const initialEraser = loadEraserPrefs();

  type SubMode = "note" | "work";
  type PaperKind = "ruled" | "grid" | "dotted" | "blank";

  interface PageLayout {
    page: NotePage;
    worldX: number;
    worldY: number;
    width: number;
    height: number;
  }

  interface CachedBitmap {
    key: string;
    docGen: number;
    pdfPageIndex: number;
    widthBucket: number;
    bitmap: ImageBitmap;
  }

  let subMode = $state<SubMode>("note");
  let note = $state.raw<NoteStateSnapshot | null>(null);
  let paperKind = $state<PaperKind>("ruled");
  let eraserActive = $state(false);
  let penPresets: Record<PenKind, { color: string; width: number }> = {
    ballpoint: { color: "#111111", width: 2.5 },
    fountain: { color: "#111111", width: 2.5 },
    highlighter: { color: "#facc15", width: 14 },
  };
  let busyMessage = $state<string | null>(null);
  let statusNotice = $state<string | null>(null);
  let localError = $state<string | null>(null);
  let unlistenStatus: (() => void) | null = null;
  let unlistenDelta: (() => void) | null = null;
  let unlistenP2p: (() => void) | null = null;
  let showFriends = $state(false);
  let workDirty = $state(false);
  let colorSlots = $state<string[]>(loadColorSlots());
  let activeColorSlot = $state(0);
  let colorWheelOpen = $state(false);
  let widthSlots = $state<number[]>(loadWidthSlots());
  let activeWidthSlot = $state(1);
  let widthPopoverOpen = $state(false);
  let eraserRadius = $state(initialEraser.radius);
  let eraserMode = $state<EraserMode>(initialEraser.mode);
  let eraserPopoverOpen = $state(false);
  let fileMenuOpen = $state(false);
  let showHints = $state(false);
  let scrollThumbPct = $state(100);
  let scrollTopPct = $state(0);
  let scrollTrackEl = $state<HTMLDivElement | undefined>(undefined);
  let scrollDrag: { startY: number; startPanY: number; minPanY: number; maxPanY: number; trackRange: number } | null =
    null;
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
  const isNoteReadOnly = $derived(
    p2pRoom.active && p2pRoom.doc_kind === "note" && p2pRoom.my_role === "view_only",
  );
  const hasUnsavedWorkspace = $derived(Boolean(note?.dirty || workDirty));
  let contextMenu = $state<{
    x: number;
    y: number;
    pageId: EntityId | null;
    pagePt: Point2D | null;
  } | null>(null);
  let textContextMenu = $state<{ x: number; y: number; textId: EntityId } | null>(null);
  let selectedTextId = $state<EntityId | null>(null);
  let editingTextId = $state<EntityId | null>(null);
  let editingTextDraft = $state("");
  let textWorldEl = $state<HTMLDivElement | undefined>(undefined);
  let pageLayoutMap = $state.raw<
    Record<EntityId, { worldX: number; worldY: number; width: number; height: number }>
  >({});
  let textDrag = $state.raw<{
    id: EntityId;
    pageId: EntityId;
    startScreenX: number;
    startScreenY: number;
    origX: number;
    origY: number;
    curX: number;
    curY: number;
    moved: boolean;
  } | null>(null);
  let textResize = $state.raw<{
    id: EntityId;
    startScreenX: number;
    origWidth: number;
    curWidth: number;
  } | null>(null);
  let zoomDisplay = $state(100);
  let currentPageNum = $state(1);

  const activeContextText = $derived.by(() => {
    if (!textContextMenu || !note) return null;
    return note.texts.find((t) => t.id === textContextMenu!.textId) ?? null;
  });

  const visibleTextItems = $derived.by(() => {
    if (!note) return [];
    const out: {
      item: NoteTextItem;
      left: number;
      top: number;
      width: number;
      isSelected: boolean;
      isEditing: boolean;
    }[] = [];
    for (const item of note.texts) {
      const layout = pageLayoutMap[item.page_id];
      if (!layout) continue;
      const posX = textDrag?.id === item.id ? textDrag.curX : item.x;
      const posY = textDrag?.id === item.id ? textDrag.curY : item.y;
      const boxW = textResize?.id === item.id ? textResize.curWidth : item.width;
      out.push({
        item,
        left: layout.worldX + posX,
        top: layout.worldY + posY,
        width: boxW,
        isSelected: selectedTextId === item.id,
        isEditing: editingTextId === item.id,
      });
    }
    return out;
  });

  // Canvas & camera state (non-reactive hot-path vars for 60–120fps Canvas 2D rendering)
  let stageEl = $state<HTMLDivElement | undefined>(undefined);
  let canvasEl = $state<HTMLCanvasElement | undefined>(undefined);
  let canvasW = 800;
  let canvasH = 600;
  let dpr = 1;
  let panX = 0;
  let panY = 24;
  let zoom = 1.0;

  let layouts: PageLayout[] = [];
  let cachedStrokesByPage = new Map<EntityId, InkStroke[]>();
  let dirtyRender = true;
  let rafId: number | null = null;
  let disposed = false;

  // Client-side bounded LRU of GPU-ready PDF ImageBitmaps
  const pdfBitmaps = new Map<string, CachedBitmap>();
  const inflightPdf = new Set<string>();
  let lastBitmapDocGen = 0;

  // Optimistic live stroke / lasso / drag / pan / eraser pointer state
  let liveStroke: {
    pageId: EntityId;
    pen: PenKind;
    color: string;
    width: number;
    opacity: number;
    points: StrokePoint[];
  } | null = null;

  let activeLasso: { pageId: EntityId; points: Point2D[] } | null = null;
  let selectionDrag: {
    pageId: EntityId;
    startPagePt: Point2D;
    dx: number;
    dy: number;
  } | null = null;

  let rightPointer:
    | { mode: "pending"; startX: number; startY: number }
    | { mode: "pan"; lastX: number; lastY: number }
    | null = null;

  let erasingPointer = false;
  let lastEraseTime = 0;
  let eraseInFlight = false;
  let eraseSessionSeq = 0;
  let activeEraseSessionId = 0;
  let lastErasePageId: EntityId | null = null;
  let lastErasePagePt: Point2D | null = null;
  let pendingEraseTarget: { pageId: EntityId; fromPt: Point2D; toPt: Point2D } | null = null;
  let hoverPos: Point2D | null = null;
  let cursorMode = $state<"draw" | "eraser" | "lasso-outside" | "lasso-move">("draw");

  function computeMinZoom(): number {
    const widest = layouts.reduce((acc, l) => Math.max(acc, l.width), 595);
    const dynamicMin = (canvasW * 0.45) / Math.max(1, widest);
    return Math.max(ABSOLUTE_MIN_ZOOM, Math.min(0.65, dynamicMin));
  }

  function clampCamera() {
    const minZoom = computeMinZoom();
    if (zoom < minZoom) {
      zoom = minZoom;
    } else if (zoom > MAX_ZOOM) {
      zoom = MAX_ZOOM;
    }
    zoomDisplay = Math.round(zoom * 100);

    if (layouts.length === 0) {
      panX = 0;
      panY = 24;
      return;
    }

    const widest = layouts.reduce((acc, l) => Math.max(acc, l.width), 595);
    const last = layouts[layouts.length - 1];
    const totalWorldH = last.worldY + last.height;

    const padX = Math.min(80, canvasW * 0.15);
    const halfScaledW = (widest * zoom) / 2;
    const maxPanX = Math.abs(halfScaledW - (canvasW / 2 - padX));
    panX = Math.min(maxPanX, Math.max(-maxPanX, panX));

    const padY = Math.min(96, canvasH * 0.15);
    const topLimit = padY;
    const bottomLimit = canvasH - padY - totalWorldH * zoom;
    const minPanY = Math.min(topLimit, bottomLimit);
    const maxPanY = Math.max(topLimit, bottomLimit);
    panY = Math.min(maxPanY, Math.max(minPanY, panY));
    updateScrollbarMetrics(minPanY, maxPanY, totalWorldH * zoom + padY * 2);
  }

  function computePanYBounds(): { minPanY: number; maxPanY: number; totalPx: number } {
    if (layouts.length === 0) {
      return { minPanY: 24, maxPanY: 24, totalPx: canvasH };
    }
    const last = layouts[layouts.length - 1];
    const totalWorldH = last.worldY + last.height;
    const padY = Math.min(96, canvasH * 0.15);
    const topLimit = padY;
    const bottomLimit = canvasH - padY - totalWorldH * zoom;
    return {
      minPanY: Math.min(topLimit, bottomLimit),
      maxPanY: Math.max(topLimit, bottomLimit),
      totalPx: totalWorldH * zoom + padY * 2,
    };
  }

  function updateScrollbarMetrics(minPanY: number, maxPanY: number, totalPx: number) {
    const range = maxPanY - minPanY;
    if (range <= 1 || totalPx <= canvasH) {
      scrollThumbPct = 100;
      scrollTopPct = 0;
      return;
    }
    const thumb = Math.min(100, Math.max(10, (canvasH / totalPx) * 100));
    const progress = (maxPanY - panY) / range;
    scrollThumbPct = thumb;
    scrollTopPct = Math.min(100 - thumb, Math.max(0, progress * (100 - thumb)));
  }

  function handleScrollTrackPointerDown(e: PointerEvent) {
    if (!scrollTrackEl) return;
    e.preventDefault();
    e.stopPropagation();
    const { minPanY, maxPanY } = computePanYBounds();
    const range = maxPanY - minPanY;
    if (range <= 1) return;

    const rect = scrollTrackEl.getBoundingClientRect();
    const thumbPx = (scrollThumbPct / 100) * rect.height;
    const trackRange = Math.max(1, rect.height - thumbPx);
    const thumbTopPx = (scrollTopPct / 100) * rect.height;
    const localY = e.clientY - rect.top;

    if (localY < thumbTopPx || localY > thumbTopPx + thumbPx) {
      const targetProgress = Math.min(1, Math.max(0, (localY - thumbPx / 2) / trackRange));
      panY = maxPanY - targetProgress * range;
      clampCamera();
      scheduleRender();
    }

    scrollTrackEl.setPointerCapture(e.pointerId);
    scrollDrag = {
      startY: e.clientY,
      startPanY: panY,
      minPanY,
      maxPanY,
      trackRange,
    };
  }

  function handleScrollTrackPointerMove(e: PointerEvent) {
    if (!scrollDrag) return;
    const dy = e.clientY - scrollDrag.startY;
    const range = scrollDrag.maxPanY - scrollDrag.minPanY;
    panY = scrollDrag.startPanY - (dy / scrollDrag.trackRange) * range;
    clampCamera();
    scheduleRender();
  }

  function handleScrollTrackPointerUp(e: PointerEvent) {
    if (!scrollDrag) return;
    scrollDrag = null;
    if (scrollTrackEl?.hasPointerCapture(e.pointerId)) {
      scrollTrackEl.releasePointerCapture(e.pointerId);
    }
  }

  function pageOwnsSelection(pageId: EntityId): boolean {
    if (!note || note.selected_stroke_ids.length === 0) return false;
    const selectedSet = new Set(note.selected_stroke_ids);
    return note.strokes.some((s) => s.page_id === pageId && selectedSet.has(s.id));
  }

  function isPointInSelectionBox(sx: number, sy: number): { layout: PageLayout; pagePt: Point2D } | null {
    if (!note || !note.selection_bounds || note.selected_stroke_ids.length === 0) return null;
    const hit = hitTestPage(sx, sy);
    if (!hit || !pageOwnsSelection(hit.layout.page.id)) return null;
    const b = note.selection_bounds;
    const expanded: Rect2D = {
      x: b.x - LASSO_BOX_PAD,
      y: b.y - LASSO_BOX_PAD,
      width: b.width + LASSO_BOX_PAD * 2,
      height: b.height + LASSO_BOX_PAD * 2,
    };
    return rectContains(expanded, hit.pagePt) ? hit : null;
  }

  function updateCursorMode(pos: Point2D | null) {
    if (eraserActive) {
      cursorMode = "eraser";
    } else if (note && note.selected_stroke_ids.length > 0) {
      cursorMode = pos && isPointInSelectionBox(pos.x, pos.y) ? "lasso-move" : "lasso-outside";
    } else {
      cursorMode = "draw";
    }
  }

  function scheduleRender() {
    dirtyRender = true;
    if (rafId === null && !disposed) {
      rafId = requestAnimationFrame(renderFrame);
    }
  }

  function clearAllBitmaps() {
    for (const entry of pdfBitmaps.values()) {
      entry.bitmap.close();
    }
    pdfBitmaps.clear();
    inflightPdf.clear();
  }

  function evictExcessBitmaps() {
    while (pdfBitmaps.size > MAX_CLIENT_BITMAPS) {
      const oldestKey = pdfBitmaps.keys().next().value;
      if (oldestKey === undefined) break;
      const entry = pdfBitmaps.get(oldestKey);
      entry?.bitmap.close();
      pdfBitmaps.delete(oldestKey);
    }
  }

  function findBestBitmap(docGen: number, pdfPageIndex: number, desiredBucket: number): ImageBitmap | null {
    const exactKey = `${docGen}:${pdfPageIndex}:${desiredBucket}`;
    const exact = pdfBitmaps.get(exactKey);
    if (exact) {
      // Touch for LRU
      pdfBitmaps.delete(exactKey);
      pdfBitmaps.set(exactKey, exact);
      return exact.bitmap;
    }
    // Fallback to any existing resolution for the same page while new bucket renders
    for (const entry of pdfBitmaps.values()) {
      if (entry.docGen === docGen && entry.pdfPageIndex === pdfPageIndex) {
        return entry.bitmap;
      }
    }
    return null;
  }

  function quantizeWidth(px: number): number {
    const clamped = Math.min(2600, Math.max(200, Math.ceil(px)));
    return Math.min(2600, Math.max(200, Math.ceil(clamped / 128) * 128));
  }

  function requestPdfPage(docGen: number, pdfPageIndex: number, widthBucket: number) {
    const key = `${docGen}:${pdfPageIndex}:${widthBucket}`;
    if (pdfBitmaps.has(key) || inflightPdf.has(key)) return;
    inflightPdf.add(key);

    void noteRenderPdfPage(docGen, pdfPageIndex, widthBucket)
      .then(async (buf) => {
        if (disposed || !note || note.doc_generation !== docGen || buf.byteLength === 0) return;
        const blob = new Blob([buf], { type: "image/png" });
        const bitmap = await createImageBitmap(blob);
        if (disposed || !note || note.doc_generation !== docGen) {
          bitmap.close();
          return;
        }
        pdfBitmaps.set(key, { key, docGen, pdfPageIndex, widthBucket, bitmap });
        evictExcessBitmaps();
        scheduleRender();
      })
      .catch((err) => {
        if (!disposed) localError = String(err);
      })
      .finally(() => {
        inflightPdf.delete(key);
      });
  }

  function rebuildLayouts(pages: NotePage[]) {
    const next: PageLayout[] = [];
    const map: Record<EntityId, { worldX: number; worldY: number; width: number; height: number }> =
      {};
    let y = 0;
    for (const page of pages) {
      const entry = {
        page,
        worldX: -page.width / 2,
        worldY: y,
        width: page.width,
        height: page.height,
      };
      next.push(entry);
      map[page.id] = {
        worldX: entry.worldX,
        worldY: entry.worldY,
        width: entry.width,
        height: entry.height,
      };
      y += page.height + PAGE_GAP;
    }
    layouts = next;
    pageLayoutMap = map;
  }

  function rebuildStrokePageIndex(strokes: InkStroke[]) {
    const map = new Map<EntityId, InkStroke[]>();
    for (const s of strokes) {
      let arr = map.get(s.page_id);
      if (!arr) {
        arr = [];
        map.set(s.page_id, arr);
      }
      arr.push(s);
    }
    cachedStrokesByPage = map;
  }

  function applyDeltaPatch(patch: NoteDeltaPatch) {
    if (patch.full_snapshot) {
      applySnapshot(patch.full_snapshot);
      return;
    }
    if (!note || note.doc_generation !== patch.doc_generation) {
      void noteGetState().then((snap) => {
        if (!disposed) applySnapshot(snap);
      });
      return;
    }

    let pages = note.pages;
    let pagesChanged = false;
    if (patch.added_pages.length > 0) {
      const existingIds = new Set(pages.map((p) => p.id));
      const fresh = patch.added_pages.filter((p) => !existingIds.has(p.id));
      if (fresh.length > 0) {
        pages = [...pages, ...fresh];
        pagesChanged = true;
      }
    }

    let strokes = note.strokes;
    let strokesChanged = false;
    if (patch.removed_stroke_ids.length > 0 || patch.upserted_strokes.length > 0) {
      const removed = new Set(patch.removed_stroke_ids);
      const upsertedMap = new Map(patch.upserted_strokes.map((s) => [s.id, s]));
      const next: InkStroke[] = [];
      for (const s of strokes) {
        if (removed.has(s.id)) continue;
        const replacement = upsertedMap.get(s.id);
        if (replacement) {
          next.push(replacement);
          upsertedMap.delete(s.id);
        } else {
          next.push(s);
        }
      }
      for (const added of upsertedMap.values()) {
        next.push(added);
      }
      strokes = next;
      strokesChanged = true;
    }

    let texts = note.texts;
    if (patch.removed_text_ids.length > 0 || patch.upserted_texts.length > 0) {
      const removed = new Set(patch.removed_text_ids);
      const upsertedMap = new Map(patch.upserted_texts.map((t) => [t.id, t]));
      const next: NoteTextItem[] = [];
      for (const t of texts) {
        if (removed.has(t.id)) continue;
        const replacement = upsertedMap.get(t.id);
        if (replacement) {
          next.push(replacement);
          upsertedMap.delete(t.id);
        } else {
          next.push(t);
        }
      }
      for (const added of upsertedMap.values()) {
        next.push(added);
      }
      next.sort((a, b) => a.z_index - b.z_index || a.id.localeCompare(b.id));
      texts = next;
      if (selectedTextId && removed.has(selectedTextId)) selectedTextId = null;
      if (editingTextId && removed.has(editingTextId)) editingTextId = null;
      if (textContextMenu && removed.has(textContextMenu.textId)) textContextMenu = null;
    }

    const nextSelected =
      patch.selected_stroke_ids !== null ? patch.selected_stroke_ids : note.selected_stroke_ids;
    const nextBounds =
      patch.selection_bounds !== undefined ? patch.selection_bounds : note.selection_bounds;

    if (strokesChanged) {
      rebuildStrokePageIndex(strokes);
    }
    note = {
      ...note,
      dirty: patch.dirty,
      can_undo: patch.can_undo,
      can_redo: patch.can_redo,
      pages,
      strokes,
      texts,
      selected_stroke_ids: nextSelected,
      selection_bounds: nextBounds,
    };
    if (pagesChanged) {
      rebuildLayouts(pages);
      clampCamera();
    }
    updateCursorMode(hoverPos);
    scheduleRender();
  }

  function applySnapshot(snap: NoteStateSnapshot, resetCamera = false) {
    if (snap.doc_generation !== lastBitmapDocGen) {
      clearAllBitmaps();
      lastBitmapDocGen = snap.doc_generation;
      resetCamera = true;
      selectedTextId = null;
      editingTextId = null;
      textContextMenu = null;
    } else {
      if (selectedTextId && !snap.texts.some((t) => t.id === selectedTextId)) {
        selectedTextId = null;
      }
      if (editingTextId && !snap.texts.some((t) => t.id === editingTextId)) {
        editingTextId = null;
      }
      if (textContextMenu && !snap.texts.some((t) => t.id === textContextMenu!.textId)) {
        textContextMenu = null;
      }
    }
    rebuildStrokePageIndex(snap.strokes);
    note = snap;
    rebuildLayouts(snap.pages);
    if (resetCamera) {
      panX = 0;
      panY = 20;
      zoom = 1.0;
      currentPageNum = 1;
    }
    clampCamera();
    updateCursorMode(hoverPos);
    scheduleRender();
  }

  function screenToWorld(sx: number, sy: number): Point2D {
    return {
      x: (sx - panX - canvasW / 2) / zoom,
      y: (sy - panY) / zoom,
    };
  }

  function hitTestPage(sx: number, sy: number): { layout: PageLayout; pagePt: Point2D } | null {
    const w = screenToWorld(sx, sy);
    for (const layout of layouts) {
      if (
        w.x >= layout.worldX &&
        w.x <= layout.worldX + layout.width &&
        w.y >= layout.worldY &&
        w.y <= layout.worldY + layout.height
      ) {
        return {
          layout,
          pagePt: { x: w.x - layout.worldX, y: w.y - layout.worldY },
        };
      }
    }
    return null;
  }

  function rectContains(r: Rect2D, p: Point2D): boolean {
    return p.x >= r.x && p.x <= r.x + r.width && p.y >= r.y && p.y <= r.y + r.height;
  }

  function updateCurrentPageIndicator() {
    if (layouts.length === 0) return;
    const centerWorldY = (canvasH * 0.4 - panY) / zoom;
    for (let i = 0; i < layouts.length; i++) {
      const l = layouts[i];
      if (centerWorldY <= l.worldY + l.height + PAGE_GAP * 0.5) {
        currentPageNum = i + 1;
        return;
      }
    }
    currentPageNum = layouts.length;
  }

  function computeFountainSegmentWidths(points: StrokePoint[], baseWidth: number): number[] {
    const base = Math.max(0.5, baseWidth);
    const widths: number[] = [];
    let prevW = base;
    for (let i = 1; i < points.length; i++) {
      const dx = points[i].x - points[i - 1].x;
      const dy = points[i].y - points[i - 1].y;
      const dist = Math.hypot(dx, dy);
      const down = dist > 0.05 ? Math.max(0, dy / dist) : 0;
      const p = points[i].pressure;
      const pressureFactor =
        p > 0 && Math.abs(p - 0.5) > 0.04 && Math.abs(p - 0.6) > 0.04
          ? Math.min(1.3, Math.max(0.75, 0.7 + p * 0.6))
          : 1.0;
      const target = Math.max(0.5, base * (1.0 + 1.15 * Math.pow(down, 1.15)) * pressureFactor);
      const alpha = Math.min(0.58, Math.max(0.14, 1 - Math.exp(-dist / 5.5)));
      const curW = prevW + (target - prevW) * alpha;
      widths.push(curW);
      prevW = curW;
    }
    return widths;
  }

  function drawStrokePath(
    ctx: CanvasRenderingContext2D,
    points: StrokePoint[],
    pen: PenKind,
    color: string,
    width: number,
    opacity: number,
    offsetX = 0,
    offsetY = 0,
  ) {
    if (points.length === 0) return;
    ctx.save();
    ctx.lineCap = pen === "highlighter" ? "butt" : "round";
    ctx.lineJoin = "round";
    ctx.strokeStyle = color;
    ctx.fillStyle = color;
    ctx.globalAlpha = opacity;
    if (pen === "highlighter") {
      ctx.globalCompositeOperation = "multiply";
    }

    if (points.length === 1) {
      const p = points[0];
      ctx.beginPath();
      ctx.arc(p.x + offsetX, p.y + offsetY, Math.max(width * 0.5, 0.75), 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();
      return;
    }

    if (pen === "fountain") {
      const segWidths = computeFountainSegmentWidths(points, width);
      const base = Math.max(0.5, width);
      for (let i = 1; i < points.length; i++) {
        const prev = points[i - 1];
        const cur = points[i];
        const w0 = i === 1 ? base : segWidths[i - 2];
        const w1 = segWidths[i - 1];
        const dx = cur.x - prev.x;
        const dy = cur.y - prev.y;
        const dist = Math.hypot(dx, dy);
        const steps =
          dist > 3.5 && Math.abs(w1 - w0) > 0.08 ? Math.min(8, Math.ceil(dist / 3.5)) : 1;

        if (steps === 1) {
          ctx.lineWidth = w1;
          ctx.beginPath();
          ctx.moveTo(prev.x + offsetX, prev.y + offsetY);
          ctx.lineTo(cur.x + offsetX, cur.y + offsetY);
          ctx.stroke();
        } else {
          for (let s = 0; s < steps; s++) {
            const t0 = s / steps;
            const t1 = (s + 1) / steps;
            ctx.lineWidth = w0 + (w1 - w0) * ((t0 + t1) * 0.5);
            ctx.beginPath();
            ctx.moveTo(prev.x + dx * t0 + offsetX, prev.y + dy * t0 + offsetY);
            ctx.lineTo(prev.x + dx * t1 + offsetX, prev.y + dy * t1 + offsetY);
            ctx.stroke();
          }
        }
      }
      ctx.restore();
      return;
    }

    ctx.lineWidth = width;
    ctx.beginPath();
    ctx.moveTo(points[0].x + offsetX, points[0].y + offsetY);
    for (let i = 1; i < points.length - 1; i++) {
      const curr = points[i];
      const next = points[i + 1];
      const mx = (curr.x + next.x) * 0.5 + offsetX;
      const my = (curr.y + next.y) * 0.5 + offsetY;
      ctx.quadraticCurveTo(curr.x + offsetX, curr.y + offsetY, mx, my);
    }
    const last = points[points.length - 1];
    ctx.lineTo(last.x + offsetX, last.y + offsetY);
    ctx.stroke();
    ctx.restore();
  }

  function drawPaperPattern(ctx: CanvasRenderingContext2D, page: NotePage) {
    ctx.fillStyle = "#fafafa";
    ctx.fillRect(0, 0, page.width, page.height);

    const bg = page.background;
    if (bg.type === "ruled") {
      const step = Math.max(8, bg.spacing);
      ctx.strokeStyle = "#d8dce6";
      ctx.lineWidth = 1 / zoom;
      ctx.beginPath();
      for (let y = step; y < page.height; y += step) {
        ctx.moveTo(0, y);
        ctx.lineTo(page.width, y);
      }
      ctx.stroke();
    } else if (bg.type === "grid") {
      const step = Math.max(8, bg.spacing);
      ctx.strokeStyle = "#dfe3eb";
      ctx.lineWidth = 1 / zoom;
      ctx.beginPath();
      for (let x = step; x < page.width; x += step) {
        ctx.moveTo(x, 0);
        ctx.lineTo(x, page.height);
      }
      for (let y = step; y < page.height; y += step) {
        ctx.moveTo(0, y);
        ctx.lineTo(page.width, y);
      }
      ctx.stroke();
    } else if (bg.type === "dotted") {
      const step = Math.max(8, bg.spacing);
      ctx.fillStyle = "#b8bec9";
      const r = Math.max(0.8, 1.1 / zoom);
      for (let y = step; y < page.height; y += step) {
        for (let x = step; x < page.width; x += step) {
          ctx.fillRect(x - r, y - r, r * 2, r * 2);
        }
      }
    }
  }

  function renderFrame() {
    rafId = null;
    if (disposed || !canvasEl || !dirtyRender) return;
    dirtyRender = false;

    const ctx = canvasEl.getContext("2d");
    if (!ctx) return;

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = "#121317";
    ctx.fillRect(0, 0, canvasW, canvasH);

    if (textWorldEl) {
      textWorldEl.style.transform = `translate(${panX + canvasW / 2}px, ${panY}px) scale(${zoom})`;
    }

    if (!note) return;

    const visTop = screenToWorld(0, -160).y;
    const visBottom = screenToWorld(0, canvasH + 160).y;
    const selectedSet = new Set(note.selected_stroke_ids);
    const strokesByPage = cachedStrokesByPage;

    ctx.save();
    ctx.translate(panX + canvasW / 2, panY);
    ctx.scale(zoom, zoom);

    for (let i = 0; i < layouts.length; i++) {
      const layout = layouts[i];
      const isVisible = layout.worldY + layout.height >= visTop && layout.worldY <= visBottom;

      // Lazy prefetch ±1 page buffer for embedded PDF pages
      if (layout.page.background.type === "pdf_page") {
        const inBuffer =
          layout.worldY + layout.height >= visTop - layout.height &&
          layout.worldY <= visBottom + layout.height;
        if (inBuffer) {
          const bucket = quantizeWidth(layout.width * zoom * dpr);
          requestPdfPage(note.doc_generation, layout.page.background.pdf_page_index, bucket);
        }
      }

      if (!isVisible) continue;

      ctx.save();
      ctx.translate(layout.worldX, layout.worldY);

      // Page drop border & paper background
      if (layout.page.background.type === "pdf_page") {
        ctx.fillStyle = "#ffffff";
        ctx.fillRect(0, 0, layout.width, layout.height);
        const bucket = quantizeWidth(layout.width * zoom * dpr);
        const bmp = findBestBitmap(
          note.doc_generation,
          layout.page.background.pdf_page_index,
          bucket,
        );
        if (bmp) {
          ctx.drawImage(bmp, 0, 0, layout.width, layout.height);
        } else {
          ctx.fillStyle = "#888888";
          ctx.font = `${13 / zoom}px monospace`;
          ctx.fillText("Rendering PDF page...", 16, 28);
        }
      } else {
        drawPaperPattern(ctx, layout.page);
      }

      ctx.strokeStyle = "#333333";
      ctx.lineWidth = 1 / zoom;
      ctx.strokeRect(0, 0, layout.width, layout.height);

      // Clip strokes cleanly to page bounds
      ctx.beginPath();
      ctx.rect(0, 0, layout.width, layout.height);
      ctx.clip();

      const pageStrokes = strokesByPage.get(layout.page.id) ?? [];
      for (const s of pageStrokes) {
        const isSel = selectedSet.has(s.id);
        const ox = isSel && selectionDrag ? selectionDrag.dx : 0;
        const oy = isSel && selectionDrag ? selectionDrag.dy : 0;
        drawStrokePath(ctx, s.points, s.pen, s.color, s.width, s.opacity, ox, oy);
      }

      if (liveStroke && liveStroke.pageId === layout.page.id) {
        drawStrokePath(
          ctx,
          liveStroke.points,
          liveStroke.pen,
          liveStroke.color,
          liveStroke.width,
          liveStroke.opacity,
        );
      }

      // Draw active lasso selection bounding box on the page that owns selected strokes
      if (note.selection_bounds && pageStrokes.some((s) => selectedSet.has(s.id))) {
        const b = note.selection_bounds;
        const ox = selectionDrag ? selectionDrag.dx : 0;
        const oy = selectionDrag ? selectionDrag.dy : 0;
        ctx.save();
        ctx.strokeStyle = "#2563eb";
        ctx.lineWidth = 1.5 / zoom;
        ctx.setLineDash([5 / zoom, 4 / zoom]);
        ctx.strokeRect(b.x + ox - 4, b.y + oy - 4, b.width + 8, b.height + 8);
        ctx.restore();
      }

      // Draw live Circle-to-move/cut lasso polygon
      if (activeLasso && activeLasso.pageId === layout.page.id && activeLasso.points.length > 1) {
        ctx.save();
        ctx.strokeStyle = "#2563eb";
        ctx.fillStyle = "rgba(37, 99, 235, 0.08)";
        ctx.lineWidth = 1.5 / zoom;
        ctx.setLineDash([4 / zoom, 3 / zoom]);
        ctx.beginPath();
        ctx.moveTo(activeLasso.points[0].x, activeLasso.points[0].y);
        for (let k = 1; k < activeLasso.points.length; k++) {
          ctx.lineTo(activeLasso.points[k].x, activeLasso.points[k].y);
        }
        ctx.closePath();
        ctx.fill();
        ctx.stroke();
        ctx.restore();
      }

      ctx.restore();
    }

    ctx.restore();

    // Screen-space Eraser cursor ring (exact WYSIWYG size matching eraserRadius)
    if (eraserActive && hoverPos) {
      ctx.save();
      ctx.strokeStyle = "#ffffff";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.arc(hoverPos.x, hoverPos.y, eraserRadius, 0, Math.PI * 2);
      ctx.stroke();
      ctx.strokeStyle = "#000000";
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.arc(hoverPos.x, hoverPos.y, Math.max(2, eraserRadius - 1.5), 0, Math.PI * 2);
      ctx.stroke();
      ctx.restore();
    }

    updateCurrentPageIndicator();
  }

  function getLocalCanvasPos(e: PointerEvent | WheelEvent): Point2D {
    if (!canvasEl) return { x: 0, y: 0 };
    const rect = canvasEl.getBoundingClientRect();
    return { x: e.clientX - rect.left, y: e.clientY - rect.top };
  }

  function triggerEraseAt(pageId: EntityId, fromPt: Point2D, toPt: Point2D, forceNow = false) {
    const now = performance.now();
    if (eraseInFlight || (!forceNow && now - lastEraseTime < 16)) {
      if (pendingEraseTarget && pendingEraseTarget.pageId === pageId) {
        pendingEraseTarget = { pageId, fromPt: pendingEraseTarget.fromPt, toPt };
      } else {
        pendingEraseTarget = { pageId, fromPt, toPt };
      }
      return;
    }
    eraseInFlight = true;
    lastEraseTime = now;
    pendingEraseTarget = null;
    const radius = eraserRadius / zoom;
    const isPartial = eraserMode === "partial";
    const sid = activeEraseSessionId;
    void noteEraseAt(pageId, toPt.x, toPt.y, radius, fromPt.x, fromPt.y, isPartial, sid)
      .then((patch) => {
        if (!disposed && patch) applyDeltaPatch(patch);
      })
      .catch((err) => {
        if (!disposed) localError = String(err);
      })
      .finally(() => {
        eraseInFlight = false;
        if (!disposed && pendingEraseTarget) {
          const next = pendingEraseTarget;
          pendingEraseTarget = null;
          triggerEraseAt(next.pageId, next.fromPt, next.toPt, !erasingPointer);
        }
      });
  }

  function handlePointerDown(e: PointerEvent) {
    if (!canvasEl || !note) return;
    contextMenu = null;
    textContextMenu = null;
    selectedTextId = null;
    if (editingTextId) {
      commitTextEdit(editingTextId, editingTextDraft);
      editingTextId = null;
    }
    fileMenuOpen = false;
    showHints = false;
    widthPopoverOpen = false;
    eraserPopoverOpen = false;
    colorWheelOpen = false;
    const pos = getLocalCanvasPos(e);
    hoverPos = pos;

    // Middle-Click -> Toggle Stroke Eraser mode
    if (e.button === 1) {
      e.preventDefault();
      eraserActive = !eraserActive;
      updateCursorMode(pos);
      scheduleRender();
      return;
    }

    // Right-Click -> Shift+Right = Lasso, Plain Right = 5px Pending (Pan vs Context Menu)
    if (e.button === 2) {
      e.preventDefault();
      canvasEl.setPointerCapture(e.pointerId);
      if (e.shiftKey) {
        const hit = hitTestPage(pos.x, pos.y);
        if (hit) {
          activeLasso = { pageId: hit.layout.page.id, points: [hit.pagePt] };
          scheduleRender();
        }
      } else {
        rightPointer = { mode: "pending", startX: pos.x, startY: pos.y };
      }
      return;
    }

    if (e.button !== 0) return;

    if (isNoteReadOnly) {
      statusNotice = "Read-Only room: cannot draw or edit";
      return;
    }

    // When Lasso has selected strokes (and not in Eraser mode):
    // - Left-Click inside the selection box -> drag to move selected strokes
    // - Left-Click anywhere outside -> exit Lasso selection ONLY (next Left-Click writes normally)
    if (!eraserActive && note.selected_stroke_ids.length > 0) {
      const boxHit = isPointInSelectionBox(pos.x, pos.y);
      if (boxHit) {
        canvasEl.setPointerCapture(e.pointerId);
        selectionDrag = {
          pageId: boxHit.layout.page.id,
          startPagePt: boxHit.pagePt,
          dx: 0,
          dy: 0,
        };
        scheduleRender();
        return;
      }

      note = { ...note, selected_stroke_ids: [], selection_bounds: null };
      updateCursorMode(pos);
      scheduleRender();
      void noteClearSelection()
        .then((patch) => {
          if (!disposed) applyDeltaPatch(patch);
        })
        .catch((err) => {
          if (!disposed) localError = String(err);
        });
      return;
    }

    const hit = hitTestPage(pos.x, pos.y);
    if (!hit) return;

    canvasEl.setPointerCapture(e.pointerId);

    if (eraserActive) {
      erasingPointer = true;
      lastEraseTime = 0;
      eraseSessionSeq += 1;
      activeEraseSessionId = eraseSessionSeq;
      lastErasePageId = hit.layout.page.id;
      lastErasePagePt = hit.pagePt;
      triggerEraseAt(hit.layout.page.id, hit.pagePt, hit.pagePt, true);
      return;
    }

    // Start optimistic ink stroke
    const pen = note.active_pen;
    liveStroke = {
      pageId: hit.layout.page.id,
      pen,
      color: note.active_color,
      width: note.active_width,
      opacity: pen === "highlighter" ? 0.35 : 1.0,
      points: [
        {
          x: hit.pagePt.x,
          y: hit.pagePt.y,
          pressure: e.pressure || 0.5,
          tilt_x: e.tiltX || 0,
          tilt_y: e.tiltY || 0,
          timestamp_ms: Math.round(e.timeStamp),
        },
      ],
    };
    scheduleRender();
  }

  function handlePointerMove(e: PointerEvent) {
    const pos = getLocalCanvasPos(e);
    hoverPos = pos;

    if (rightPointer) {
      if (rightPointer.mode === "pending") {
        const dist = Math.hypot(pos.x - rightPointer.startX, pos.y - rightPointer.startY);
        if (dist > DRAG_THRESHOLD_PX) {
          panX += pos.x - rightPointer.startX;
          panY += pos.y - rightPointer.startY;
          clampCamera();
          rightPointer = { mode: "pan", lastX: pos.x, lastY: pos.y };
          scheduleRender();
        }
      } else {
        panX += pos.x - rightPointer.lastX;
        panY += pos.y - rightPointer.lastY;
        clampCamera();
        rightPointer = { mode: "pan", lastX: pos.x, lastY: pos.y };
        scheduleRender();
      }
      return;
    }

    if (activeLasso) {
      const layout = layouts.find((l) => l.page.id === activeLasso!.pageId);
      if (layout) {
        const w = screenToWorld(pos.x, pos.y);
        activeLasso.points.push({ x: w.x - layout.worldX, y: w.y - layout.worldY });
        scheduleRender();
      }
      return;
    }

    if (erasingPointer) {
      const hit = hitTestPage(pos.x, pos.y);
      if (hit) {
        const fromPt =
          lastErasePageId === hit.layout.page.id && lastErasePagePt
            ? lastErasePagePt
            : hit.pagePt;
        lastErasePageId = hit.layout.page.id;
        lastErasePagePt = hit.pagePt;
        triggerEraseAt(hit.layout.page.id, fromPt, hit.pagePt);
      }
      scheduleRender();
      return;
    }

    if (selectionDrag) {
      const layout = layouts.find((l) => l.page.id === selectionDrag!.pageId);
      if (layout) {
        const w = screenToWorld(pos.x, pos.y);
        const pagePt = { x: w.x - layout.worldX, y: w.y - layout.worldY };
        selectionDrag = {
          ...selectionDrag,
          dx: pagePt.x - selectionDrag.startPagePt.x,
          dy: pagePt.y - selectionDrag.startPagePt.y,
        };
        scheduleRender();
      }
      return;
    }

    if (liveStroke) {
      const layout = layouts.find((l) => l.page.id === liveStroke!.pageId);
      if (layout) {
        const events = typeof e.getCoalescedEvents === "function" ? e.getCoalescedEvents() : [e];
        const batch = events.length > 0 ? events : [e];
        for (const ev of batch) {
          const lp = getLocalCanvasPos(ev);
          const w = screenToWorld(lp.x, lp.y);
          liveStroke.points.push({
            x: w.x - layout.worldX,
            y: w.y - layout.worldY,
            pressure: ev.pressure || 0.5,
            tilt_x: ev.tiltX || 0,
            tilt_y: ev.tiltY || 0,
            timestamp_ms: Math.round(ev.timeStamp),
          });
        }
        scheduleRender();
      }
      return;
    }

    updateCursorMode(pos);
    if (eraserActive) {
      scheduleRender();
    }
  }

  function handlePointerUp(e: PointerEvent) {
    if (canvasEl?.hasPointerCapture(e.pointerId)) {
      canvasEl.releasePointerCapture(e.pointerId);
    }

    if (rightPointer) {
      const prev = rightPointer;
      rightPointer = null;
      if (prev.mode === "pending") {
        const pos = getLocalCanvasPos(e);
        const hit = hitTestPage(pos.x, pos.y);
        contextMenu = {
          x: Math.min(e.clientX, window.innerWidth - 210),
          y: Math.min(e.clientY, window.innerHeight - 300),
          pageId: hit ? hit.layout.page.id : null,
          pagePt: hit ? hit.pagePt : null,
        };
      }
      return;
    }

    if (activeLasso) {
      const { pageId, points } = activeLasso;
      activeLasso = null;
      scheduleRender();
      if (points.length >= 3) {
        void noteLassoSelect(pageId, points)
          .then((patch) => {
            if (!disposed) applyDeltaPatch(patch);
          })
          .catch((err) => {
            if (!disposed) localError = String(err);
          });
      }
      return;
    }

    if (erasingPointer) {
      erasingPointer = false;
      lastErasePageId = null;
      lastErasePagePt = null;
      if (pendingEraseTarget && !eraseInFlight) {
        const tail = pendingEraseTarget;
        pendingEraseTarget = null;
        triggerEraseAt(tail.pageId, tail.fromPt, tail.toPt, true);
      }
      return;
    }

    if (selectionDrag) {
      const { dx, dy } = selectionDrag;
      selectionDrag = null;
      if (Math.abs(dx) > 0.5 || Math.abs(dy) > 0.5) {
        void noteTranslateSelection(dx, dy)
          .then((patch) => {
            if (!disposed) applyDeltaPatch(patch);
          })
          .catch((err) => {
            if (!disposed) localError = String(err);
          });
      } else {
        scheduleRender();
      }
      return;
    }

    if (liveStroke) {
      const finished = liveStroke;
      liveStroke = null;
      void noteCommitStroke(finished.pageId, finished.points)
        .then((patch) => {
          if (!disposed) applyDeltaPatch(patch);
        })
        .catch((err) => {
          if (!disposed) localError = String(err);
        });
      scheduleRender();
    }
  }

  function handleWheel(e: WheelEvent) {
    e.preventDefault();
    contextMenu = null;
    if (e.ctrlKey) {
      // Zoom-to-Cursor with clamped minimum zoom & viewport borders
      const pos = getLocalCanvasPos(e);
      const before = screenToWorld(pos.x, pos.y);
      const factor = e.deltaY < 0 ? 1.12 : 1 / 1.12;
      const minZoom = computeMinZoom();
      const nextZoom = Math.min(MAX_ZOOM, Math.max(minZoom, zoom * factor));
      zoom = nextZoom;
      panX = pos.x - canvasW / 2 - before.x * nextZoom;
      panY = pos.y - before.y * nextZoom;
      clampCamera();
      scheduleRender();
    } else if (e.shiftKey) {
      panX -= e.deltaY;
      clampCamera();
      scheduleRender();
    } else {
      panY -= e.deltaY;
      clampCamera();
      scheduleRender();
    }
  }

  async function runAction(label: string | null, task: () => Promise<void>) {
    localError = null;
    busyMessage = label;
    try {
      await task();
    } catch (err) {
      if (!disposed) localError = String(err);
    } finally {
      if (!disposed) busyMessage = null;
    }
  }

  function confirmDiscardDirty(): boolean {
    if (!note?.dirty) return true;
    return window.confirm("You have unsaved changes in this .note file. Continue without saving?");
  }

  async function handleNewNote() {
    if (!confirmDiscardDirty()) return;
    await runAction("Creating note...", async () => {
      const snap = await noteNewBlank("Untitled Note", paperKind);
      if (!disposed) applySnapshot(snap, true);
    });
  }

  async function handleAddPage() {
    contextMenu = null;
    await runAction(null, async () => {
      const patch = await noteAddPage(paperKind);
      if (!disposed) applyDeltaPatch(patch);
    });
  }

  async function handleOpenFile(path: string | null = null, skipDirtyCheck = false) {
    contextMenu = null;
    if (!skipDirtyCheck && !confirmDiscardDirty()) return;
    await runAction("Opening file...", async () => {
      const snap = await noteOpenFile(path);
      if (!disposed && snap) applySnapshot(snap, true);
    });
  }

  async function handleImportPdf(path: string | null = null, skipDirtyCheck = false) {
    contextMenu = null;
    if (!skipDirtyCheck && !confirmDiscardDirty()) return;
    await runAction("Importing PDF...", async () => {
      const snap = await noteImportPdf(path);
      if (!disposed && snap) applySnapshot(snap, true);
    });
  }

  async function handleSave(saveAs = false) {
    contextMenu = null;
    await runAction("Saving .note...", async () => {
      const snap = await noteSaveFile(saveAs);
      if (!disposed && snap) {
        applySnapshot(snap);
        void shell.refreshSnapshot();
      }
    });
  }

  function autoFocusTextarea(node: HTMLTextAreaElement) {
    const syncHeight = () => {
      node.style.height = "auto";
      node.style.height = `${Math.max(24, node.scrollHeight)}px`;
    };
    requestAnimationFrame(() => {
      node.focus();
      const len = node.value.length;
      node.setSelectionRange(len, len);
      syncHeight();
    });
    node.addEventListener("input", syncHeight);
    return () => {
      node.removeEventListener("input", syncHeight);
    };
  }

  function upsertTextItem(item: NoteTextItem) {
    if (!note) return;
    const exists = note.texts.some((t) => t.id === item.id);
    const nextTexts = exists
      ? note.texts.map((t) => (t.id === item.id ? item : t))
      : [...note.texts, item];
    note = { ...note, texts: nextTexts, dirty: true };
    void noteUpsertText(item)
      .then((patch) => {
        if (!disposed) applyDeltaPatch(patch);
      })
      .catch((err) => {
        if (!disposed) localError = String(err);
      });
  }

  async function handleAddText(pageId: EntityId | null, pagePt: Point2D | null) {
    contextMenu = null;
    textContextMenu = null;
    if (!note) return;
    if (isNoteReadOnly) {
      statusNotice = "Read-Only room: cannot add text";
      return;
    }
    const target =
      (pageId ? layouts.find((l) => l.page.id === pageId) : null) ??
      layouts[Math.max(0, currentPageNum - 1)] ??
      layouts[0];
    if (!target) return;

    const rawX = pagePt ? pagePt.x : 72;
    const rawY = pagePt ? pagePt.y : 96;
    const x = Math.min(Math.max(12, rawX), Math.max(12, target.width - 140));
    const y = Math.min(Math.max(12, rawY), Math.max(12, target.height - 40));
    const width = Math.min(240, Math.max(120, target.width - x - 16));
    const zIndex = note.texts.reduce((acc, t) => Math.max(acc, t.z_index), 0) + 1;

    eraserActive = false;
    updateCursorMode(hoverPos);

    const draftItem: NoteTextItem = {
      id: "",
      page_id: target.page.id,
      x,
      y,
      width,
      text: "",
      color: "#000000",
      font_size: 16,
      font_family: "sans",
      bold: false,
      italic: false,
      underline: false,
      z_index: zIndex,
    };

    try {
      const patch = await noteUpsertText(draftItem);
      if (disposed) return;
      applyDeltaPatch(patch);
      const created = patch.upserted_texts[0];
      if (created) {
        selectedTextId = created.id;
        editingTextId = created.id;
        editingTextDraft = created.text;
      }
    } catch (err) {
      if (!disposed) localError = String(err);
    }
  }

  function startEditingText(item: NoteTextItem) {
    if (isNoteReadOnly) {
      statusNotice = "Read-Only room: cannot edit text";
      return;
    }
    textContextMenu = null;
    contextMenu = null;
    eraserActive = false;
    selectedTextId = item.id;
    editingTextId = item.id;
    editingTextDraft = item.text;
  }

  function commitTextEdit(textId: EntityId, draft: string) {
    if (!note) return;
    const existing = note.texts.find((t) => t.id === textId);
    if (!existing) return;
    if (existing.text !== draft) {
      upsertTextItem({ ...existing, text: draft });
    }
  }

  function patchTextStyle(textId: EntityId, patch: TextStylePatch) {
    if (!note || isNoteReadOnly) return;
    const existing = note.texts.find((t) => t.id === textId);
    if (!existing) return;
    const currentText = editingTextId === textId ? editingTextDraft : existing.text;
    upsertTextItem({
      ...existing,
      text: currentText,
      color: patch.color ?? existing.color,
      font_size: patch.font_size ?? existing.font_size,
      font_family: patch.font_family ?? existing.font_family,
      bold: patch.bold ?? existing.bold,
      italic: patch.italic ?? existing.italic,
      underline: patch.underline ?? existing.underline,
    });
  }

  async function duplicateTextItem(textId: EntityId) {
    if (!note || isNoteReadOnly) return;
    const existing = note.texts.find((t) => t.id === textId);
    if (!existing) return;
    const layout = pageLayoutMap[existing.page_id];
    const maxW = layout ? layout.width : 595;
    const maxH = layout ? layout.height : 842;
    const copy: NoteTextItem = {
      ...existing,
      id: "",
      x: Math.min(existing.x + 18, Math.max(12, maxW - existing.width)),
      y: Math.min(existing.y + 18, Math.max(12, maxH - 36)),
      z_index: note.texts.reduce((acc, t) => Math.max(acc, t.z_index), 0) + 1,
    };
    try {
      const patch = await noteUpsertText(copy);
      if (disposed) return;
      applyDeltaPatch(patch);
      const created = patch.upserted_texts[0];
      if (created) selectedTextId = created.id;
    } catch (err) {
      if (!disposed) localError = String(err);
    }
  }

  function deleteTextItem(textId: EntityId) {
    if (!note || isNoteReadOnly) return;
    textContextMenu = null;
    if (selectedTextId === textId) selectedTextId = null;
    if (editingTextId === textId) editingTextId = null;
    note = { ...note, texts: note.texts.filter((t) => t.id !== textId), dirty: true };
    void noteDeleteText(textId)
      .then((patch) => {
        if (!disposed) applyDeltaPatch(patch);
      })
      .catch((err) => {
        if (!disposed) localError = String(err);
      });
  }

  function handleTextBoxPointerDown(e: PointerEvent, item: NoteTextItem) {
    if (e.button === 2) {
      e.stopPropagation();
      return;
    }
    if (e.button !== 0) return;
    if (editingTextId === item.id) {
      e.stopPropagation();
      return;
    }
    e.stopPropagation();
    contextMenu = null;
    textContextMenu = null;
    if (editingTextId && editingTextId !== item.id) {
      commitTextEdit(editingTextId, editingTextDraft);
      editingTextId = null;
    }
    if (isNoteReadOnly) {
      selectedTextId = item.id;
      return;
    }
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    textDrag = {
      id: item.id,
      pageId: item.page_id,
      startScreenX: e.clientX,
      startScreenY: e.clientY,
      origX: item.x,
      origY: item.y,
      curX: item.x,
      curY: item.y,
      moved: false,
    };
  }

  function handleTextBoxPointerMove(e: PointerEvent, item: NoteTextItem) {
    if (!textDrag || textDrag.id !== item.id) return;
    e.stopPropagation();
    const dxScreen = e.clientX - textDrag.startScreenX;
    const dyScreen = e.clientY - textDrag.startScreenY;
    if (!textDrag.moved && Math.hypot(dxScreen, dyScreen) <= 4) return;
    const layout = pageLayoutMap[item.page_id];
    const maxX = Math.max(8, (layout?.width ?? 595) - 48);
    const maxY = Math.max(8, (layout?.height ?? 842) - 24);
    const curX = Math.min(maxX, Math.max(4, textDrag.origX + dxScreen / zoom));
    const curY = Math.min(maxY, Math.max(4, textDrag.origY + dyScreen / zoom));
    textDrag = { ...textDrag, curX, curY, moved: true };
  }

  function handleTextBoxPointerUp(e: PointerEvent, item: NoteTextItem) {
    if (!textDrag || textDrag.id !== item.id) return;
    e.stopPropagation();
    const target = e.currentTarget as HTMLElement;
    if (target.hasPointerCapture(e.pointerId)) {
      target.releasePointerCapture(e.pointerId);
    }
    const drag = textDrag;
    textDrag = null;
    if (drag.moved) {
      selectedTextId = item.id;
      upsertTextItem({ ...item, x: drag.curX, y: drag.curY });
    } else if (selectedTextId === item.id) {
      startEditingText(item);
    } else {
      selectedTextId = item.id;
    }
  }

  function handleTextResizeDown(e: PointerEvent, item: NoteTextItem) {
    if (e.button !== 0 || isNoteReadOnly) return;
    e.preventDefault();
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    textResize = {
      id: item.id,
      startScreenX: e.clientX,
      origWidth: item.width,
      curWidth: item.width,
    };
  }

  function handleTextResizeMove(e: PointerEvent, item: NoteTextItem) {
    if (!textResize || textResize.id !== item.id) return;
    e.stopPropagation();
    const layout = pageLayoutMap[item.page_id];
    const maxW = Math.max(96, (layout?.width ?? 595) - item.x - 8);
    const dxWorld = (e.clientX - textResize.startScreenX) / zoom;
    const curWidth = Math.min(maxW, Math.max(72, Math.round(textResize.origWidth + dxWorld)));
    textResize = { ...textResize, curWidth };
  }

  function handleTextResizeUp(e: PointerEvent, item: NoteTextItem) {
    if (!textResize || textResize.id !== item.id) return;
    e.stopPropagation();
    const target = e.currentTarget as HTMLElement;
    if (target.hasPointerCapture(e.pointerId)) {
      target.releasePointerCapture(e.pointerId);
    }
    const finalW = textResize.curWidth;
    textResize = null;
    if (Math.abs(finalW - item.width) >= 1) {
      const currentText = editingTextId === item.id ? editingTextDraft : item.text;
      upsertTextItem({ ...item, text: currentText, width: finalW });
    }
  }

  function handleTextContextMenu(e: MouseEvent, item: NoteTextItem) {
    e.preventDefault();
    e.stopPropagation();
    if (editingTextId === item.id) {
      commitTextEdit(item.id, editingTextDraft);
    }
    contextMenu = null;
    selectedTextId = item.id;
    textContextMenu = { x: e.clientX, y: e.clientY, textId: item.id };
  }

  function renderNoteTextOverlaysForPdf(): Record<string, string> | null {
    if (!note) return null;
    const nonEmpty = note.texts.filter((t) => t.text.trim().length > 0);
    if (nonEmpty.length === 0) return null;

    const byPage = new Map<EntityId, NoteTextItem[]>();
    for (const item of nonEmpty) {
      const list = byPage.get(item.page_id) ?? [];
      list.push(item);
      byPage.set(item.page_id, list);
    }

    const overlays: Record<string, string> = {};
    const scale = 2;

    for (const page of note.pages) {
      const items = byPage.get(page.id);
      if (!items || items.length === 0) continue;

      const c = document.createElement("canvas");
      c.width = Math.max(1, Math.round(page.width * scale));
      c.height = Math.max(1, Math.round(page.height * scale));
      const ctx = c.getContext("2d");
      if (!ctx) continue;

      ctx.scale(scale, scale);
      ctx.textBaseline = "top";

      for (const item of items) {
        const fontCss = resolveTextFontCss(item.font_family);
        const weight = item.bold ? "700" : "400";
        const style = item.italic ? "italic" : "normal";
        const size = Math.max(8, item.font_size || 16);
        const lineHeight = size * 1.38;
        ctx.font = `${style} ${weight} ${size}px ${fontCss}`;
        ctx.fillStyle = item.color || "#000000";

        const maxWidth = Math.max(40, item.width - 8);
        let curY = item.y + 4;
        const startX = item.x + 4;

        for (const para of item.text.split("\n")) {
          let line = "";
          for (const ch of Array.from(para)) {
            const test = line + ch;
            if (ctx.measureText(test).width > maxWidth && line.length > 0) {
              ctx.fillText(line, startX, curY);
              if (item.underline) {
                const w = ctx.measureText(line).width;
                ctx.fillRect(startX, curY + size + 1, w, Math.max(1, size * 0.07));
              }
              curY += lineHeight;
              line = ch;
            } else {
              line = test;
            }
          }
          ctx.fillText(line, startX, curY);
          if (item.underline && line.length > 0) {
            const w = ctx.measureText(line).width;
            ctx.fillRect(startX, curY + size + 1, w, Math.max(1, size * 0.07));
          }
          curY += lineHeight;
        }
      }

      const dataUrl = c.toDataURL("image/png");
      const b64 = dataUrl.split(",")[1];
      if (b64) {
        overlays[page.id] = b64;
      }
    }

    return Object.keys(overlays).length > 0 ? overlays : null;
  }

  async function handleExportPdf() {
    contextMenu = null;
    textContextMenu = null;
    if (editingTextId) {
      commitTextEdit(editingTextId, editingTextDraft);
      editingTextId = null;
    }
    statusNotice = null;
    await runAction("Exporting PDF...", async () => {
      const overlays = renderNoteTextOverlaysForPdf();
      const savedPath = await noteExportPdf(overlays);
      if (!disposed && savedPath) {
        const name = savedPath.split(/[/\\]/).pop() ?? savedPath;
        statusNotice = `Exported ${name}`;
      }
    });
  }

  async function selectTool(pen: PenKind, color: string, width: number) {
    eraserActive = false;
    penPresets[pen] = { color, width };
    if (note) {
      note = {
        ...note,
        active_pen: pen,
        active_color: color,
        active_width: width,
      };
    }
    updateCursorMode(hoverPos);
    await runAction(null, async () => {
      await noteSetTool(pen, color, width);
    });
  }

  function selectPen(pen: PenKind) {
    eraserPopoverOpen = false;
    const preset = penPresets[pen];
    const matchIdx = widthSlots.findIndex((w) => Math.abs(w - preset.width) < 0.15);
    if (matchIdx >= 0) activeWidthSlot = matchIdx;
    void selectTool(pen, preset.color, preset.width);
  }

  async function selectWidthSlot(index: number) {
    if (!note) return;
    activeWidthSlot = index;
    const w = widthSlots[index] ?? 2.5;
    await selectTool(note.active_pen, note.active_color, w);
  }

  function openWidthPopoverForSlot(index: number) {
    activeWidthSlot = index;
    widthPopoverOpen = true;
    fileMenuOpen = false;
    colorWheelOpen = false;
    eraserPopoverOpen = false;
    showHints = false;
    if (note) {
      void selectTool(note.active_pen, note.active_color, widthSlots[index] ?? 2.5);
    }
  }

  function previewCustomWidth(raw: number) {
    if (!Number.isFinite(raw)) return;
    const clamped = Math.round(Math.min(48, Math.max(0.5, raw)) * 10) / 10;
    const next = [...widthSlots];
    next[activeWidthSlot] = clamped;
    widthSlots = next;
    eraserActive = false;
    if (note) {
      penPresets[note.active_pen] = { color: note.active_color, width: clamped };
      note = { ...note, active_width: clamped };
    }
  }

  function commitCustomWidth(raw: number) {
    previewCustomWidth(raw);
    saveWidthSlots(widthSlots);
    const committed = widthSlots[activeWidthSlot] ?? 2.5;
    if (note) {
      void selectTool(note.active_pen, note.active_color, committed);
    }
  }

  function handleResetWidthSlots() {
    widthSlots = [...DEFAULT_WIDTH_SLOTS];
    saveWidthSlots(widthSlots);
    if (note) {
      const w = widthSlots[activeWidthSlot] ?? 2.5;
      void selectTool(note.active_pen, note.active_color, w);
    }
  }

  function updateEraserRadius(raw: number) {
    if (!Number.isFinite(raw)) return;
    const clamped = Math.min(64, Math.max(6, Math.round(raw)));
    eraserRadius = clamped;
    saveEraserPrefs(eraserRadius, eraserMode);
    scheduleRender();
  }

  function updateEraserMode(mode: EraserMode) {
    eraserMode = mode;
    saveEraserPrefs(eraserRadius, eraserMode);
  }

  async function handleUndo() {
    contextMenu = null;
    await runAction(null, async () => {
      const snap = await noteUndo();
      if (!disposed) applySnapshot(snap);
    });
  }

  async function handleRedo() {
    contextMenu = null;
    await runAction(null, async () => {
      const snap = await noteRedo();
      if (!disposed) applySnapshot(snap);
    });
  }

  async function selectColorSlot(index: number) {
    if (!note) return;
    activeColorSlot = index;
    const hex = colorSlots[index] ?? "#111111";
    await selectTool(note.active_pen, hex, note.active_width);
  }

  function openColorWheelForSlot(index: number) {
    activeColorSlot = index;
    colorWheelOpen = true;
    if (note) {
      void selectTool(note.active_pen, colorSlots[index] ?? "#111111", note.active_width);
    }
  }

  function handleColorWheelPreview(previewHex: string) {
    const next = [...colorSlots];
    next[activeColorSlot] = previewHex;
    colorSlots = next;
    if (note) {
      penPresets[note.active_pen] = { color: previewHex, width: note.active_width };
      note = { ...note, active_color: previewHex };
    }
  }

  function handleColorWheelChange(nextHex: string) {
    const next = [...colorSlots];
    next[activeColorSlot] = nextHex;
    colorSlots = next;
    saveColorSlots(next);
    if (note) {
      void selectTool(note.active_pen, nextHex, note.active_width);
    }
  }

  function handleResetColorSlots() {
    colorSlots = [...DEFAULT_COLOR_SLOTS];
    saveColorSlots(colorSlots);
    if (note) {
      void selectTool(note.active_pen, colorSlots[activeColorSlot] ?? "#111111", note.active_width);
    }
  }

  async function handleCutSelection() {
    contextMenu = null;
    if (isNoteReadOnly) {
      localError = "Read-Only room: cannot cut strokes.";
      return;
    }
    if (note && note.selected_stroke_ids.length > 0) {
      const cutSet = new Set(note.selected_stroke_ids);
      const remaining = note.strokes.filter((s) => !cutSet.has(s.id));
      rebuildStrokePageIndex(remaining);
      note = { ...note, strokes: remaining, selected_stroke_ids: [], selection_bounds: null };
      scheduleRender();
    }
    try {
      const patch = await noteCutSelection();
      if (!disposed) applyDeltaPatch(patch);
    } catch (err) {
      if (!disposed) {
        localError = String(err);
        try {
          const fresh = await noteGetState();
          if (!disposed) applySnapshot(fresh);
        } catch {
          // ignore refresh error
        }
      }
    }
  }

  async function handleClearSelection() {
    contextMenu = null;
    await runAction(null, async () => {
      const patch = await noteClearSelection();
      if (!disposed) applyDeltaPatch(patch);
    });
  }

  function resetZoom() {
    zoom = 1.0;
    panX = 0;
    clampCamera();
    scheduleRender();
  }

  function stepZoom(factor: number) {
    const minZoom = computeMinZoom();
    zoom = Math.min(MAX_ZOOM, Math.max(minZoom, zoom * factor));
    clampCamera();
    scheduleRender();
  }

  function handleKeydown(e: KeyboardEvent) {
    if (subMode !== "note") return;
    const activeTag = (document.activeElement as HTMLElement | null)?.tagName ?? "";
    const inTextField = activeTag === "INPUT" || activeTag === "TEXTAREA" || activeTag === "SELECT";
    if (e.code === "Escape") {
      contextMenu = null;
      textContextMenu = null;
      fileMenuOpen = false;
      showHints = false;
      colorWheelOpen = false;
      widthPopoverOpen = false;
      eraserPopoverOpen = false;
      if (editingTextId) {
        commitTextEdit(editingTextId, editingTextDraft);
        editingTextId = null;
        return;
      }
      if (inTextField) return;
      if (selectedTextId) {
        selectedTextId = null;
        return;
      }
      if (eraserActive) {
        eraserActive = false;
        updateCursorMode(hoverPos);
        scheduleRender();
      } else if (note && note.selected_stroke_ids.length > 0) {
        void handleClearSelection();
      }
      return;
    }
    if (inTextField) return;
    if ((e.code === "Delete" || e.code === "Backspace") && selectedTextId) {
      if (e.repeat) return;
      e.preventDefault();
      deleteTextItem(selectedTextId);
      return;
    }
    if ((e.code === "Delete" || e.code === "Backspace") && note && note.selected_stroke_ids.length > 0) {
      if (e.repeat) return;
      e.preventDefault();
      void handleCutSelection();
      return;
    }
    if (!e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.code === "KeyZ" && !e.shiftKey) {
      e.preventDefault();
      void handleUndo();
    } else if (e.code === "KeyY" || (e.code === "KeyZ" && e.shiftKey)) {
      e.preventDefault();
      void handleRedo();
    } else if (e.code === "KeyS") {
      e.preventDefault();
      void handleSave(e.shiftKey);
    }
  }

  function syncCanvasSize() {
    if (!stageEl || !canvasEl) return;
    const rect = stageEl.getBoundingClientRect();
    canvasW = Math.max(1, Math.floor(rect.width));
    canvasH = Math.max(1, Math.floor(rect.height));
    dpr = window.devicePixelRatio || 1;
    canvasEl.width = Math.floor(canvasW * dpr);
    canvasEl.height = Math.floor(canvasH * dpr);
    clampCamera();
    scheduleRender();
  }

  $effect(() => {
    const el = stageEl;
    const cv = canvasEl;
    if (!el || !cv || disposed) return;
    const ro = new ResizeObserver(() => {
      if (!disposed) syncCanvasSize();
    });
    ro.observe(el);
    untrack(() => syncCanvasSize());
    return () => {
      ro.disconnect();
    };
  });

  let mounted = $state(false);

  $effect(() => {
    if (!mounted) return;
    const pNote = shell.pendingNoteOpenPath;
    if (pNote) {
      shell.pendingNoteOpenPath = null;
      shell.pendingNoteWorkTab = null;
      subMode = "note";
      if (pNote.toLowerCase().endsWith(".pdf")) {
        void handleImportPdf(pNote, true);
      } else {
        void handleOpenFile(pNote, true);
      }
      return;
    }
    const pWork = shell.pendingWorkOpenPath;
    if (pWork && subMode !== "work") {
      shell.pendingNoteWorkTab = null;
      subMode = "work";
      return;
    }
    const pCreate = shell.pendingCreateKind;
    if (pCreate) {
      shell.pendingCreateKind = null;
      shell.pendingNoteWorkTab = null;
      if (pCreate === "note") {
        subMode = "note";
        void runAction("Creating note...", async () => {
          const snap = await noteNewBlank("Untitled Note", paperKind);
          if (!disposed) {
            penPresets[snap.active_pen] = { color: snap.active_color, width: snap.active_width };
            applySnapshot(snap, true);
          }
        });
      } else {
        void runAction("Creating work board...", async () => {
          await workNewBoard("Untitled Work");
          if (!disposed) subMode = "work";
        });
      }
      return;
    }
    if (shell.pendingOpenFriends) {
      shell.pendingOpenFriends = false;
      showFriends = true;
    }
  });

  onMount(async () => {
    disposed = false;
    window.addEventListener("keydown", handleKeydown);

    const offStatus = await onNoteStatus((msg) => {
      if (!disposed) busyMessage = msg || null;
    });
    if (disposed) {
      offStatus();
      return;
    }
    unlistenStatus = offStatus;

    const offDelta = await onNoteDelta((patch) => {
      if (!disposed) applyDeltaPatch(patch);
    });
    if (disposed) {
      offDelta();
      return;
    }
    unlistenDelta = offDelta;

    const offP2p = await onP2pStateChanged((snap) => {
      if (disposed) return;
      const wasActive = p2pRoom.active;
      p2pRoom = snap;
      if (!wasActive && snap.active && snap.doc_kind && snap.doc_kind !== subMode) {
        subMode = snap.doc_kind;
      }
    });
    if (disposed) {
      offP2p();
      return;
    }
    unlistenP2p = offP2p;

    try {
      const initialRoom = await p2pGetStatus();
      if (!disposed) {
        p2pRoom = initialRoom;
      }
    } catch {
      // ignore initial p2p query errors
    }

    const pendingTab = shell.pendingNoteWorkTab;
    shell.pendingNoteWorkTab = null;
    if (pendingTab) {
      subMode = pendingTab;
    }

    const pendingFriends = shell.pendingOpenFriends;
    shell.pendingOpenFriends = false;
    if (pendingFriends) {
      showFriends = true;
    }

    const pendingCreate = shell.pendingCreateKind;
    shell.pendingCreateKind = null;

    const pendingPath = shell.pendingNoteOpenPath;
    shell.pendingNoteOpenPath = null;

    if (pendingCreate === "note") {
      subMode = "note";
      await runAction("Creating note...", async () => {
        const snap = await noteNewBlank("Untitled Note", paperKind);
        if (!disposed) {
          penPresets[snap.active_pen] = { color: snap.active_color, width: snap.active_width };
          applySnapshot(snap, true);
        }
      });
    } else if (pendingCreate === "work") {
      subMode = "work";
      await runAction("Creating work board...", async () => {
        await workNewBoard("Untitled Work");
      });
    } else if (pendingPath) {
      subMode = "note";
      if (pendingPath.toLowerCase().endsWith(".pdf")) {
        await handleImportPdf(pendingPath, true);
      } else {
        await handleOpenFile(pendingPath, true);
      }
    } else {
      await runAction(null, async () => {
        const snap = await noteGetState();
        if (!disposed) {
          penPresets[snap.active_pen] = { color: snap.active_color, width: snap.active_width };
          applySnapshot(snap, true);
        }
      });
    }
    mounted = true;
  });

  onDestroy(() => {
    disposed = true;
    unlistenStatus?.();
    unlistenStatus = null;
    unlistenDelta?.();
    unlistenDelta = null;
    unlistenP2p?.();
    unlistenP2p = null;
    window.removeEventListener("keydown", handleKeydown);
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
    clearAllBitmaps();
  });
</script>

{#snippet modeSwitch()}
  <div class="ws-mode-cluster">
    <button
      type="button"
      class="ws-pill"
      title="Back to Save All Workspace Hub"
      onclick={() => (shell.workspaceView = "hub")}
    >
      <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <path
          d="M10 3.5L5.5 8L10 12.5"
          stroke="currentColor"
          stroke-width="1.6"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
      <span>Files</span>
    </button>
    <div class="ws-seg-track" role="tablist" aria-label="Switch workspace mode">
      <button
        type="button"
        role="tab"
        aria-selected={subMode === "note"}
        class={["ws-seg-item mono", subMode === "note" && "active"]}
        onclick={() => (subMode = "note")}
      >
        .note
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={subMode === "work"}
        class={["ws-seg-item mono", subMode === "work" && "active"]}
        onclick={() => (subMode = "work")}
      >
        .work
      </button>
    </div>
  </div>
{/snippet}

<svelte:window
  onclick={() => {
    fileMenuOpen = false;
    showHints = false;
    widthPopoverOpen = false;
    eraserPopoverOpen = false;
    textContextMenu = null;
  }}
/>

<div class="nw-root">
  {#if subMode === "note"}
    <div class="nw-toolbar">
      <div class="bar-left">
        {@render modeSwitch()}

        {#if note}
          <div class="sep"></div>

          <div class="menu-anchor">
            <button
              type="button"
              class={["doc-chip", fileMenuOpen && "open"]}
              title="File &amp; Paper options"
              aria-expanded={fileMenuOpen}
              onclick={(e) => {
                e.stopPropagation();
                fileMenuOpen = !fileMenuOpen;
                if (fileMenuOpen) {
                  colorWheelOpen = false;
                  showHints = false;
                }
              }}
            >
              <span class="doc-name">{note.title || "Untitled Note"}</span>
              {#if note.dirty}
                <span class="dirty-dot" title="Unsaved changes"></span>
              {/if}
              {#if note.has_embedded_pdf}
                <span class="mini-tag">PDF</span>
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
                    void handleNewNote();
                  }}
                >
                  <span class="drop-item-left">
                    <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                      <path d="M4 2.5H9.6L12.5 5.4V13.5H4V2.5Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                    </svg>
                    New Note
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="drop-item"
                  onclick={() => {
                    fileMenuOpen = false;
                    void handleOpenFile(null);
                  }}
                >
                  <span class="drop-item-left">
                    <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                      <path d="M2.5 4.5H6.5L8 6H13.5V12.5H2.5V4.5Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                    </svg>
                    Open .note / .pdf
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="drop-item"
                  onclick={() => {
                    fileMenuOpen = false;
                    void handleImportPdf(null);
                  }}
                >
                  <span class="drop-item-left">
                    <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                      <path d="M8 2.5V10M8 10L5.3 7.3M8 10L10.7 7.3M3 13H13" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" />
                    </svg>
                    Import Embedded PDF
                  </span>
                </button>
                <div class="drop-sep"></div>
                <button
                  type="button"
                  role="menuitem"
                  class="drop-item"
                  onclick={() => {
                    fileMenuOpen = false;
                    void handleSave(false);
                  }}
                >
                  <span class="drop-item-left">
                    <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                      <path d="M3.2 2.6H10.8L13.2 5V13.4H3.2V2.6Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                      <path d="M5.5 2.6V6H10V2.6" stroke="currentColor" stroke-width="1.25" />
                    </svg>
                    Save{note.dirty ? "*" : ""}
                  </span>
                  <span class="drop-kbd">Ctrl+S</span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="drop-item"
                  onclick={() => {
                    fileMenuOpen = false;
                    void handleSave(true);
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
                <div class="drop-sep"></div>
                <div class="drop-label">Paper Style (New Pages)</div>
                <div class="paper-grid">
                  {#each [
                    { id: "ruled", label: "Ruled" },
                    { id: "grid", label: "Grid" },
                    { id: "dotted", label: "Dotted" },
                    { id: "blank", label: "Blank" },
                  ] as p (p.id)}
                    <button
                      type="button"
                      class={["paper-opt", paperKind === p.id && "active"]}
                      onclick={() => (paperKind = p.id as PaperKind)}
                    >
                      {p.label}
                    </button>
                  {/each}
                </div>
              </div>
            {/if}
          </div>

          <button
            type="button"
            class={["tb-ico", note.dirty && "dirty-save"]}
            onclick={() => void handleSave(false)}
            title={note.dirty ? "Save changes (Ctrl+S)" : "Save (Ctrl+S)"}
            aria-label="Save note"
          >
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M3.2 2.6H10.8L13.2 5V13.4H3.2V2.6Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
              <path d="M5.5 2.6V6H10V2.6" stroke="currentColor" stroke-width="1.25" />
              <rect x="5.4" y="9" width="5.2" height="4.4" stroke="currentColor" stroke-width="1.25" />
            </svg>
          </button>
        {/if}
      </div>

      {#if note}
        <div class="bar-center">
          <div class="ws-seg-track" role="group" aria-label="Writing tools">
            <button
              type="button"
              class={["ws-seg-item", !eraserActive && note.active_pen === "ballpoint" && "active-white"]}
              title="Ballpoint Pen"
              onclick={() => selectPen("ballpoint")}
            >
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M11.2 2.5L13.5 4.8L5.4 12.9L2.5 13.5L3.1 10.6L11.2 2.5Z" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" />
              </svg>
              <span>Pen</span>
            </button>
            <button
              type="button"
              class={["ws-seg-item", !eraserActive && note.active_pen === "fountain" && "active-white"]}
              title="Fountain Pen (pressure sensitive)"
              onclick={() => selectPen("fountain")}
            >
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M9.6 2.5L13.5 6.4L7.4 12.5L2.5 13.5L3.5 8.6L9.6 2.5Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                <path d="M2.5 13.5L6.5 9.5" stroke="currentColor" stroke-width="1.3" />
              </svg>
              <span>Fountain</span>
            </button>
            <button
              type="button"
              class={["ws-seg-item", !eraserActive && note.active_pen === "highlighter" && "active-white"]}
              title="Highlighter"
              onclick={() => selectPen("highlighter")}
            >
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M9.5 2.5L13.5 6.5L7.5 12.5H3.5L2.5 11.5L9.5 2.5Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                <path d="M2.5 13.8H13.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
              </svg>
              <span>Highlight</span>
            </button>
            <div class="menu-anchor">
              <button
                type="button"
                class={["ws-seg-item", eraserActive && "active-white"]}
                title={eraserActive
                  ? "Click again for Eraser size & mode (Mid-Click to toggle, Esc to exit)"
                  : "Eraser (Middle-Click to toggle)"}
                aria-expanded={eraserPopoverOpen}
                onclick={(e) => {
                  e.stopPropagation();
                  if (!eraserActive) {
                    eraserActive = true;
                    fileMenuOpen = false;
                    colorWheelOpen = false;
                    widthPopoverOpen = false;
                    showHints = false;
                    updateCursorMode(hoverPos);
                    scheduleRender();
                  } else {
                    eraserPopoverOpen = !eraserPopoverOpen;
                    if (eraserPopoverOpen) {
                      fileMenuOpen = false;
                      colorWheelOpen = false;
                      widthPopoverOpen = false;
                      showHints = false;
                    }
                  }
                }}
              >
                <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <path d="M9.4 3.2L13.3 7.1L7.8 12.6H4.6L2.7 10.7L9.4 3.2Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
                  <path d="M6.4 6.5L10.2 10.3" stroke="currentColor" stroke-width="1.3" />
                </svg>
                <span>Eraser</span>
                <svg class="mini-chev" viewBox="0 0 12 12" fill="none" aria-hidden="true">
                  <path d="M3 4.5L6 7.5L9 4.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
              </button>

              {#if eraserPopoverOpen}
                <!-- svelte-ignore a11y_no_static_element_interactions -->
                <div
                  class="tool-popover eraser-pop"
                  role="dialog"
                  aria-label="Eraser settings"
                  tabindex="-1"
                  onclick={(e) => e.stopPropagation()}
                  onkeydown={(e) => e.key === "Escape" && (eraserPopoverOpen = false)}
                >
                  <div class="tp-head">
                    <span>Eraser</span>
                    <span class="tp-val">{eraserRadius * 2} px</span>
                  </div>

                  <div class="tp-mode-track" role="tablist" aria-label="Eraser mode">
                    <button
                      type="button"
                      role="tab"
                      aria-selected={eraserMode === "partial"}
                      class={["tp-mode-btn", eraserMode === "partial" && "active"]}
                      onclick={() => updateEraserMode("partial")}
                    >
                      Partial
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={eraserMode === "stroke"}
                      class={["tp-mode-btn", eraserMode === "stroke" && "active"]}
                      onclick={() => updateEraserMode("stroke")}
                    >
                      Object
                    </button>
                  </div>

                  <div class="tp-preview-box">
                    <span
                      class="eraser-ring-preview"
                      style={`width: ${Math.min(54, eraserRadius * 1.4)}px; height: ${Math.min(54, eraserRadius * 1.4)}px;`}
                    ></span>
                  </div>

                  <label class="tp-slider-row">
                    <span>Size</span>
                    <input
                      type="range"
                      min="6"
                      max="64"
                      step="1"
                      value={eraserRadius}
                      oninput={(e) =>
                        updateEraserRadius(Number((e.currentTarget as HTMLInputElement).value))}
                    />
                  </label>

                  <div class="tp-preset-row">
                    {#each ERASER_SIZE_PRESETS as r (r)}
                      <button
                        type="button"
                        class={["tp-preset-btn", eraserRadius === r && "active"]}
                        onclick={() => updateEraserRadius(r)}
                      >
                        {r * 2}
                      </button>
                    {/each}
                  </div>
                </div>
              {/if}
            </div>
          </div>

          <div class="swatch-strip" role="group" aria-label="Color slots">
            {#each colorSlots as hex, idx (idx)}
              <button
                type="button"
                class={[
                  "swatch",
                  activeColorSlot === idx && !eraserActive && "selected",
                ]}
                style={`background: ${hex}`}
                title={`Slot #${idx + 1} (${hex}) — Double-click to edit`}
                aria-label={`Color slot ${idx + 1}: ${hex}`}
                onclick={() => void selectColorSlot(idx)}
                ondblclick={() => openColorWheelForSlot(idx)}
              ></button>
            {/each}
            <button
              type="button"
              class={["wheel-btn", colorWheelOpen && "active"]}
              title="Color Wheel — customize active color slot"
              aria-label="Open Color Wheel"
              onclick={(e) => {
                e.stopPropagation();
                colorWheelOpen = !colorWheelOpen;
                if (colorWheelOpen) {
                  fileMenuOpen = false;
                  widthPopoverOpen = false;
                  eraserPopoverOpen = false;
                }
              }}
            >
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <circle cx="8" cy="8" r="5.6" stroke="currentColor" stroke-width="1.4" />
                <circle cx="8" cy="5.4" r="1" fill="currentColor" />
                <circle cx="10.4" cy="9.2" r="1" fill="currentColor" />
                <circle cx="5.6" cy="9.2" r="1" fill="currentColor" />
              </svg>
            </button>
          </div>

          <div class="menu-anchor">
            <div class="ws-seg-track" role="group" aria-label="Stroke width">
              {#each widthSlots as w, idx (idx)}
                <button
                  type="button"
                  class={["width-btn", !eraserActive && activeWidthSlot === idx && "active"]}
                  title={`Width Slot #${idx + 1} (${formatWidthLabel(w)} px) — Double-click to customize`}
                  onclick={() => void selectWidthSlot(idx)}
                  ondblclick={() => openWidthPopoverForSlot(idx)}
                >
                  {formatWidthLabel(w)}
                </button>
              {/each}
              <button
                type="button"
                class={["wheel-btn", widthPopoverOpen && "active"]}
                title={`Custom stroke size — slide to overwrite Slot #${activeWidthSlot + 1}`}
                aria-label="Custom stroke size"
                aria-expanded={widthPopoverOpen}
                onclick={(e) => {
                  e.stopPropagation();
                  widthPopoverOpen = !widthPopoverOpen;
                  if (widthPopoverOpen) {
                    fileMenuOpen = false;
                    colorWheelOpen = false;
                    eraserPopoverOpen = false;
                    showHints = false;
                  }
                }}
              >
                <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <path d="M2.5 5H13.5M2.5 11H13.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
                  <circle cx="6" cy="5" r="1.7" fill="#1a1b20" stroke="currentColor" stroke-width="1.35" />
                  <circle cx="10.5" cy="11" r="1.7" fill="#1a1b20" stroke="currentColor" stroke-width="1.35" />
                </svg>
              </button>
            </div>

            {#if widthPopoverOpen}
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div
                class="tool-popover width-pop"
                role="dialog"
                aria-label="Custom stroke width"
                tabindex="-1"
                onclick={(e) => e.stopPropagation()}
                onkeydown={(e) => e.key === "Escape" && (widthPopoverOpen = false)}
              >
                <div class="tp-head">
                  <span>Slot #{activeWidthSlot + 1} Size</span>
                  <span class="tp-val">{formatWidthLabel(widthSlots[activeWidthSlot] ?? note.active_width)} px</span>
                </div>

                <div class="tp-preview-box">
                  <span
                    class="stroke-line-preview"
                    style={`height: ${Math.min(30, Math.max(1, widthSlots[activeWidthSlot] ?? note.active_width))}px; background: ${note.active_color}; opacity: ${note.active_pen === "highlighter" ? 0.45 : 1};`}
                  ></span>
                </div>

                <label class="tp-slider-row">
                  <span>Width</span>
                  <input
                    type="range"
                    min="0.5"
                    max="36"
                    step="0.5"
                    value={widthSlots[activeWidthSlot] ?? note.active_width}
                    oninput={(e) =>
                      previewCustomWidth(Number((e.currentTarget as HTMLInputElement).value))}
                    onchange={(e) =>
                      commitCustomWidth(Number((e.currentTarget as HTMLInputElement).value))}
                  />
                </label>

                <div class="tp-num-row">
                  <input
                    type="number"
                    min="0.5"
                    max="48"
                    step="0.5"
                    value={widthSlots[activeWidthSlot] ?? note.active_width}
                    onchange={(e) =>
                      commitCustomWidth(Number((e.currentTarget as HTMLInputElement).value))}
                  />
                  <button type="button" class="tp-btn" onclick={handleResetWidthSlots}>Reset</button>
                  <button type="button" class="tp-btn primary" onclick={() => (widthPopoverOpen = false)}>
                    Done
                  </button>
                </div>
              </div>
            {/if}
          </div>
        </div>

        <div class="bar-right">
          {#if note.selected_stroke_ids.length > 0}
            <button
              type="button"
              class="ws-pill primary"
              onclick={() => void handleCutSelection()}
              title="Cut selected strokes (Del)"
            >
              Cut ({note.selected_stroke_ids.length})
            </button>
          {/if}

          <button
            type="button"
            class="tb-ico"
            disabled={!note.can_undo}
            onclick={() => void handleUndo()}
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
            disabled={!note.can_redo}
            onclick={() => void handleRedo()}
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
            class="ws-pill"
            onclick={() => void handleAddPage()}
            title={`Append new ${paperKind} page`}
          >
            <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 3.2V12.8M3.2 8H12.8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
            </svg>
            <span>Page</span>
          </button>

          <button
            type="button"
            class={[
              "ws-pill",
              p2pRoom.active && p2pRoom.doc_kind === "note"
                ? "live"
                : showFriends && "active",
            ]}
            onclick={() => (showFriends = !showFriends)}
            title="Note Friend P2P Collaboration &amp; Room Chat"
          >
            {#if p2pRoom.active && p2pRoom.doc_kind === "note"}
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
      {/if}
    </div>

    {#if localError}
      <div class="banner err">
        <span>{localError}</span>
        <button type="button" class="banner-x" onclick={() => (localError = null)}>×</button>
      </div>
    {/if}

    <div class="nw-body">
      <div class="canvas-stage" bind:this={stageEl}>
        <canvas
          bind:this={canvasEl}
          class={[
            "note-canvas",
            cursorMode === "eraser" && "eraser-cursor",
            cursorMode === "lasso-move" && "move-cursor",
            cursorMode === "lasso-outside" && "default-cursor",
          ]}
          onpointerdown={handlePointerDown}
          onpointermove={handlePointerMove}
          onpointerup={handlePointerUp}
          onpointerleave={() => {
            hoverPos = null;
            if (eraserActive) scheduleRender();
          }}
          onwheel={handleWheel}
          oncontextmenu={(e) => e.preventDefault()}
        ></canvas>

        <!-- GPU-Synced Text Layer (1:1 pan/zoom with Canvas 2D) -->
        <div
          class={["note-text-world", eraserActive && "pass-through"]}
          bind:this={textWorldEl}
        >
          {#each visibleTextItems as tv (tv.item.id)}
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div
              class={[
                "note-text-box",
                tv.isSelected && "selected",
                tv.isEditing && "editing",
                !tv.item.text && !tv.isEditing && "empty",
              ]}
              style={`left: ${tv.left}px; top: ${tv.top}px; width: ${tv.width}px; z-index: ${tv.item.z_index};`}
              onpointerdown={(e) => handleTextBoxPointerDown(e, tv.item)}
              onpointermove={(e) => handleTextBoxPointerMove(e, tv.item)}
              onpointerup={(e) => handleTextBoxPointerUp(e, tv.item)}
              ondblclick={(e) => {
                e.stopPropagation();
                startEditingText(tv.item);
              }}
              oncontextmenu={(e) => handleTextContextMenu(e, tv.item)}
            >
              {#if tv.isEditing}
                <textarea
                  class="note-text-editor"
                  {@attach autoFocusTextarea}
                  bind:value={editingTextDraft}
                  placeholder="Type text..."
                  style={`color: ${tv.item.color}; font-size: ${tv.item.font_size}px; font-family: ${resolveTextFontCss(tv.item.font_family)}; font-weight: ${tv.item.bold ? 700 : 400}; font-style: ${tv.item.italic ? "italic" : "normal"}; text-decoration: ${tv.item.underline ? "underline" : "none"};`}
                  onblur={() => {
                    if (editingTextId === tv.item.id) {
                      commitTextEdit(tv.item.id, editingTextDraft);
                      if (textContextMenu?.textId !== tv.item.id) {
                        editingTextId = null;
                      }
                    }
                  }}
                  onkeydown={(e) => {
                    if (e.key === "Escape" || (e.key === "Enter" && e.ctrlKey)) {
                      e.preventDefault();
                      commitTextEdit(tv.item.id, editingTextDraft);
                      editingTextId = null;
                    }
                  }}
                ></textarea>
              {:else}
                <div
                  class="note-text-display"
                  style={`color: ${tv.item.color}; font-size: ${tv.item.font_size}px; font-family: ${resolveTextFontCss(tv.item.font_family)}; font-weight: ${tv.item.bold ? 700 : 400}; font-style: ${tv.item.italic ? "italic" : "normal"}; text-decoration: ${tv.item.underline ? "underline" : "none"};`}
                >
                  {tv.item.text || "Double-click to type (Right-click for style)"}
                </div>
              {/if}

              {#if tv.isSelected || tv.isEditing}
                <div
                  class="note-text-resize"
                  title="Drag to resize text width"
                  onpointerdown={(e) => handleTextResizeDown(e, tv.item)}
                  onpointermove={(e) => handleTextResizeMove(e, tv.item)}
                  onpointerup={(e) => handleTextResizeUp(e, tv.item)}
                ></div>
              {/if}
            </div>
          {/each}
        </div>

        {#if scrollThumbPct < 99.5}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            class="note-scrollbar-track"
            bind:this={scrollTrackEl}
            title={`Page ${currentPageNum}/${note?.pages.length ?? 1} — Drag or click to scroll`}
            onpointerdown={handleScrollTrackPointerDown}
            onpointermove={handleScrollTrackPointerMove}
            onpointerup={handleScrollTrackPointerUp}
          >
            <div
              class="note-scrollbar-thumb"
              style={`top: ${scrollTopPct}%; height: ${scrollThumbPct}%;`}
            ></div>
          </div>
        {/if}

        <!-- Floating Minimal Status Toast (only shown when busy/notice/P2P active) -->
        {#if busyMessage || statusNotice || (p2pRoom.active && p2pRoom.doc_kind === "note")}
          <div class="canvas-toast">
            {#if p2pRoom.active && p2pRoom.doc_kind === "note"}
              <span class="toast-p2p">
                <span class="live-dot" aria-hidden="true"></span>
                P2P · {p2pRoom.peers.length} · {p2pRoom.my_role}
              </span>
            {/if}
            {#if busyMessage}
              <span>{busyMessage}</span>
            {:else if statusNotice}
              <span>{statusNotice}</span>
            {/if}
          </div>
        {/if}

        <!-- Floating Bottom-Right Page / Zoom / Shortcuts HUD -->
        <div class="canvas-hud">
          <span class="hud-mono">Page {currentPageNum} / {note?.pages.length ?? 1}</span>
          <span class="hud-sep"></span>
          <button type="button" class="hud-btn" title="Zoom out" onclick={() => stepZoom(1 / 1.15)}>−</button>
          <button type="button" class="hud-btn" title="Reset zoom (Ctrl+Wheel)" onclick={resetZoom}>{zoomDisplay}%</button>
          <button type="button" class="hud-btn" title="Zoom in" onclick={() => stepZoom(1.15)}>+</button>
          <span class="hud-sep"></span>
          <button
            type="button"
            class={["hud-btn", showHints && "active"]}
            title="Canvas shortcuts"
            aria-label="Canvas shortcuts"
            onclick={(e) => {
              e.stopPropagation();
              showHints = !showHints;
              if (showHints) fileMenuOpen = false;
            }}
          >
            ?
          </button>
        </div>

        {#if showHints}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            class="hints-popover"
            role="dialog"
            aria-label="Canvas shortcuts"
            tabindex="-1"
            onclick={(e) => e.stopPropagation()}
            onkeydown={(e) => e.key === "Escape" && (showHints = false)}
          >
            <div class="hints-title">Canvas Shortcuts</div>
            <div class="hint-row"><span>Toggle Stroke Eraser</span><span class="hint-key">Mid-Click</span></div>
            <div class="hint-row"><span>Pan Canvas</span><span class="hint-key">Right-Drag</span></div>
            <div class="hint-row"><span>Lasso Select Strokes</span><span class="hint-key">Shift + Right</span></div>
            <div class="hint-row"><span>Zoom Page</span><span class="hint-key">Ctrl + Wheel</span></div>
          </div>
        {/if}
      </div>

      {#if showFriends}
        <NoteFriendDrawer
          docKind="note"
          room={p2pRoom}
          hasUnsavedChanges={hasUnsavedWorkspace}
          onClose={() => (showFriends = false)}
          onNotice={(msg) => (statusNotice = msg)}
        />
      {/if}
    </div>

    {#if colorWheelOpen}
      <ColorWheelPopover
        slotIndex={activeColorSlot}
        hex={colorSlots[activeColorSlot] ?? "#111111"}
        onPreview={handleColorWheelPreview}
        onChange={handleColorWheelChange}
        onReset={handleResetColorSlots}
        onClose={() => (colorWheelOpen = false)}
      />
    {/if}

    {#if contextMenu}
      <div
        class="ctx-menu"
        style={`left: ${contextMenu.x}px; top: ${contextMenu.y}px`}
        role="menu"
      >
        <button
          type="button"
          class="ctx-primary"
          onclick={() =>
            contextMenu && void handleAddText(contextMenu.pageId, contextMenu.pagePt)}
        >
          + Add Text
        </button>
        <div class="drop-sep"></div>
        <button type="button" onclick={() => void handleUndo()} disabled={!note?.can_undo}>Undo</button>
        <button type="button" onclick={() => void handleRedo()} disabled={!note?.can_redo}>Redo</button>
        <div class="drop-sep"></div>
        <button type="button" onclick={() => void handleAddPage()}>+ Add Page ({paperKind})</button>
        <button type="button" onclick={() => void handleImportPdf(null)}>Import PDF...</button>
        {#if note && note.selected_stroke_ids.length > 0}
          <div class="drop-sep"></div>
          <button type="button" onclick={() => void handleCutSelection()}>Cut Selected Strokes</button>
          <button type="button" onclick={() => void handleClearSelection()}>Clear Selection</button>
        {/if}
        <div class="drop-sep"></div>
        <button type="button" onclick={() => void handleSave(false)}>Save .note</button>
        <button type="button" onclick={() => void handleExportPdf()}>Export as PDF...</button>
      </div>
    {/if}

    {#if textContextMenu && activeContextText}
      <TextContextMenu
        x={textContextMenu.x}
        y={textContextMenu.y}
        color={activeContextText.color}
        fontSize={activeContextText.font_size}
        fontFamily={activeContextText.font_family}
        bold={activeContextText.bold}
        italic={activeContextText.italic}
        underline={activeContextText.underline}
        onEditText={() => startEditingText(activeContextText)}
        onChange={(patch) => patchTextStyle(activeContextText.id, patch)}
        onDuplicate={() => void duplicateTextItem(activeContextText.id)}
        onDelete={() => deleteTextItem(activeContextText.id)}
        onClose={() => (textContextMenu = null)}
      />
    {/if}
  {:else}
    <WorkBoard
      {modeSwitch}
      {p2pRoom}
      {showFriends}
      hasUnsavedWorkspace={hasUnsavedWorkspace}
      onDirtyChange={(dirty) => (workDirty = dirty)}
      onToggleFriends={() => (showFriends = !showFriends)}
      onCloseFriends={() => (showFriends = false)}
      onOpenNoteFile={(path) => {
        if (!confirmDiscardDirty()) return;
        subMode = "note";
        void handleOpenFile(path, true);
      }}
    />
  {/if}
</div>

<style>
  .nw-root {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    background: #141519;
    color: #f4f4f6;
    position: relative;
  }

  .nw-toolbar {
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

  :global(.ws-mode-cluster) {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  :global(.ws-seg-track) {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 3px;
    border-radius: 9px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.08);
    flex-shrink: 0;
  }

  :global(.ws-seg-item) {
    height: 26px;
    padding: 0 9px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: #9ca3af;
    font-size: 12px;
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    white-space: nowrap;
    transition: background 110ms ease, color 110ms ease, border-color 110ms ease;
  }

  :global(.ws-seg-item svg) {
    width: 14px;
    height: 14px;
    flex-shrink: 0;
  }

  :global(.ws-seg-item.mono) {
    font-family: var(--font-mono);
    font-size: 11.5px;
  }

  :global(.ws-seg-item:hover) {
    color: #f4f4f6;
    background: rgba(255, 255, 255, 0.05);
    border-color: transparent;
  }

  :global(.ws-seg-item.active) {
    background: #31333d;
    border-color: rgba(255, 255, 255, 0.16);
    color: #ffffff;
  }

  :global(.ws-seg-item.active-white) {
    background: #ffffff;
    border-color: #ffffff;
    color: #18191e;
    font-weight: 600;
  }

  :global(.ws-pill) {
    height: 30px;
    padding: 0 10px;
    border-radius: 8px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #d4d4d8;
    font-size: 12px;
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    white-space: nowrap;
    transition: background 110ms ease, border-color 110ms ease, color 110ms ease;
  }

  :global(.ws-pill svg) {
    width: 14px;
    height: 14px;
    flex-shrink: 0;
  }

  :global(.ws-pill:hover:not(:disabled)) {
    background: #33353e;
    border-color: rgba(255, 255, 255, 0.2);
    color: #ffffff;
  }

  :global(.ws-pill.active) {
    background: #31333d;
    border-color: rgba(255, 255, 255, 0.26);
    color: #ffffff;
  }

  :global(.ws-pill.primary) {
    background: #ffffff;
    border-color: #ffffff;
    color: #18191e;
    font-weight: 600;
  }

  :global(.ws-pill.primary:hover) {
    background: #e8e9ee;
  }

  :global(.ws-pill.live) {
    background: rgba(31, 157, 85, 0.18);
    border-color: rgba(34, 197, 94, 0.45);
    color: #bbf7d0;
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

  .sep {
    width: 1px;
    height: 18px;
    background: rgba(255, 255, 255, 0.1);
    flex-shrink: 0;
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
    max-width: 210px;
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
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.14);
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
    width: 220px;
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

  .drop-label {
    padding: 4px 9px 2px;
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: #9ca3af;
  }

  .paper-grid {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 4px;
    padding: 4px;
  }

  .paper-opt {
    padding: 5px 8px;
    border-radius: 7px;
    background: #23242a;
    border: 1px solid rgba(255, 255, 255, 0.08);
    font-size: 11.5px;
    color: #d4d4d8;
    text-align: center;
  }

  .paper-opt:hover {
    background: #33353e;
    color: #ffffff;
  }

  .paper-opt.active {
    background: #ffffff;
    color: #18191e;
    border-color: #ffffff;
    font-weight: 600;
  }

  .swatch-strip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 6px;
    border-radius: 9px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.08);
  }

  .swatch {
    width: 17px;
    height: 17px;
    padding: 0;
    border-radius: 50%;
    border: 1.5px solid rgba(255, 255, 255, 0.22);
    transition: transform 100ms ease, box-shadow 100ms ease;
  }

  .swatch:hover {
    transform: scale(1.1);
  }

  .swatch.selected {
    box-shadow: 0 0 0 2px #1a1b20, 0 0 0 3.5px #ffffff;
  }

  .wheel-btn {
    width: 22px;
    height: 22px;
    padding: 0;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: #27282d;
    color: #d4d4d8;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    margin-left: 2px;
  }

  .wheel-btn svg {
    width: 13px;
    height: 13px;
  }

  .wheel-btn:hover,
  .wheel-btn.active {
    background: #33353e;
    border-color: rgba(255, 255, 255, 0.28);
    color: #ffffff;
  }

  .width-btn {
    min-width: 28px;
    height: 26px;
    padding: 0 6px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: #9ca3af;
    font-size: 11px;
    font-family: var(--font-mono);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .width-btn:hover {
    color: #f4f4f6;
    background: rgba(255, 255, 255, 0.05);
    border-color: transparent;
  }

  .width-btn.active {
    background: #31333d;
    border-color: rgba(255, 255, 255, 0.18);
    color: #ffffff;
  }

  .mini-chev {
    width: 10px !important;
    height: 10px !important;
    opacity: 0.72;
    margin-left: -1px;
  }

  .tool-popover {
    position: absolute;
    top: 38px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 62;
    width: 214px;
    padding: 11px;
    border-radius: 12px;
    background: rgba(28, 29, 34, 0.97);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 18px 44px rgba(0, 0, 0, 0.56);
    backdrop-filter: blur(18px);
    display: flex;
    flex-direction: column;
    gap: 9px;
    color: #f4f4f6;
  }

  .tp-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 12px;
    font-weight: 600;
  }

  .tp-val {
    font-family: var(--font-mono);
    font-size: 11px;
    color: #d4d4d8;
    padding: 1px 6px;
    border-radius: 5px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.1);
  }

  .tp-mode-track {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 3px;
    padding: 3px;
    border-radius: 8px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.08);
  }

  .tp-mode-btn {
    height: 25px;
    padding: 0 6px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: #9ca3af;
    font-size: 11.5px;
    font-weight: 500;
  }

  .tp-mode-btn:hover {
    color: #f4f4f6;
    background: rgba(255, 255, 255, 0.05);
    border-color: transparent;
  }

  .tp-mode-btn.active {
    background: #ffffff;
    border-color: #ffffff;
    color: #18191e;
    font-weight: 600;
  }

  .tp-preview-box {
    height: 60px;
    border-radius: 8px;
    background: #f5f5f3;
    border: 1px solid rgba(255, 255, 255, 0.14);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 0 14px;
    overflow: hidden;
  }

  .stroke-line-preview {
    width: 100%;
    border-radius: 999px;
    display: block;
  }

  .eraser-ring-preview {
    border-radius: 50%;
    border: 1.5px solid #18191e;
    background: rgba(24, 25, 30, 0.1);
    box-shadow: 0 0 0 1px rgba(255, 255, 255, 0.85) inset;
    display: block;
  }

  .tp-slider-row {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 11px;
    color: #9ca3af;
  }

  .tp-slider-row input[type="range"] {
    flex: 1;
    min-width: 0;
    accent-color: #ffffff;
    cursor: pointer;
  }

  .tp-preset-row {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 4px;
  }

  .tp-preset-btn {
    height: 26px;
    padding: 0;
    border-radius: 6px;
    background: #25262b;
    border: 1px solid rgba(255, 255, 255, 0.08);
    color: #d4d4d8;
    font-family: var(--font-mono);
    font-size: 11px;
  }

  .tp-preset-btn:hover {
    background: #33353e;
    color: #ffffff;
  }

  .tp-preset-btn.active {
    background: #ffffff;
    border-color: #ffffff;
    color: #18191e;
    font-weight: 600;
  }

  .tp-num-row {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .tp-num-row input[type="number"] {
    flex: 1;
    min-width: 0;
    height: 26px;
    padding: 0 7px;
    border-radius: 7px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #f4f4f6;
    font-family: var(--font-mono);
    font-size: 11.5px;
  }

  .tp-btn {
    height: 26px;
    padding: 0 9px;
    border-radius: 7px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #e4e4e7;
    font-size: 11.5px;
    font-weight: 500;
  }

  .tp-btn:hover {
    background: #33353e;
    border-color: rgba(255, 255, 255, 0.22);
    color: #ffffff;
  }

  .tp-btn.primary {
    background: #ffffff;
    border-color: #ffffff;
    color: #18191e;
    font-weight: 600;
  }

  .note-scrollbar-track {
    position: absolute;
    top: 10px;
    right: 6px;
    bottom: 10px;
    width: 12px;
    border-radius: 6px;
    background: rgba(255, 255, 255, 0.06);
    cursor: pointer;
    z-index: 15;
    touch-action: none;
  }

  .note-scrollbar-track:hover {
    background: rgba(255, 255, 255, 0.14);
  }

  .note-scrollbar-thumb {
    position: absolute;
    left: 2.5px;
    right: 2.5px;
    border-radius: 4px;
    background: rgba(255, 255, 255, 0.48);
    min-height: 24px;
  }

  .note-scrollbar-track:hover .note-scrollbar-thumb {
    background: rgba(255, 255, 255, 0.82);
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

  .nw-body {
    flex: 1;
    min-height: 0;
    display: flex;
    overflow: hidden;
  }

  .canvas-stage {
    flex: 1;
    min-width: 0;
    min-height: 0;
    position: relative;
    overflow: hidden;
    background: #121317;
  }

  .note-canvas {
    display: block;
    width: 100%;
    height: 100%;
    touch-action: none;
    cursor: crosshair;
  }

  .note-canvas.eraser-cursor {
    cursor: none;
  }

  .note-canvas.move-cursor {
    cursor: move;
  }

  .note-canvas.default-cursor {
    cursor: default;
  }

  .canvas-toast {
    position: absolute;
    left: 16px;
    bottom: 14px;
    z-index: 24;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 5px 10px;
    border-radius: 9px;
    background: rgba(28, 29, 34, 0.92);
    border: 1px solid rgba(255, 255, 255, 0.12);
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.4);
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

  .canvas-hud {
    position: absolute;
    right: 26px;
    bottom: 14px;
    z-index: 25;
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
  }

  .hud-mono {
    font-family: var(--font-mono);
    font-size: 11px;
    padding: 0 6px;
    color: #d4d4d8;
    font-variant-numeric: tabular-nums;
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
    right: 26px;
    bottom: 54px;
    z-index: 45;
    width: 264px;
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

  .ctx-menu {
    position: fixed;
    z-index: 60;
    min-width: 184px;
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
    background: transparent;
    color: #d4d4d8;
  }

  .ctx-menu button:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.08);
    color: #ffffff;
  }

  .ctx-menu button:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .ctx-menu button.ctx-primary {
    color: #ffffff;
    font-weight: 600;
    background: rgba(255, 255, 255, 0.06);
  }

  .ctx-menu button.ctx-primary:hover {
    background: rgba(255, 255, 255, 0.14);
  }

  .note-text-world {
    position: absolute;
    inset: 0;
    transform-origin: 0 0;
    pointer-events: none;
    z-index: 12;
  }

  .note-text-world.pass-through .note-text-box {
    pointer-events: none;
  }

  .note-text-box {
    position: absolute;
    pointer-events: auto;
    min-height: 28px;
    padding: 4px 6px;
    border-radius: 5px;
    border: 1px solid transparent;
    cursor: grab;
    box-sizing: border-box;
    transition: border-color 100ms ease, background 100ms ease;
  }

  .note-text-box:hover {
    border-color: rgba(37, 99, 235, 0.35);
    background: rgba(37, 99, 235, 0.04);
  }

  .note-text-box.selected,
  .note-text-box.editing {
    border-color: rgba(37, 99, 235, 0.85);
    background: rgba(255, 255, 255, 0.72);
    box-shadow: 0 2px 10px rgba(0, 0, 0, 0.1);
  }

  .note-text-box.editing {
    cursor: text;
  }

  .note-text-box.empty {
    border: 1px dashed rgba(37, 99, 235, 0.55);
    background: rgba(255, 255, 255, 0.55);
  }

  .note-text-display {
    white-space: pre-wrap;
    word-break: break-word;
    line-height: 1.38;
    min-height: 20px;
    user-select: none;
  }

  .note-text-box.empty .note-text-display {
    opacity: 0.45;
    font-size: 13px !important;
  }

  .note-text-editor {
    width: 100%;
    min-height: 24px;
    padding: 0;
    margin: 0;
    border: none;
    outline: none;
    background: transparent;
    resize: none;
    overflow: hidden;
    line-height: 1.38;
    display: block;
  }

  .note-text-resize {
    position: absolute;
    top: 4px;
    right: -4px;
    bottom: 4px;
    width: 7px;
    border-radius: 4px;
    background: rgba(37, 99, 235, 0.7);
    cursor: ew-resize;
  }
</style>
