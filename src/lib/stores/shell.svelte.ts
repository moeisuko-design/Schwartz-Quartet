import defaultAmaDablamBg from "../../assets/dashboard-mountain.webp";
import defaultAmaDablamBlurBg from "../../assets/dashboard-mountain-blur.webp";
import {
  getBackgroundBytes,
  getDashboardSnapshot,
  getSettings,
  onModulesChanged,
  onSettingsChanged,
  onTimerStateChanged,
  popoutModule,
  removeBookmark,
  removeRecentFile,
  saveSettings,
  switchModule,
  timerGetState,
  toggleCalculatorPopup,
  toggleCalendarPopup,
  toggleSpotlightPopup,
  toggleTimerPopup,
  toggleTranslatePopup,
  upsertBookmark,
  upsertRecentFile,
  workspaceUnsavedStatus,
} from "../api";
import {
  DEFAULT_SETTINGS,
  type AppSettings,
  type Bookmark,
  type BrowserStateSnapshot,
  type BrowserTabInfo,
  type DownloadNotice,
  type FileKind,
  type ModuleId,
  type ModuleUsage,
  type RecentFile,
  type TimerStateSnapshot,
} from "../types";

const VALID_MODULES: ReadonlySet<string> = new Set([
  "dashboard",
  "browser",
  "note_work",
  "chess",
]);

export type PopupMode = "calc" | "spotlight" | "translate" | "timer" | "calendar" | null;
export type MainSettingsTab = "general" | "appearance" | "controls" | "developer";

export interface BrowserShellBridge {
  openNewTab: (initialInput?: string) => Promise<void>;
  switchTab: (tabId: number) => Promise<void>;
  closeTab: (tabId: number) => Promise<void>;
  hibernateTab: (tabId: number) => Promise<void>;
  openUrl: (url: string) => Promise<void>;
  bookmarkCurrent: () => Promise<void>;
}

function readInitialWindowParams(): {
  module: ModuleId;
  isPopout: boolean;
  popupMode: PopupMode;
} {
  const params = new URLSearchParams(window.location.search);
  const rawModule = params.get("module") ?? "dashboard";
  const module = VALID_MODULES.has(rawModule) ? (rawModule as ModuleId) : "dashboard";
  const isPopout = params.get("popout") === "1";
  const rawPopup = params.get("popup");
  const popupMode: PopupMode =
    rawPopup === "calc"
      ? "calc"
      : rawPopup === "spotlight"
        ? "spotlight"
        : rawPopup === "translate"
          ? "translate"
          : rawPopup === "timer"
            ? "timer"
            : rawPopup === "calendar"
              ? "calendar"
              : null;
  return { module, isPopout, popupMode };
}

class ShellStore {
  activeModule = $state<ModuleId>("dashboard");
  isPopout = $state<boolean>(false);
  popupMode = $state<PopupMode>(null);

  recentFiles = $state<RecentFile[]>([]);
  bookmarks = $state<Bookmark[]>([]);
  settings = $state<AppSettings>({ ...DEFAULT_SETTINGS });
  activeModules = $state<ModuleUsage[]>([]);

  // Workspace Hub vs Editor routing
  workspaceView = $state<"hub" | "editor">("hub");
  pendingBrowserUrl = $state<string | null>(null);
  pendingBrowserTabSwitchId = $state<number | null>(null);
  pendingNoteOpenPath = $state<string | null>(null);
  pendingWorkOpenPath = $state<string | null>(null);
  pendingNoteWorkTab = $state<"note" | "work" | null>(null);
  pendingCreateKind = $state<"note" | "work" | null>(null);
  pendingOpenFriends = $state<boolean>(false);

  // Shared Browser state for Edge Peek & ChildWebView2 viewport inset calculation
  browserTabs = $state<BrowserTabInfo[]>([]);
  browserActiveTabId = $state<number | null>(null);
  browserBlockedCount = $state<number>(0);
  browserHtmlFullscreen = $state<boolean>(false);
  downloads = $state<DownloadNotice[]>([]);
  downloadsOpen = $state<boolean>(false);

