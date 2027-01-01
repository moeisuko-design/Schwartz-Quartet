<script lang="ts">
  import { onMount } from "svelte";
  import { aiGetStatus, aiSetApiKey, aiSwitchProvider, aiTestConnection } from "../lib/api";
  import { SEARCH_ENGINES } from "../lib/icons";
  import { shell } from "../lib/stores/shell.svelte";
  import type { AiStatusSnapshot, AiTestResult, AppSettings } from "../lib/types";

  let { onClose }: { onClose: () => void } = $props();

  type BoolSettingKey = {
    [K in keyof AppSettings]: AppSettings[K] extends boolean ? K : never;
  }[keyof AppSettings];

  let showToolsMenu = $state(false);
  let aiExpanded = $state(false);
  let devToolsExpanded = $state(false);

  const aiAgentActive = $derived(
    shell.settings.developer_tools_enabled && shell.settings.ai_agent_enabled,
  );

  let aiStatus = $state<AiStatusSnapshot | null>(null);
  let apiKeyInput = $state("");
  let aiTesting = $state(false);
  let aiTestResult = $state<AiTestResult | null>(null);
  let aiNotice = $state<string | null>(null);

  const TOOL_TOGGLES: { key: BoolSettingKey; label: string }[] = [
    { key: "tool_calculator_enabled", label: "Calculator" },
    { key: "tool_popout_enabled", label: "Split / Pop-out" },
    { key: "tool_timer_enabled", label: "Focus Timer" },
    { key: "tool_translate_enabled", label: "Translate" },
    { key: "tool_calendar_enabled", label: "Calendar" },
    { key: "tool_quick_note_enabled", label: "Quick Note" },
  ];

  function toggleSetting(key: BoolSettingKey) {
    void shell.updateSettings({
      ...shell.settings,
      [key]: !shell.settings[key],
    });
  }

  function updateSettingField(
    key: "default_search_engine" | "ai_provider" | "ai_endpoint" | "ai_model",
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
          void refreshAiStatus();
        }
      });
  }

  async function refreshAiStatus() {
    try {
      aiStatus = await aiGetStatus();
    } catch {
      // ignore outside desktop runtime
    }
  }

  async function handleSaveApiKey() {
    aiNotice = null;
    try {
      aiStatus = await aiSetApiKey(shell.settings.ai_provider, apiKeyInput);
      apiKeyInput = "";
      aiNotice = aiStatus.has_api_key
        ? "API key encrypted (Windows DPAPI) & saved locally."
        : "API key cleared.";
    } catch (err) {
      aiNotice = String(err);
    }
  }

  async function handleClearApiKey() {
    apiKeyInput = "";
    await handleSaveApiKey();
  }

  async function handleTestAi() {
    aiTesting = true;
    aiTestResult = null;
    aiNotice = null;
    try {
      aiTestResult = await aiTestConnection();
    } catch (err) {
      aiTestResult = { ok: false, message: String(err), models: [] };
    } finally {
      aiTesting = false;
    }
  }

  onMount(() => {
    if (aiAgentActive) {
      void refreshAiStatus();
    }
  });

  $effect(() => {
    if (aiAgentActive && devToolsExpanded && aiExpanded && !aiStatus) {
      void refreshAiStatus();
    }
  });
</script>

