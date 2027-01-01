<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import defaultAmaDablamBg from "../assets/dashboard-mountain.webp";
  import {
    aiGetStatus,
    aiSetApiKey,
    aiSwitchProvider,
    aiTestConnection,
    createDesktopShortcut,
    deleteCustomBackground,
    getBackgroundBytes,
    importCustomBackground,
    listBackgrounds,
    openAppRootFolder,
    openBackgroundFolder,
  } from "../lib/api";
  import { SEARCH_ENGINES } from "../lib/icons";
  import { formatKeybindFromEvent } from "../lib/keybinds";
  import { shell, type MainSettingsTab } from "../lib/stores/shell.svelte";
  import {
    DEFAULT_SETTINGS,
    type AiStatusSnapshot,
    type AiTestResult,
    type AppSettings,
    type BackgroundItem,
  } from "../lib/types";

  type BoolSettingKey = {
    [K in keyof AppSettings]: AppSettings[K] extends boolean ? K : never;
  }[keyof AppSettings];

  type KeybindSettingKey =
    | "keybind_search"
    | "keybind_calculator"
    | "keybind_translator"
    | "keybind_timer"
    | "keybind_calendar";

  const NAV_ITEMS: { id: MainSettingsTab; label: string }[] = [
    { id: "general", label: "General" },
    { id: "appearance", label: "Appearance" },
    { id: "controls", label: "Controls" },
    { id: "developer", label: "Developer" },
  ];

  const TOOL_TOGGLES: { key: BoolSettingKey; label: string; desc: string }[] = [
    { key: "tool_calculator_enabled", label: "Calculator", desc: "Floating scientific calculator" },
    { key: "tool_popout_enabled", label: "Split / Pop-out", desc: "Pop active module into its own window" },
    { key: "tool_timer_enabled", label: "Timer", desc: "Floating countdown timer popup" },
    { key: "tool_translate_enabled", label: "Translate", desc: "Quick floating hybrid translator" },
    { key: "tool_calendar_enabled", label: "Calendar", desc: "Floating calendar & agenda popup with Google Calendar web launch" },
    { key: "tool_quick_note_enabled", label: "Quick Note", desc: "One-click blank .note shortcut" },
  ];

  const KEYBIND_ROWS: {
    key: KeybindSettingKey;
    label: string;
    desc: string;
    fallback: string;
  }[] = [
    {
      key: "keybind_search",
      label: "Search Popup",
      desc: "Open quick Spotlight web & workspace search",
      fallback: DEFAULT_SETTINGS.keybind_search,
    },
    {
      key: "keybind_calculator",
      label: "Calculator",
      desc: "Toggle floating Scientific Calculator window",
      fallback: DEFAULT_SETTINGS.keybind_calculator,
    },
    {
      key: "keybind_translator",
      label: "Translator",
      desc: "Toggle floating Quick Translate window",
      fallback: DEFAULT_SETTINGS.keybind_translator,
    },
    {
      key: "keybind_timer",
      label: "Timer",
      desc: "Toggle floating Countdown Timer window",
      fallback: DEFAULT_SETTINGS.keybind_timer,
    },
    {
      key: "keybind_calendar",
      label: "Calendar",
      desc: "Toggle floating Calendar & Google Calendar popup",
      fallback: DEFAULT_SETTINGS.keybind_calendar,
    },
  ];

  let backgrounds = $state<BackgroundItem[]>([]);
  let bgThumbs = $state<Record<string, string>>({});
  let bgLoading = $state(false);
  let bgNotice = $state<string | null>(null);
  let systemNotice = $state<string | null>(null);

  let recordingKey = $state<KeybindSettingKey | null>(null);
  let keybindNotice = $state<string | null>(null);

  let aiStatus = $state<AiStatusSnapshot | null>(null);
  let apiKeyInput = $state("");
  let aiTesting = $state(false);
  let aiTestResult = $state<AiTestResult | null>(null);
  let aiNotice = $state<string | null>(null);

  let disposed = false;
  const createdThumbUrls: string[] = [];

  const aiAgentActive = $derived(
    shell.settings.developer_tools_enabled && shell.settings.ai_agent_enabled,
  );

  function toggleSetting(key: BoolSettingKey) {
    void shell.updateSettings({
      ...shell.settings,
      [key]: !shell.settings[key],
    });
  }

  function updateSettingField(
    key: "default_search_engine" | "active_background" | "ai_provider" | "ai_endpoint" | "ai_model",
    value: string,
  ) {
    if (key === "ai_provider") {
      aiTestResult = null;
      aiNotice = null;
      void aiSwitchProvider(value)
        .then((updated) => {
          shell.settings = updated;
          return refreshAiStatus();
        })
        .catch((err) => {
          aiNotice = String(err);
        });
      return;
    }
    void shell
      .updateSettings({
        ...shell.settings,
        [key]: value,
      })
      .then(() => {
        if (key === "ai_endpoint" || key === "ai_model") {
          aiTestResult = null;
        }
      });
  }

  async function refreshAiStatus() {
    try {
      aiStatus = await aiGetStatus();
    } catch {
      aiStatus = null;
    }
  }

  async function handleSaveApiKey() {
    const trimmed = apiKeyInput.trim();
    if (!trimmed) return;
    aiNotice = null;
    aiTestResult = null;
    try {
      aiStatus = await aiSetApiKey(shell.settings.ai_provider, trimmed);
      apiKeyInput = "";
      aiNotice = "API key saved securely (Windows DPAPI).";
    } catch (err) {
      aiNotice = String(err);
    }
  }

  async function handleClearApiKey() {
    aiNotice = null;
    aiTestResult = null;
    try {
      aiStatus = await aiSetApiKey(shell.settings.ai_provider, "");
      aiNotice = "Stored API key removed.";
    } catch (err) {
      aiNotice = String(err);
    }
  }

  async function handleTestAi() {
    aiTesting = true;
    aiTestResult = null;
    aiNotice = null;
    try {
      aiTestResult = await aiTestConnection();
    } catch (err) {
      aiTestResult = {
        ok: false,
        provider: shell.settings.ai_provider,
        model: shell.settings.ai_model,
        message: String(err),
      };
    } finally {
      aiTesting = false;
    }
  }

  async function loadThumbnails(items: BackgroundItem[]) {
    for (const item of items) {
      if (disposed || bgThumbs[item.file_name]) continue;
      if (item.file_name.toLowerCase() === "ama dablam.webp") {
        bgThumbs = { ...bgThumbs, [item.file_name]: defaultAmaDablamBg };
        continue;
      }
      try {
        const buf = await getBackgroundBytes(item.file_name);
        if (disposed || buf.byteLength === 0) continue;
        const ext = item.file_name.split(".").pop()?.toLowerCase() ?? "webp";
        const mime =
          ext === "png" ? "image/png" : ext === "jpg" || ext === "jpeg" ? "image/jpeg" : "image/webp";
        const url = URL.createObjectURL(new Blob([buf], { type: mime }));
        createdThumbUrls.push(url);
        bgThumbs = { ...bgThumbs, [item.file_name]: url };
      } catch {
        // ignore single thumb read error
      }
    }
  }

  async function refreshBackgrounds() {
    bgLoading = true;
    try {
      const items = await listBackgrounds();
      if (disposed) return;
      backgrounds = items;
      void loadThumbnails(items);
    } catch (err) {
      if (!disposed) bgNotice = String(err);
    } finally {
      if (!disposed) bgLoading = false;
    }
  }

  async function handleSelectBackground(fileName: string) {
    bgNotice = null;
    await shell.updateSettings({
      ...shell.settings,
      active_background: fileName,
    });
  }

  async function handleAddBackground() {
    bgNotice = null;
    try {
      const added = await importCustomBackground();
      if (!added || disposed) return;
      await refreshBackgrounds();
      await handleSelectBackground(added.file_name);
      bgNotice = `Added "${added.title}" to background folder.`;
    } catch (err) {
      if (!disposed) bgNotice = String(err);
    }
  }

  async function handleDeleteBackground(fileName: string, e: MouseEvent) {
    e.stopPropagation();
    bgNotice = null;
    try {
      const remaining = await deleteCustomBackground(fileName);
      if (disposed) return;
      backgrounds = remaining;
      if (shell.settings.active_background.toLowerCase() === fileName.toLowerCase()) {
        await handleSelectBackground("Ama Dablam.webp");
      }
    } catch (err) {
      if (!disposed) bgNotice = String(err);
    }
  }

  async function handleCreateShortcut() {
    systemNotice = null;
    try {
      systemNotice = await createDesktopShortcut();
    } catch (err) {
      systemNotice = String(err);
    }
  }

  function startRecording(key: KeybindSettingKey) {
    recordingKey = key;
    keybindNotice = "Press desired shortcut (e.g. Alt+G, Ctrl+Shift+T, or F8). Press Esc to cancel.";
  }

  function resetSingleKeybind(key: KeybindSettingKey, fallback: string) {
    recordingKey = null;
    keybindNotice = null;
    void shell.updateSettings({
      ...shell.settings,
      [key]: fallback,
    });
  }

  function resetAllKeybinds() {
    recordingKey = null;
    keybindNotice = "Restored default shortcuts.";
    void shell.updateSettings({
      ...shell.settings,
      keybind_search: DEFAULT_SETTINGS.keybind_search,
      keybind_calculator: DEFAULT_SETTINGS.keybind_calculator,
      keybind_translator: DEFAULT_SETTINGS.keybind_translator,
      keybind_timer: DEFAULT_SETTINGS.keybind_timer,
      keybind_calendar: DEFAULT_SETTINGS.keybind_calendar,
    });
  }

  function handleModalKeydown(e: KeyboardEvent) {
    if (recordingKey !== null) {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        recordingKey = null;
        keybindNotice = null;
        return;
      }
      const formatted = formatKeybindFromEvent(e);
      if (!formatted) {
        keybindNotice = "Use Alt / Ctrl + key (or F1–F12).";
        return;
      }
      const conflict = KEYBIND_ROWS.find(
        (r) => r.key !== recordingKey && shell.settings[r.key].toUpperCase() === formatted.toUpperCase(),
      );
      if (conflict) {
        keybindNotice = `"${formatted}" is already assigned to ${conflict.label}.`;
        return;
      }
      const targetKey = recordingKey;
      recordingKey = null;
      keybindNotice = `Saved shortcut: ${formatted}`;
      void shell.updateSettings({
        ...shell.settings,
        [targetKey]: formatted,
      });
      return;
    }

    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      shell.closeMainSettings();
    }
  }

  onMount(() => {
    disposed = false;
    window.addEventListener("keydown", handleModalKeydown, { capture: true });
    void refreshBackgrounds();
    void refreshAiStatus();
  });

  onDestroy(() => {
    disposed = true;
    window.removeEventListener("keydown", handleModalKeydown, { capture: true });
    for (const url of createdThumbUrls) {
      URL.revokeObjectURL(url);
    }
  });