  // Edge Peek & overlay UI state (used by App.svelte to inset ChildWebView2 cleanly)
  leftPeekOpen = $state<boolean>(false);
  rightRailOpen = $state<boolean>(false);
  settingsOpen = $state<boolean>(false);
  mainSettingsOpen = $state<boolean>(false);
  mainSettingsTab = $state<MainSettingsTab>("general");
  focusTimerOpen = $state<boolean>(false);
  browserTopPeekOpen = $state<boolean>(false);

  // Active wallpaper URLs (instantly initialized to Ama Dablam, dynamically switched from background/)
  backgroundUrl = $state<string>(defaultAmaDablamBg);
  backgroundBlurUrl = $state<string>(defaultAmaDablamBlurBg);

  // Live floating timer status mirrored across windows
  timerSnapshot = $state<TimerStateSnapshot>({
    duration_ms: 25 * 60 * 1000,
    remaining_ms: 25 * 60 * 1000,
    end_at_ms: null,
    status: "idle",
    label: "Timer",
  });

  // Built-in lightweight study Pomodoro timer
  focusTimerSeconds = $state<number>(25 * 60);
  focusTimerRunning = $state<boolean>(false);

  errorMessage = $state<string | null>(null);
  ready = $state<boolean>(false);

  isBrowserShowingWebpage = $derived.by(() => {
    if (this.activeModule !== "browser") return false;
    const active = this.browserTabs.find((t) => t.id === this.browserActiveTabId);
    return Boolean(active && !active.hibernated && active.url !== "about:blank");
  });

  activeBrowserTab = $derived(
    this.browserTabs.find((t) => t.id === this.browserActiveTabId) ?? null,
  );

  private browserBridge: BrowserShellBridge | null = null;
  private unlistenModules: (() => void) | null = null;
  private unlistenSettings: (() => void) | null = null;
  private unlistenTimer: (() => void) | null = null;
  private timerInterval: ReturnType<typeof setInterval> | null = null;
  private bgBlobUrl: string | null = null;
  private bgBlurBlobUrl: string | null = null;
  private loadedBgName: string = "Ama Dablam.webp";
  private bgLoadSeq = 0;
  private disposed = false;

  constructor() {
    const initial = readInitialWindowParams();
    this.activeModule = initial.module;
    this.isPopout = initial.isPopout;
    this.popupMode = initial.popupMode;
  }

  private async runSafely(task: () => Promise<void>): Promise<boolean> {
    try {
      this.errorMessage = null;
      await task();
      return true;
    } catch (err) {
      this.errorMessage = String(err);
      return false;
    }
  }

  async init(): Promise<void> {
    this.disposed = false;
    await this.runSafely(async () => {
      const snapshot = await getDashboardSnapshot();
      if (this.disposed) return;
      this.recentFiles = snapshot.recent_files;
      this.bookmarks = snapshot.bookmarks;
      this.settings = { ...DEFAULT_SETTINGS, ...snapshot.settings };
      this.activeModules = snapshot.active_modules;
      void this.loadActiveBackground(this.settings.active_background);

      try {
        const tm = await timerGetState();
        if (!this.disposed) this.timerSnapshot = tm;
      } catch {
        // ignore initial timer load error
      }

      const off = await onModulesChanged((usage) => {
        if (!this.disposed) {
          this.activeModules = usage;
        }
      });
      if (this.disposed) {
        off();
        return;
      }
      this.unlistenModules?.();
      this.unlistenModules = off;

      const offSettings = await onSettingsChanged((next) => {
        if (!this.disposed) {
          const prevBg = this.settings.active_background;
          this.settings = { ...DEFAULT_SETTINGS, ...next };
          if (this.settings.active_background !== prevBg) {
            void this.loadActiveBackground(this.settings.active_background);
          }
        }
      });
      if (this.disposed) {
        offSettings();
        return;
      }
      this.unlistenSettings?.();
      this.unlistenSettings = offSettings;

      const offTimer = await onTimerStateChanged((tm) => {
        if (!this.disposed) {
          this.timerSnapshot = tm;
        }
      });
      if (this.disposed) {
        offTimer();
        return;
      }
      this.unlistenTimer?.();
      this.unlistenTimer = offTimer;

      this.ready = true;
    });
  }