{#snippet toggleSwitch(
  checked: boolean,
  onchange: () => void,
  ariaLabel: string,
  disabled: boolean = false,
)}
  <button
    type="button"
    role="switch"
    aria-checked={checked}
    aria-label={ariaLabel}
    {disabled}
    class={["sw", checked && "on", disabled && "disabled"]}
    onclick={onchange}
  >
    <span class="sw-knob">
      {#if checked}
        <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
          <path
            d="M2.5 6.2L5 8.6L9.5 3.6"
            stroke="currentColor"
            stroke-width="2"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
      {:else}
        <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
          <path
            d="M3.5 3.5L8.5 8.5M8.5 3.5L3.5 8.5"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
          />
        </svg>
      {/if}
    </span>
  </button>
{/snippet}

<aside class="settings-popover" aria-label="Settings">
  <div class="pop-header">
    <span class="pop-title">Setting</span>
    <div class="pop-header-actions">
      <button
        type="button"
        class="pop-main-btn"
        title="Open Main Settings (General, Appearance, Controls, Developer)"
        onclick={() => {
          onClose();
          shell.openMainSettings("general");
        }}
      >
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path
            d="M3 4h10M3 8h10M3 12h10"
            stroke="currentColor"
            stroke-width="1.4"
            stroke-linecap="round"
          />
          <circle cx="6" cy="4" r="1.4" fill="#1c1d22" stroke="currentColor" stroke-width="1.3" />
          <circle cx="10.5" cy="8" r="1.4" fill="#1c1d22" stroke="currentColor" stroke-width="1.3" />
          <circle cx="7" cy="12" r="1.4" fill="#1c1d22" stroke="currentColor" stroke-width="1.3" />
        </svg>
        <span>All Settings</span>
      </button>
      <button
        type="button"
        class="pop-close"
        aria-label="Close Settings"
        title="Close Settings"
        onclick={onClose}
      >
        <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
          <path d="M3.2 3.2L10.8 10.8M10.8 3.2L3.2 10.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
      </button>
    </div>
  </div>

  <div class="pop-scroll">
    <div class="setting-card">
      <div class="setting-row">
        <span class="setting-name">Edge Peek</span>
        {@render toggleSwitch(
          shell.settings.edge_peek_enabled,
          () => toggleSetting("edge_peek_enabled"),
          "Toggle Edge Peek",
        )}
      </div>
      <p class="setting-desc">Auto-hide left &amp; right panels; hover edges to reveal.</p>
    </div>

    <div class="setting-card">
      <div class="setting-row">
        <span class="setting-name">Study Focus Mode</span>
        {@render toggleSwitch(
          shell.settings.study_focus_enabled,
          () => toggleSetting("study_focus_enabled"),
          "Toggle Study Focus Mode",
        )}
      </div>
      <p class="setting-desc">Blocks social feeds, YouTube Shorts, and distraction sites.</p>
    </div>

    <div class="setting-card">
      <div class="setting-row">
        <span class="setting-name">Adblocker</span>
        {@render toggleSwitch(
          shell.settings.adblock_enabled,
          () => toggleSetting("adblock_enabled"),
          "Toggle Adblocker",
        )}
      </div>
      <p class="setting-desc">Blocks popup &amp; overlay ads (exempts streaming platforms).</p>
    </div>

    <div class="setting-card">
      <div class="setting-row">
        <span class="setting-name">Phishing Protection</span>
        {@render toggleSwitch(
          shell.settings.phishing_protection_enabled,
          () => toggleSetting("phishing_protection_enabled"),
          "Toggle Phishing Protection",
        )}
      </div>
      <p class="setting-desc">Protects against phishing and malware URLs.</p>
    </div>

    <div class="setting-card">
      <div class="setting-row">
        <div class="label-group">
          <span class="setting-name">Tools</span>
          <button
            type="button"
            class={["mini-action", showToolsMenu && "active"]}
            title="Configure individual tools"
            aria-label="Configure individual tools"
            aria-expanded={showToolsMenu}
            onclick={() => (showToolsMenu = !showToolsMenu)}
          >
            •••
          </button>
        </div>
        {@render toggleSwitch(
          shell.settings.tools_enabled,
          () => toggleSetting("tools_enabled"),
          "Toggle Daily Tools",
        )}
      </div>
      <p class="setting-desc">Daily tools shown in the right rail.</p>

      {#if showToolsMenu}
        <div class="sub-panel">
          {#each TOOL_TOGGLES as tool (tool.key)}
            <div class={["sub-row", !shell.settings.tools_enabled && "dimmed"]}>
              <span class="sub-label">{tool.label}</span>
              {@render toggleSwitch(
                shell.settings[tool.key],
                () => toggleSetting(tool.key),
                `Toggle ${tool.label}`,
                !shell.settings.tools_enabled,
              )}
            </div>
          {/each}
        </div>
      {/if}
    </div>

    <!-- Search Engine: outside Developer tools, below Tools & above Developer tools -->
    <div class="setting-card">
      <div class="setting-row">
        <label for="set-search-engine" class="setting-name">Search Engine</label>
        <select
          id="set-search-engine"
          class="inline-select"
          value={shell.settings.default_search_engine}
          onchange={(e) =>
            updateSettingField("default_search_engine", e.currentTarget.value)}
        >
          {#each SEARCH_ENGINES as eng (eng.id)}
            <option value={eng.id}>{eng.label}</option>
          {/each}
        </select>
      </div>
    </div>

    <div class="setting-card">
      <div class="setting-row">
        <div class="label-group">
          <span class="setting-name">Developer tools</span>
          <button
            type="button"
            class={["mini-action chevron", devToolsExpanded && "expanded"]}
            title={devToolsExpanded ? "Collapse" : "Expand"}
            aria-label="Toggle developer settings"
            aria-expanded={devToolsExpanded}
            onclick={() => (devToolsExpanded = !devToolsExpanded)}
          >
            <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
              <path d="M5 3.5L8.8 7L5 10.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </button>
        </div>
        {@render toggleSwitch(
          shell.settings.developer_tools_enabled,
          () => toggleSetting("developer_tools_enabled"),
          "Toggle Developer tools",
        )}
      </div>

      {#if devToolsExpanded}
        <div class={["dev-section", !shell.settings.developer_tools_enabled && "dimmed"]}>
          <div class="sub-row">
            <span class="sub-label">Fps Display</span>
            {@render toggleSwitch(
              shell.settings.show_fps,
              () => toggleSetting("show_fps"),
              "Toggle FPS Display",
              !shell.settings.developer_tools_enabled,
            )}
          </div>

          <div class="sub-row">
            <div class="label-group">
              <span class="sub-label">AI Agent</span>
              <span class="provider-pill">{shell.settings.ai_provider}</span>
              <button
                type="button"
                class={["mini-action chevron", aiExpanded && "expanded"]}
                title={aiExpanded ? "Collapse AI Agent settings" : "Expand AI Agent settings"}
                aria-label="Toggle AI Agent settings"
                aria-expanded={aiExpanded}
                onclick={() => (aiExpanded = !aiExpanded)}
              >
                <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
                  <path d="M5 3.5L8.8 7L5 10.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
              </button>
            </div>
            {@render toggleSwitch(
              shell.settings.ai_agent_enabled,
              () => toggleSetting("ai_agent_enabled"),
              "Toggle AI Agent",
              !shell.settings.developer_tools_enabled,
            )}
          </div>

          {#if aiExpanded}
            <div class={["ai-section", !aiAgentActive && "dimmed"]}>
              <div class="dev-field">
                <label for="set-ai-provider">Provider</label>
                <select
                  id="set-ai-provider"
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

              <div class="dev-field">
                <label for="set-ai-endpoint">Endpoint</label>
                <input
                  id="set-ai-endpoint"
                  disabled={!aiAgentActive}
                  value={shell.settings.ai_endpoint}
                  onchange={(e) => updateSettingField("ai_endpoint", e.currentTarget.value)}
                />
              </div>

              <div class="dev-field">
                <label for="set-ai-model">Model</label>
                <input
                  id="set-ai-model"
                  disabled={!aiAgentActive}
                  value={shell.settings.ai_model}
                  onchange={(e) => updateSettingField("ai_model", e.currentTarget.value)}
                />
              </div>

              <div class="dev-field">
                <label for="set-ai-key">
                  API Key ({shell.settings.ai_provider})
                  {#if aiStatus?.has_api_key}
                    <span class="key-hint">Saved: {aiStatus.api_key_hint}</span>
                  {:else if shell.settings.ai_provider === "ollama"}
                    <span class="key-hint">Optional</span>
                  {:else}
                    <span class="key-hint">Required</span>
                  {/if}
                </label>
                <div class="key-row">
                  <input
                    id="set-ai-key"
                    type="password"
                    disabled={!aiAgentActive}
                    bind:value={apiKeyInput}
                    placeholder={aiStatus?.has_api_key ? "Replace key..." : "Paste API key..."}
                  />
                  <button
                    type="button"
                    class="dev-btn"
                    onclick={handleSaveApiKey}
                    disabled={!aiAgentActive || !apiKeyInput.trim()}
                  >
                    Save
                  </button>
                  {#if aiStatus?.has_api_key}
                    <button
                      type="button"
                      class="dev-btn ghost-btn"
                      disabled={!aiAgentActive}
                      onclick={handleClearApiKey}
                    >
                      Clear
                    </button>
                  {/if}
                </div>
              </div>

              <button
                type="button"
                class="dev-btn test-btn"
                disabled={!aiAgentActive || aiTesting}
                onclick={handleTestAi}
              >
                {aiTesting ? "Testing..." : "Test AI Connection"}
              </button>

              {#if aiNotice}
                <p class="ai-msg">{aiNotice}</p>
              {/if}
              {#if aiTestResult}
                <p class={["ai-msg", !aiTestResult.ok && "ai-err"]}>{aiTestResult.message}</p>
              {/if}

              {#if aiTestResult && aiTestResult.models.length > 0}
                <div class="model-pills">
                  {#each aiTestResult.models as modelName (modelName)}
                    <button
                      type="button"
                      class={["model-pill", shell.settings.ai_model === modelName && "selected"]}
                      disabled={!aiAgentActive}
                      onclick={() => updateSettingField("ai_model", modelName)}
                    >
                      {modelName}
                    </button>
                  {/each}
                </div>
              {/if}
            </div>
          {/if}
        </div>
      {/if}
    </div>
  </div>
</aside>

<style>
  .settings-popover {
    width: 300px;
    max-height: calc(100vh - 56px);
    display: flex;
    flex-direction: column;
    background: rgba(28, 29, 34, 0.96);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 12px;
    box-shadow: 0 18px 42px rgba(0, 0, 0, 0.5);
    backdrop-filter: blur(18px);
    color: #f4f4f6;
    overflow: hidden;
  }

  .pop-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 12px 12px 8px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    flex-shrink: 0;
  }

  .pop-header-actions {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .pop-main-btn {
    height: 26px;
    padding: 0 9px;
    border-radius: 7px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: #27282d;
    color: #f4f4f6;
    font-size: 11px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    transition: background 120ms ease, border-color 120ms ease;
  }

  .pop-main-btn svg {
    width: 12px;
    height: 12px;
  }

  .pop-main-btn:hover {
    background: #32343b;
    border-color: rgba(255, 255, 255, 0.24);
  }

  .pop-title {
    font-size: 13px;
    font-weight: 600;
    color: #ffffff;
    letter-spacing: 0.01em;
    padding: 3px 10px;
    border-radius: 7px;
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.08);
  }

  .pop-close {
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

  .pop-close svg {
    width: 13px;
    height: 13px;
  }

  .pop-close:hover {
    background: rgba(255, 255, 255, 0.08);
    border-color: rgba(255, 255, 255, 0.1);
    color: #ffffff;
  }

  .pop-scroll {
    padding: 10px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .setting-card {
    background: #25262b;
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 9px;
    padding: 9px 10px;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .setting-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .label-group {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .setting-name {
    font-size: 12.5px;
    font-weight: 500;
    color: #f4f4f6;
  }

  .setting-desc {
    margin: 0;
    font-size: 11px;
    line-height: 1.38;
    color: #9ca3af;
  }

  .mini-action {
    height: 20px;
    min-width: 24px;
    padding: 0 5px;
    border-radius: 5px;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: #1e1f24;
    color: #a1a1aa;
    font-size: 10px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .mini-action:hover,
  .mini-action.active {
    background: #30323a;
    border-color: rgba(255, 255, 255, 0.2);
    color: #ffffff;
  }

  .mini-action.chevron svg {
    width: 12px;
    height: 12px;
    transition: transform 140ms ease;
  }

  .mini-action.chevron.expanded svg {
    transform: rotate(90deg);
  }

  .sw {
    position: relative;
    width: 40px;
    height: 22px;
    padding: 2px;
    border-radius: 999px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: #3a3c44;
    display: inline-flex;
    align-items: center;
    flex-shrink: 0;
    transition: background 140ms ease, border-color 140ms ease;
  }

  .sw:hover {
    border-color: rgba(255, 255, 255, 0.28);
  }

  .sw.on {
    background: #1f9d55;
    border-color: #22c55e;
  }

  .sw.disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .sw-knob {
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: #ffffff;
    color: #3a3c44;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transform: translateX(0);
    transition: transform 140ms ease, color 140ms ease;
  }

  .sw.on .sw-knob {
    transform: translateX(18px);
    color: #15803d;
  }

  .sw-knob svg {
    width: 10px;
    height: 10px;
  }

  .sub-panel,
  .dev-section,
  .ai-section {
    margin-top: 6px;
    padding-top: 7px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .inline-select {
    background: #1b1c21;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 6px;
    padding: 3px 8px;
    font-size: 12px;
    color: #f4f4f6;
  }

  .provider-pill {
    font-size: 10.5px;
    font-family: var(--font-mono);
    padding: 1px 6px;
    border-radius: 5px;
    background: #1d1e23;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #a1a1aa;
  }

  .sub-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .sub-row.dimmed,
  .dev-section.dimmed,
  .ai-section.dimmed {
    opacity: 0.5;
  }

  .sub-label {
    font-size: 12px;
    color: #d4d4d8;
  }

  .dev-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .dev-field label {
    font-size: 11px;
    color: #a1a1aa;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .dev-field input,
  .dev-field select {
    width: 100%;
    background: #1b1c21;
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 6px;
    padding: 5px 8px;
    font-size: 12px;
    color: #f4f4f6;
  }

  .dev-field input:focus,
  .dev-field select:focus,
  .inline-select:focus {
    border-color: rgba(255, 255, 255, 0.35);
  }

  .key-hint {
    font-size: 10px;
    color: #9ca3af;
    font-family: var(--font-mono);
  }

  .key-row {
    display: flex;
    gap: 5px;
  }

  .key-row input {
    flex: 1;
    min-width: 0;
  }

  .dev-btn {
    padding: 5px 9px;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: #2b2d34;
    color: #f4f4f6;
    font-size: 11.5px;
    white-space: nowrap;
  }

  .dev-btn:hover:not(:disabled) {
    background: #373942;
    border-color: rgba(255, 255, 255, 0.28);
  }

  .dev-btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .ghost-btn {
    background: transparent;
  }

  .test-btn {
    width: 100%;
    text-align: center;
  }

  .ai-msg {
    margin: 0;
    font-size: 11px;
    color: #86efac;
    line-height: 1.35;
  }

  .ai-msg.ai-err {
    color: #fca5a5;
  }

  .model-pills {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .model-pill {
    padding: 2px 7px;
    border-radius: 5px;
    font-size: 10.5px;
    font-family: var(--font-mono);
    background: #27282d;
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #d4d4d8;
  }

  .model-pill.selected {
    background: #ffffff;
    color: #18191e;
    border-color: #ffffff;
  }
</style>