</script>

{#snippet toggleSwitch(checked: boolean, onclick: () => void, label: string, disabled = false)}
  <button
    type="button"
    role="switch"
    aria-checked={checked}
    aria-label={label}
    {disabled}
    class={["sw", checked && "on"]}
    {onclick}
  >
    <span class="sw-knob"></span>
  </button>
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="modal-backdrop"
  onmousedown={(e) => {
    if (e.target === e.currentTarget) {
      shell.closeMainSettings();
    }
  }}
>
  <div class="settings-modal" role="dialog" aria-modal="true" aria-label="Main Settings">
    <!-- Left Category Sidebar -->
    <aside class="ms-sidebar">
      <div class="ms-brand">
        <h2>Settings</h2>
        <span>Schwartz Quartet</span>
      </div>

      <nav class="ms-nav" aria-label="Settings categories">
        {#each NAV_ITEMS as item (item.id)}
          <button
            type="button"
            class={["ms-nav-btn", shell.mainSettingsTab === item.id && "active"]}
            onclick={() => {
              shell.mainSettingsTab = item.id;
              recordingKey = null;
              if (item.id === "appearance" && backgrounds.length === 0) {
                void refreshBackgrounds();
              }
            }}
          >
            {#if item.id === "general"}
              <svg viewBox="0 0 18 18" fill="none" aria-hidden="true">
                <circle cx="9" cy="9" r="2.6" stroke="currentColor" stroke-width="1.5" />
                <path d="M9 2.2V4.1M9 13.9V15.8M2.2 9H4.1M13.9 9H15.8M4.2 4.2L5.5 5.5M12.5 12.5L13.8 13.8M13.8 4.2L12.5 5.5M5.5 12.5L4.2 13.8" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" />
              </svg>
            {:else if item.id === "appearance"}
              <svg viewBox="0 0 18 18" fill="none" aria-hidden="true">
                <rect x="2.5" y="3.2" width="13" height="11.6" rx="2" stroke="currentColor" stroke-width="1.45" />
                <circle cx="6.3" cy="6.8" r="1.2" stroke="currentColor" stroke-width="1.3" />
                <path d="M3.2 12.6L6.8 9.2L9.6 11.7L11.8 9.8L14.8 12.6" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
            {:else if item.id === "controls"}
              <svg viewBox="0 0 18 18" fill="none" aria-hidden="true">
                <rect x="2" y="4.2" width="14" height="9.6" rx="2" stroke="currentColor" stroke-width="1.45" />
                <path d="M4.8 7.6H6.2M8.3 7.6H9.7M11.8 7.6H13.2M5.4 10.6H12.6" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" />
              </svg>
            {:else}
              <svg viewBox="0 0 18 18" fill="none" aria-hidden="true">
                <path d="M6.2 5.4L2.8 9L6.2 12.6M11.8 5.4L15.2 9L11.8 12.6M10 4.2L8 13.8" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
            {/if}
            <span>{item.label}</span>
          </button>
        {/each}
      </nav>

      <div class="ms-side-foot">
        <button
          type="button"
          class="ms-foot-btn"
          onclick={() => void openAppRootFolder()}
          title="Open Schwartz Quartet app data folder"
        >
          Open App Folder ↗
        </button>
      </div>
    </aside>

    <!-- Right Content Area -->
    <div class="ms-main">
      <header class="ms-head">
        <div>
          <h3>
            {shell.mainSettingsTab === "general"
              ? "General"
              : shell.mainSettingsTab === "appearance"
                ? "Appearance"
                : shell.mainSettingsTab === "controls"
                  ? "Controls"
                  : "Developer"}
          </h3>
          <p>
            {shell.mainSettingsTab === "general"
              ? "Navigation behavior, privacy shields, search engine, and Windows desktop integration."
              : shell.mainSettingsTab === "appearance"
                ? "Customize wallpapers from your background folder and manage daily tools."
                : shell.mainSettingsTab === "controls"
                  ? "Customize global shortcuts across Dashboard, Browser webpages, and popup tools."
                  : "Performance HUD and optional AI assistant configuration."}
          </p>
        </div>

        <button
          type="button"
          class="ms-close"
          title="Close Settings (Esc)"
          aria-label="Close Settings"
          onclick={() => shell.closeMainSettings()}
        >
          ×
        </button>
      </header>

      <div class="ms-body">
        {#if shell.mainSettingsTab === "general"}
          <div class="ms-group">
            <div class="ms-row">
              <div class="ms-row-text">
                <strong>Edge Peek</strong>
                <span>Auto-hide left navigation &amp; right tools rail until you hover screen edges.</span>
              </div>
              {@render toggleSwitch(
                shell.settings.edge_peek_enabled,
                () => toggleSetting("edge_peek_enabled"),
                "Toggle Edge Peek",
              )}
            </div>

            <div class="ms-row">
              <div class="ms-row-text">
                <strong>Adblocker</strong>
                <span>Block third-party ad requests and cosmetic ad banners in Browser.</span>
              </div>
              {@render toggleSwitch(
                shell.settings.adblock_enabled,
                () => toggleSetting("adblock_enabled"),
                "Toggle Adblocker",
              )}
            </div>

            <div class="ms-row">
              <div class="ms-row-text">
                <strong>Phishing Protection</strong>
                <span>Guard against malicious domains and suspicious redirects.</span>
              </div>
              {@render toggleSwitch(
                shell.settings.phishing_protection_enabled,
                () => toggleSetting("phishing_protection_enabled"),
                "Toggle Phishing Protection",
              )}
            </div>

            <div class="ms-row">
              <div class="ms-row-text">
                <strong>Study Focus Mode</strong>
                <span>Block distracting social feeds and YouTube Shorts while studying.</span>
              </div>
              {@render toggleSwitch(
                shell.settings.study_focus_enabled,
                () => toggleSetting("study_focus_enabled"),
                "Toggle Study Focus Mode",
              )}
            </div>

            <div class="ms-row">
              <div class="ms-row-text">
                <label for="ms-search-engine"><strong>Search Engine</strong></label>
                <span>Default engine used in Dashboard, Browser omnibox, and Spotlight search.</span>
              </div>
              <select
                id="ms-search-engine"
                class="ms-select"
                value={shell.settings.default_search_engine}
                onchange={(e) => updateSettingField("default_search_engine", e.currentTarget.value)}
              >
                {#each SEARCH_ENGINES as eng (eng.id)}
                  <option value={eng.id}>{eng.label}</option>
                {/each}
              </select>
            </div>
          </div>

          <div class="ms-section-title">Windows Integration</div>
          <div class="ms-group">
            <div class="ms-row">
              <div class="ms-row-text">
                <strong>App Folder &amp; Desktop Shortcut</strong>
                <span>Manage <code>Schwartz Quartet/save</code>, <code>background</code>, and Windows shortcut.</span>
              </div>
              <div class="ms-btn-pair">
                <button type="button" class="ms-btn" onclick={() => void openAppRootFolder()}>
                  Open Folder
                </button>
                <button type="button" class="ms-btn primary" onclick={() => void handleCreateShortcut()}>
                  Create Shortcut
                </button>
              </div>
            </div>
            {#if systemNotice}
              <div class="ms-notice">{systemNotice}</div>
            {/if}
          </div>

        {:else if shell.mainSettingsTab === "appearance"}
          <div class="ms-section-bar">
            <div>
              <div class="ms-section-title inline">Background</div>
              <span class="ms-section-sub">Stored in <code>Schwartz Quartet/background</code></span>
            </div>
            <div class="ms-btn-pair">
              <button type="button" class="ms-btn" onclick={() => void openBackgroundFolder()}>
                Open Folder
              </button>
              <button type="button" class="ms-btn primary" onclick={() => void handleAddBackground()}>
                + Add Image
              </button>
            </div>
          </div>

          {#if bgNotice}
            <div class="ms-notice">{bgNotice}</div>
          {/if}

          <div class="bg-grid">
            {#if bgLoading && backgrounds.length === 0}
              <div class="ms-muted">Loading backgrounds...</div>
            {:else}
              {#each backgrounds as bg (bg.file_name)}
                <!-- svelte-ignore a11y_no_static_element_interactions -->
                <div
                  class={[
                    "bg-card",
                    shell.settings.active_background.toLowerCase() === bg.file_name.toLowerCase() &&
                      "active",
                  ]}
                  role="button"
                  tabindex="0"
                  onclick={() => void handleSelectBackground(bg.file_name)}
                  onkeydown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      void handleSelectBackground(bg.file_name);
                    }
                  }}
                >
                  <div
                    class="bg-thumb"
                    style={bgThumbs[bg.file_name]
                      ? `background-image: url(${bgThumbs[bg.file_name]})`
                      : undefined}
                  >
                    {#if shell.settings.active_background.toLowerCase() === bg.file_name.toLowerCase()}
                      <span class="bg-badge">Active</span>
                    {/if}
                    {#if !bg.is_default}
                      <button
                        type="button"
                        class="bg-del"
                        title="Remove custom background"
                        aria-label={`Remove ${bg.title}`}
                        onclick={(e) => void handleDeleteBackground(bg.file_name, e)}
                      >
                        ×
                      </button>
                    {/if}
                  </div>
                  <div class="bg-meta">
                    <span class="bg-title" title={bg.title}>{bg.title}</span>
                    <span class="bg-tag">{bg.is_default ? "Default" : "Custom"}</span>
                  </div>
                </div>
              {/each}
            {/if}
          </div>

          <div class="ms-section-title">Tools</div>
          <div class="ms-group">
            <div class="ms-row">
              <div class="ms-row-text">
                <strong>Enable Tools Rail</strong>
                <span>Master switch for quick utility buttons on the right edge rail.</span>
              </div>
              {@render toggleSwitch(
                shell.settings.tools_enabled,
                () => toggleSetting("tools_enabled"),
                "Toggle Tools Rail",
              )}
            </div>

            {#each TOOL_TOGGLES as tool (tool.key)}
              <div class={["ms-row sub", !shell.settings.tools_enabled && "dimmed"]}>
                <div class="ms-row-text">
                  <strong>{tool.label}</strong>
                  <span>{tool.desc}</span>
                </div>
                {@render toggleSwitch(
                  shell.settings[tool.key],
                  () => toggleSetting(tool.key),
                  `Toggle ${tool.label}`,
                  !shell.settings.tools_enabled,
                )}
              </div>
            {/each}
          </div>

        {:else if shell.mainSettingsTab === "controls"}
          <div class="ms-section-bar">
            <div>
              <div class="ms-section-title inline">Global Keybinds</div>
              <span class="ms-section-sub">Click a keybind pill and press your preferred shortcut.</span>
            </div>
            <button type="button" class="ms-btn" onclick={resetAllKeybinds}>
              Reset All Defaults
            </button>
          </div>

          {#if keybindNotice}
            <div class="ms-notice">{keybindNotice}</div>
          {/if}

          <div class="ms-group">
            {#each KEYBIND_ROWS as row (row.key)}
              <div class="ms-row">
                <div class="ms-row-text">
                  <strong>{row.label}</strong>
                  <span>{row.desc}</span>
                </div>
                <div class="kb-actions">
                  <button
                    type="button"
                    class={["kb-pill", recordingKey === row.key && "recording"]}
                    onclick={() => startRecording(row.key)}
                  >
                    {recordingKey === row.key ? "Press keys..." : (shell.settings[row.key] || row.fallback)}
                  </button>
                  {#if (shell.settings[row.key] || row.fallback).toUpperCase() !== row.fallback.toUpperCase()}
                    <button
                      type="button"
                      class="ms-btn mini"
                      title={`Reset to ${row.fallback}`}
                      onclick={() => resetSingleKeybind(row.key, row.fallback)}
                    >
                      Reset
                    </button>
                  {/if}
                </div>
              </div>
            {/each}
          </div>

        {:else}
          <div class="ms-group">
            <div class="ms-row">
              <div class="ms-row-text">
                <strong>Enable Developer Tools</strong>
                <span>Unlock FPS diagnostics overlay and optional AI Study Assistant.</span>
              </div>
              {@render toggleSwitch(
                shell.settings.developer_tools_enabled,
                () => toggleSetting("developer_tools_enabled"),
                "Toggle Developer Tools",
              )}
            </div>

            <div class={["ms-row sub", !shell.settings.developer_tools_enabled && "dimmed"]}>
              <div class="ms-row-text">
                <strong>FPS Display</strong>
                <span>Show real-time UI frame rate and frame time in the top bezel.</span>
              </div>
              {@render toggleSwitch(
                shell.settings.show_fps,
                () => toggleSetting("show_fps"),
                "Toggle FPS Display",
                !shell.settings.developer_tools_enabled,
              )}
            </div>

            <div class={["ms-row sub", !shell.settings.developer_tools_enabled && "dimmed"]}>
              <div class="ms-row-text">
                <strong>AI Agent</strong>
                <span>Enable AI summarization in Web Reader and AI Board Agent in .work.</span>
              </div>
              {@render toggleSwitch(
                shell.settings.ai_agent_enabled,
                () => toggleSetting("ai_agent_enabled"),
                "Toggle AI Agent",
                !shell.settings.developer_tools_enabled,
              )}
            </div>
          </div>

          <div class="ms-section-title">AI Provider Configuration</div>
          <div class={["ms-group ai-grid", !aiAgentActive && "dimmed"]}>
            <div class="ms-field">
              <label for="ms-ai-provider">Provider</label>
              <select
                id="ms-ai-provider"
                class="ms-select full"
                disabled={!aiAgentActive}
                value={shell.settings.ai_provider}
                onchange={(e) => updateSettingField("ai_provider", e.currentTarget.value)}
              >
                <option value="ollama">Local (Ollama)</option>
                <option value="openai">OpenAI</option>
                <option value="gemini">Gemini</option>
                <option value="claude">Claude</option>
              </select>
            </div>

            <div class="ms-field">
              <label for="ms-ai-model">Model</label>
              <input
                id="ms-ai-model"
                class="ms-input"
                disabled={!aiAgentActive}
                value={shell.settings.ai_model}
                onchange={(e) => updateSettingField("ai_model", e.currentTarget.value)}
              />
            </div>

            <div class="ms-field span-2">
              <label for="ms-ai-endpoint">Endpoint</label>
              <input
                id="ms-ai-endpoint"
                class="ms-input"
                disabled={!aiAgentActive}
                value={shell.settings.ai_endpoint}
                onchange={(e) => updateSettingField("ai_endpoint", e.currentTarget.value)}
              />
            </div>

            <div class="ms-field span-2">
              <label for="ms-ai-key">
                API Key ({shell.settings.ai_provider})
                {#if aiStatus?.has_api_key}
                  <span class="ms-key-tag">Saved: {aiStatus.api_key_hint}</span>
                {:else if shell.settings.ai_provider === "ollama"}
                  <span class="ms-key-tag">Optional</span>
                {:else}
                  <span class="ms-key-tag">Required</span>
                {/if}
              </label>
              <div class="ms-btn-pair">
                <input
                  id="ms-ai-key"
                  type="password"
                  class="ms-input flex1"
                  disabled={!aiAgentActive}
                  bind:value={apiKeyInput}
                  placeholder={aiStatus?.has_api_key ? "Replace saved key..." : "Paste API key..."}
                />
                <button
                  type="button"
                  class="ms-btn primary"
                  disabled={!aiAgentActive || !apiKeyInput.trim()}
                  onclick={() => void handleSaveApiKey()}
                >
                  Save
                </button>
                {#if aiStatus?.has_api_key}
                  <button
                    type="button"
                    class="ms-btn"
                    disabled={!aiAgentActive}
                    onclick={() => void handleClearApiKey()}
                  >
                    Clear
                  </button>
                {/if}
                <button
                  type="button"
                  class="ms-btn"
                  disabled={!aiAgentActive || aiTesting}
                  onclick={() => void handleTestAi()}
                >
                  {aiTesting ? "Testing..." : "Test"}
                </button>
              </div>
            </div>

            {#if aiNotice}
              <div class="ms-notice span-2">{aiNotice}</div>
            {/if}
            {#if aiTestResult}
              <div class={["ms-notice span-2", aiTestResult.ok ? "ok" : "err"]}>
                {aiTestResult.ok ? "OK" : "Error"}: {aiTestResult.message}
              </div>
            {/if}
          </div>
        {/if}
      </div>
    </div>
  </div>
</div>

<style>
  .modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 90;
    background: rgba(8, 9, 13, 0.72);
    backdrop-filter: blur(8px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
  }

  .settings-modal {
    width: min(840px, 100%);
    height: min(580px, 100%);
    background: #16171b;
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 16px;
    box-shadow: 0 28px 72px rgba(0, 0, 0, 0.65);
    display: flex;
    overflow: hidden;
    color: #f4f4f6;
  }

  .ms-sidebar {
    width: 196px;
    flex-shrink: 0;
    background: #121317;
    border-right: 1px solid rgba(255, 255, 255, 0.08);
    padding: 18px 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .ms-brand {
    padding: 0 8px 6px;
  }

  .ms-brand h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 650;
    color: #ffffff;
    letter-spacing: -0.01em;
  }

  .ms-brand span {
    font-size: 11px;
    color: #71717a;
  }

  .ms-nav {
    display: flex;
    flex-direction: column;
    gap: 4px;
    flex: 1;
  }

  .ms-nav-btn {
    width: 100%;
    height: 36px;
    padding: 0 10px;
    border-radius: 9px;
    border: 1px solid transparent;
    background: transparent;
    color: #a1a1aa;
    font-size: 13px;
    font-weight: 500;
    display: flex;
    align-items: center;
    gap: 9px;
    text-align: left;
  }

  .ms-nav-btn svg {
    width: 16px;
    height: 16px;
    flex-shrink: 0;
  }

  .ms-nav-btn:hover {
    background: rgba(255, 255, 255, 0.06);
    color: #f4f4f6;
  }

  .ms-nav-btn.active {
    background: #23252c;
    border-color: rgba(255, 255, 255, 0.12);
    color: #ffffff;
  }

  .ms-side-foot {
    padding-top: 10px;
    border-top: 1px solid rgba(255, 255, 255, 0.07);
  }

  .ms-foot-btn {
    width: 100%;
    height: 32px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.09);
    background: #1b1c22;
    color: #d4d4d8;
    font-size: 11.5px;
    font-weight: 500;
  }

  .ms-foot-btn:hover {
    background: #262830;
    color: #ffffff;
  }

  .ms-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .ms-head {
    padding: 18px 22px 14px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    flex-shrink: 0;
  }

  .ms-head h3 {
    margin: 0;
    font-size: 17px;
    font-weight: 600;
    color: #ffffff;
  }

  .ms-head p {
    margin: 3px 0 0;
    font-size: 12px;
    color: #9ca3af;
  }

  .ms-close {
    width: 28px;
    height: 28px;
    padding: 0;
    border-radius: 7px;
    border: 1px solid rgba(255, 255, 255, 0.09);
    background: #1e1f25;
    color: #d4d4d8;
    font-size: 17px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .ms-close:hover {
    background: #dc2626;
    border-color: #dc2626;
    color: #ffffff;
  }

  .ms-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 16px 22px 22px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .ms-section-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .ms-section-title {
    font-size: 11.5px;
    font-weight: 650;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: #9ca3af;
    margin-top: 4px;
  }

  .ms-section-title.inline {
    margin-top: 0;
  }

  .ms-section-sub {
    font-size: 11.5px;
    color: #71717a;
  }

  .ms-group {
    background: #1b1c22;
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 12px;
    overflow: hidden;
  }

  .ms-row {
    padding: 12px 14px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.06);
  }

  .ms-row:last-child {
    border-bottom: none;
  }

  .ms-row.sub {
    padding-left: 22px;
    background: rgba(0, 0, 0, 0.14);
  }

  .ms-row-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .ms-row-text strong {
    font-size: 13px;
    font-weight: 550;
    color: #f4f4f6;
  }

  .ms-row-text span {
    font-size: 11.5px;
    color: #9ca3af;
  }

  .dimmed {
    opacity: 0.45;
  }

  .sw {
    width: 40px;
    height: 22px;
    padding: 2px;
    border-radius: 999px;
    border: 1px solid rgba(255, 255, 255, 0.12);
    background: #2c2d35;
    display: inline-flex;
    align-items: center;
    flex-shrink: 0;
    transition: background 140ms ease;
  }

  .sw.on {
    background: #22c55e;
    border-color: #22c55e;
  }

  .sw-knob {
    width: 16px;
    height: 16px;
    border-radius: 999px;
    background: #ffffff;
    transform: translateX(0);
    transition: transform 140ms ease;
  }

  .sw.on .sw-knob {
    transform: translateX(18px);
  }

  .ms-select,
  .ms-input {
    height: 32px;
    padding: 0 10px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.11);
    background: #121317;
    color: #f4f4f6;
    font-size: 12.5px;
  }

  .ms-select.full {
    width: 100%;
  }

  .ms-input.flex1 {
    flex: 1;
    min-width: 0;
  }

  .ms-btn-pair {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .ms-btn {
    height: 30px;
    padding: 0 11px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.11);
    background: #23252c;
    color: #e4e4e7;
    font-size: 12px;
    font-weight: 500;
    white-space: nowrap;
  }

  .ms-btn:hover:not(:disabled) {
    background: #2d3039;
    color: #ffffff;
  }

  .ms-btn.primary {
    background: #f4f4f6;
    border-color: #f4f4f6;
    color: #111215;
    font-weight: 600;
  }

  .ms-btn.primary:hover:not(:disabled) {
    background: #ffffff;
  }

  .ms-btn.mini {
    height: 26px;
    padding: 0 8px;
    font-size: 11px;
  }

  .ms-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .bg-grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
  }

  .bg-card {
    background: #1b1c22;
    border: 1px solid rgba(255, 255, 255, 0.09);
    border-radius: 11px;
    overflow: hidden;
    cursor: pointer;
    transition: border-color 120ms ease, transform 120ms ease;
  }

  .bg-card:hover {
    border-color: rgba(255, 255, 255, 0.28);
    transform: translateY(-1px);
  }

  .bg-card.active {
    border-color: #ffffff;
    box-shadow: 0 0 0 1px rgba(255, 255, 255, 0.55);
  }

  .bg-thumb {
    position: relative;
    height: 92px;
    background-color: #121317;
    background-size: cover;
    background-position: center;
  }

  .bg-badge {
    position: absolute;
    top: 6px;
    left: 6px;
    font-size: 10px;
    font-weight: 650;
    padding: 2px 7px;
    border-radius: 999px;
    background: rgba(17, 18, 22, 0.86);
    border: 1px solid rgba(255, 255, 255, 0.24);
    color: #ffffff;
  }

  .bg-del {
    position: absolute;
    top: 6px;
    right: 6px;
    width: 22px;
    height: 22px;
    padding: 0;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.16);
    background: rgba(17, 18, 22, 0.82);
    color: #e4e4e7;
    font-size: 13px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .bg-del:hover {
    background: #dc2626;
    border-color: #dc2626;
    color: #ffffff;
  }

  .bg-meta {
    padding: 7px 9px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .bg-title {
    font-size: 12px;
    font-weight: 550;
    color: #f4f4f6;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .bg-tag {
    font-size: 10px;
    color: #71717a;
    flex-shrink: 0;
  }

  .kb-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .kb-pill {
    min-width: 104px;
    height: 30px;
    padding: 0 12px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: #121317;
    color: #f4f4f6;
    font-family: var(--font-mono);
    font-size: 12px;
    font-weight: 600;
  }

  .kb-pill:hover {
    border-color: rgba(255, 255, 255, 0.34);
    background: #1e2028;
  }

  .kb-pill.recording {
    background: #f4f4f6;
    color: #111215;
    border-color: #ffffff;
  }

  .ms-notice {
    padding: 8px 12px;
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.05);
    border: 1px solid rgba(255, 255, 255, 0.1);
    font-size: 12px;
    color: #d4d4d8;
  }

  .ms-notice.ok {
    border-color: rgba(34, 197, 94, 0.35);
    color: #86efac;
  }

  .ms-notice.err {
    border-color: rgba(248, 113, 113, 0.35);
    color: #fca5a5;
  }

  .ms-muted {
    font-size: 12.5px;
    color: #71717a;
  }

  .ai-grid {
    padding: 14px;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }

  .ms-field {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .ms-field.span-2 {
    grid-column: span 2;
  }

  .ms-field label {
    font-size: 11.5px;
    color: #a1a1aa;
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .ms-key-tag {
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: #71717a;
  }
</style>