  async initPopupSettings(): Promise<void> {
    this.disposed = false;
    try {
      const loaded = await getSettings();
      if (!this.disposed) {
        this.settings = { ...DEFAULT_SETTINGS, ...loaded };
      }
      const off = await onSettingsChanged((next) => {
        if (!this.disposed) {
          this.settings = { ...DEFAULT_SETTINGS, ...next };
        }
      });
      if (this.disposed) {
        off();
        return;
      }
      this.unlistenSettings?.();
      this.unlistenSettings = off;
    } catch {
      // ignore outside desktop
    }
  }

  private revokeBackgroundBlobs(): void {
    if (this.bgBlobUrl) {
      URL.revokeObjectURL(this.bgBlobUrl);
      this.bgBlobUrl = null;
    }
    if (this.bgBlurBlobUrl) {
      URL.revokeObjectURL(this.bgBlurBlobUrl);
      this.bgBlurBlobUrl = null;
    }
  }

  private async buildBlurredBlobUrl(imgUrl: string): Promise<string | null> {
    try {
      const img = new Image();
      await new Promise<void>((resolve, reject) => {
        img.onload = () => resolve();
        img.onerror = () => reject(new Error("blur decode failed"));
        img.src = imgUrl;
      });
      const bw = 128;
      const bh = Math.max(64, Math.round((img.naturalHeight / Math.max(1, img.naturalWidth)) * bw));
      const c = document.createElement("canvas");
      c.width = bw;
      c.height = bh;
      const ctx = c.getContext("2d");
      if (!ctx) return null;
      ctx.filter = "blur(8px)";
      ctx.drawImage(img, -12, -12, bw + 24, bh + 24);
      const blob = await new Promise<Blob | null>((resolve) =>
        c.toBlob((b) => resolve(b), "image/webp", 0.78),
      );
      return blob ? URL.createObjectURL(blob) : null;
    } catch {
      return null;
    }
  }

  async loadActiveBackground(fileName: string): Promise<void> {
    const clean = (fileName || "Ama Dablam.webp").trim() || "Ama Dablam.webp";
    if (clean === this.loadedBgName && (this.bgBlobUrl !== null || clean === "Ama Dablam.webp")) {
      return;
    }
    const seq = ++this.bgLoadSeq;

    if (clean.toLowerCase() === "ama dablam.webp") {
      this.revokeBackgroundBlobs();
      this.loadedBgName = "Ama Dablam.webp";
      this.backgroundUrl = defaultAmaDablamBg;
      this.backgroundBlurUrl = defaultAmaDablamBlurBg;
      return;
    }

    try {
      const buf = await getBackgroundBytes(clean);
      if (this.disposed || seq !== this.bgLoadSeq || buf.byteLength === 0) return;
      const ext = clean.split(".").pop()?.toLowerCase() ?? "webp";
      const mime =
        ext === "png" ? "image/png" : ext === "jpg" || ext === "jpeg" ? "image/jpeg" : "image/webp";
      const nextUrl = URL.createObjectURL(new Blob([buf], { type: mime }));
      const nextBlur = await this.buildBlurredBlobUrl(nextUrl);
      if (this.disposed || seq !== this.bgLoadSeq) {
        URL.revokeObjectURL(nextUrl);
        if (nextBlur) URL.revokeObjectURL(nextBlur);
        return;
      }
      this.revokeBackgroundBlobs();
      this.bgBlobUrl = nextUrl;
      this.bgBlurBlobUrl = nextBlur;
      this.loadedBgName = clean;
      this.backgroundUrl = nextUrl;
      this.backgroundBlurUrl = nextBlur ?? nextUrl;
    } catch {
      // keep existing background on transient read failure
    }
  }

  openMainSettings(tab: MainSettingsTab = "general"): void {
    this.mainSettingsTab = tab;
    this.settingsOpen = false;
    this.focusTimerOpen = false;
    this.leftPeekOpen = false;
    this.rightRailOpen = false;
    this.mainSettingsOpen = true;
  }

  closeMainSettings(): void {
    this.mainSettingsOpen = false;
  }

  async refreshSnapshot(): Promise<void> {
    await this.runSafely(async () => {
      const snapshot = await getDashboardSnapshot();
      if (this.disposed) return;
      this.recentFiles = snapshot.recent_files;
      this.bookmarks = snapshot.bookmarks;
      this.activeModules = snapshot.active_modules;
    });
  }

  dispose(): void {
    this.disposed = true;
    this.stopFocusTimerInterval();
    this.revokeBackgroundBlobs();
    this.unlistenModules?.();
    this.unlistenModules = null;
    this.unlistenSettings?.();
    this.unlistenSettings = null;
    this.unlistenTimer?.();
    this.unlistenTimer = null;
    this.browserBridge = null;
  }

  registerBrowserBridge(bridge: BrowserShellBridge | null): void {
    this.browserBridge = bridge;
  }

  syncBrowserSnapshot(snapshot: BrowserStateSnapshot): void {
    this.browserTabs = snapshot.tabs;
    this.browserActiveTabId = snapshot.active_tab_id;
    this.browserBlockedCount = snapshot.blocked_count;
    this.browserHtmlFullscreen =
      Boolean(snapshot.html_fullscreen) && this.activeModule === "browser";
  }

  upsertDownload(notice: DownloadNotice): void {
    const idx = this.downloads.findIndex((d) => d.id === notice.id);
    if (idx >= 0) {
      this.downloads = this.downloads.map((d, i) => (i === idx ? notice : d));
    } else {
      this.downloads = [notice, ...this.downloads].slice(0, 20);
    }
  }

  dismissDownload(id: number): void {
    this.downloads = this.downloads.filter((d) => d.id !== id);
  }

  closeAllOverlays(): void {
    this.leftPeekOpen = false;
    this.rightRailOpen = false;
    this.settingsOpen = false;
    this.focusTimerOpen = false;
  }

  async openModule(module: ModuleId): Promise<void> {
    if (module === "note_work" && this.activeModule !== "note_work") {
      // Entering Workspace from another module lands on Save All Hub unless an explicit file/create is pending
      if (
        !this.pendingNoteOpenPath &&
        !this.pendingWorkOpenPath &&
        !this.pendingCreateKind &&
        !this.pendingOpenFriends
      ) {
        this.workspaceView = "hub";
      }
    }
    if (this.activeModule === module) return;
    await this.runSafely(async () => {
      this.activeModules = await switchModule(module);
      this.activeModule = module;
      if (module !== "browser") {
        this.browserHtmlFullscreen = false;
      }
    });
  }

  async openWorkspaceHub(): Promise<void> {
    this.workspaceView = "hub";
    await this.openModule("note_work");
  }

  async openBookmarkInBrowser(url: string): Promise<void> {
    if (this.activeModule === "browser" && this.browserBridge) {
      await this.browserBridge.openUrl(url);
      return;
    }
    this.pendingBrowserUrl = url;
    await this.openModule("browser");
  }

  async openSearchInBrowser(query: string): Promise<void> {
    const clean = query.trim();
    if (this.activeModule === "browser" && this.browserBridge && clean) {
      if (this.activeBrowserTab && this.activeBrowserTab.url !== "about:blank") {
        await this.browserBridge.openNewTab(clean);
      } else {
        await this.browserBridge.openUrl(clean);
      }
      return;
    }
    if (clean) {
      this.pendingBrowserUrl = clean;
    }
    await this.openModule("browser");
  }

  async openBrowserNewTab(initialInput = ""): Promise<void> {
    if (this.activeModule === "browser" && this.browserBridge) {
      await this.browserBridge.openNewTab(initialInput);
      return;
    }
    if (initialInput.trim()) {
      this.pendingBrowserUrl = initialInput.trim();
    }
    await this.openModule("browser");
  }

  async switchBrowserTab(tabId: number): Promise<void> {
    if (this.activeModule === "browser" && this.browserBridge) {
      await this.browserBridge.switchTab(tabId);
      return;
    }
    this.pendingBrowserTabSwitchId = tabId;
    await this.openModule("browser");
  }

  async closeBrowserTab(tabId: number): Promise<void> {
    if (this.browserBridge) {
      await this.browserBridge.closeTab(tabId);
    }
  }

  async hibernateBrowserTab(tabId: number): Promise<void> {
    if (this.browserBridge) {
      await this.browserBridge.hibernateTab(tabId);
    }
  }

  async bookmarkCurrentBrowserTab(): Promise<void> {
    if (this.browserBridge) {
      await this.browserBridge.bookmarkCurrent();
    }
  }

  async confirmDiscardIfDirty(kind: "note" | "work"): Promise<boolean> {
    try {
      const status = await workspaceUnsavedStatus();
      const dirty = kind === "note" ? status.note_dirty : status.work_dirty;
      if (!dirty) return true;
      const fallback = kind === "note" ? "Untitled Note" : "Untitled Work";
      const title = (kind === "note" ? status.note_title : status.work_title).trim() || fallback;
      return window.confirm(
        `"${title}" has unsaved changes. Discard unsaved changes and continue?`,
      );
    } catch {
      return true;
    }
  }

  async openFileInNoteWork(path: string): Promise<boolean> {
    if (!(await this.confirmDiscardIfDirty("note"))) return false;
    this.pendingNoteOpenPath = path;
    this.pendingNoteWorkTab = "note";
    this.workspaceView = "editor";
    await this.openModule("note_work");
    return true;
  }

  async openWorkFileInNoteWork(path: string): Promise<boolean> {
    if (!(await this.confirmDiscardIfDirty("work"))) return false;
    this.pendingWorkOpenPath = path;
    this.pendingNoteWorkTab = "work";
    this.workspaceView = "editor";
    await this.openModule("note_work");
    return true;
  }

  async openWorkspaceFile(path: string, kind: "note" | "work" | "pdf"): Promise<boolean> {
    if (kind === "work") {
      return this.openWorkFileInNoteWork(path);
    }
    return this.openFileInNoteWork(path);
  }

  async createNewNoteInWorkspace(): Promise<boolean> {
    if (!(await this.confirmDiscardIfDirty("note"))) return false;
    this.pendingCreateKind = "note";
    this.pendingNoteWorkTab = "note";
    this.workspaceView = "editor";
    await this.openModule("note_work");
    return true;
  }

  async createNewWorkInWorkspace(): Promise<boolean> {
    if (!(await this.confirmDiscardIfDirty("work"))) return false;
    this.pendingCreateKind = "work";
    this.pendingNoteWorkTab = "work";
    this.workspaceView = "editor";
    await this.openModule("note_work");
    return true;
  }

  async openFriendsInWorkspace(): Promise<void> {
    this.pendingOpenFriends = true;
    this.workspaceView = "editor";
    await this.openModule("note_work");
  }

  async popoutCurrent(): Promise<void> {
    if (this.activeModule === "dashboard" || this.isPopout) return;
    await this.runSafely(async () => {
      await popoutModule(this.activeModule);
      this.activeModule = "dashboard";
    });
  }

  async toggleCalculator(): Promise<void> {
    if (
      this.popupMode === null &&
      !(this.settings.tools_enabled && this.settings.tool_calculator_enabled)
    ) {
      return;
    }
    await this.runSafely(async () => {
      await toggleCalculatorPopup();
    });
  }

  async toggleSpotlight(): Promise<void> {
    await this.runSafely(async () => {
      await toggleSpotlightPopup();
    });
  }

  async toggleTranslate(): Promise<void> {
    if (
      this.popupMode === null &&
      !(this.settings.tools_enabled && this.settings.tool_translate_enabled)
    ) {
      return;
    }
    await this.runSafely(async () => {
      await toggleTranslatePopup();
    });
  }

  async toggleTimerPopup(): Promise<void> {
    if (
      this.popupMode === null &&
      !(this.settings.tools_enabled && this.settings.tool_timer_enabled)
    ) {
      return;
    }
    await this.runSafely(async () => {
      await toggleTimerPopup();
    });
  }

  async toggleCalendar(): Promise<void> {
    if (
      this.popupMode === null &&
      !(this.settings.tools_enabled && this.settings.tool_calendar_enabled)
    ) {
      return;
    }
    await this.runSafely(async () => {
      await toggleCalendarPopup();
    });
  }

  private stopFocusTimerInterval(): void {
    if (this.timerInterval !== null) {
      clearInterval(this.timerInterval);
      this.timerInterval = null;
    }
  }

  toggleFocusTimerRunning(): void {
    if (this.focusTimerRunning) {
      this.focusTimerRunning = false;
      this.stopFocusTimerInterval();
      return;
    }
    if (this.focusTimerSeconds <= 0) {
      this.focusTimerSeconds = 25 * 60;
    }
    this.focusTimerRunning = true;
    this.stopFocusTimerInterval();
    this.timerInterval = setInterval(() => {
      if (this.focusTimerSeconds > 1) {
        this.focusTimerSeconds -= 1;
      } else {
        this.focusTimerSeconds = 0;
        this.focusTimerRunning = false;
        this.stopFocusTimerInterval();
      }
    }, 1000);
  }

  resetFocusTimer(minutes = 25): void {
    this.focusTimerRunning = false;
    this.stopFocusTimerInterval();
    this.focusTimerSeconds = minutes * 60;
  }

  async addBookmark(url: string, title: string, folder: string): Promise<boolean> {
    const cleanUrl = url.trim();
    if (!cleanUrl || /^(about|javascript|data):/i.test(cleanUrl)) return false;
    const normalizedUrl = /^https?:\/\//i.test(cleanUrl) ? cleanUrl : `https://${cleanUrl}`;
    const cleanTitle = title.trim() || normalizedUrl;
    return this.runSafely(async () => {
      const saved = await upsertBookmark(normalizedUrl, cleanTitle, folder.trim());
      this.bookmarks = [saved, ...this.bookmarks.filter((b) => b.id !== saved.id)];
    });
  }

  async deleteBookmark(id: number): Promise<void> {
    await this.runSafely(async () => {
      await removeBookmark(id);
      this.bookmarks = this.bookmarks.filter((b) => b.id !== id);
    });
  }

  async recordRecentFile(path: string, title: string, kind: FileKind): Promise<boolean> {
    const cleanPath = path.trim();
    if (!cleanPath) return false;
    return this.runSafely(async () => {
      const saved = await upsertRecentFile(cleanPath, title.trim() || cleanPath, kind);
      this.recentFiles = [saved, ...this.recentFiles.filter((f) => f.id !== saved.id)];
    });
  }

  async deleteRecentFile(id: number): Promise<void> {
    await this.runSafely(async () => {
      await removeRecentFile(id);
      this.recentFiles = this.recentFiles.filter((f) => f.id !== id);
    });
  }

  async updateSettings(next: AppSettings): Promise<void> {
    const payload = { ...next };
    const prevBg = this.settings.active_background;
    await this.runSafely(async () => {
      await saveSettings(payload);
      this.settings = payload;
      if (payload.active_background !== prevBg) {
        void this.loadActiveBackground(payload.active_background);
      }
    });
  }
}

export const shell = new ShellStore();
