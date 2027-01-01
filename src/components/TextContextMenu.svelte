<script lang="ts">
  import { TEXT_FONT_OPTIONS } from "../lib/keybinds";

  export interface TextStylePatch {
    color?: string;
    font_size?: number;
    font_family?: string;
    bold?: boolean;
    italic?: boolean;
    underline?: boolean;
    bg_color?: string;
  }

  let {
    x,
    y,
    color,
    fontSize,
    fontFamily,
    bold,
    italic,
    underline,
    bgColor = undefined,
    onEditText,
    onChange,
    onDuplicate,
    onDelete,
    onClose,
  }: {
    x: number;
    y: number;
    color: string;
    fontSize: number;
    fontFamily: string;
    bold: boolean;
    italic: boolean;
    underline: boolean;
    bgColor?: string;
    onEditText: () => void;
    onChange: (patch: TextStylePatch) => void;
    onDuplicate: () => void;
    onDelete: () => void;
    onClose: () => void;
  } = $props();

  const COLOR_PRESETS = [
    { hex: "#000000", label: "Black" },
    { hex: "#ffffff", label: "White" },
    { hex: "#dc2626", label: "Red" },
    { hex: "#2563eb", label: "Blue" },
    { hex: "#16a34a", label: "Green" },
    { hex: "#ca8a04", label: "Amber" },
    { hex: "#9333ea", label: "Purple" },
    { hex: "#ea580c", label: "Orange" },
  ];

  const SIZE_PRESETS = [12, 14, 16, 20, 24, 32, 48];

  const BG_PRESETS = [
    { value: "#f8f9fb", label: "Paper" },
    { value: "transparent", label: "None" },
    { value: "#1e1f24", label: "Dark" },
  ];

  const MENU_W = 264;
  const MENU_H = $derived(bgColor !== undefined ? 430 : 378);

  const clampedX = $derived(
    typeof window !== "undefined" ? Math.max(8, Math.min(x, window.innerWidth - MENU_W - 8)) : x,
  );
  const clampedY = $derived(
    typeof window !== "undefined" ? Math.max(8, Math.min(y, window.innerHeight - MENU_H - 8)) : y,
  );

  function handleSizeChange(raw: number) {
    if (!Number.isFinite(raw)) return;
    const clamped = Math.min(72, Math.max(10, Math.round(raw)));
    onChange({ font_size: clamped });
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="text-ctx-menu"
  style={`left: ${clampedX}px; top: ${clampedY}px; width: ${MENU_W}px;`}
  role="menu"
  aria-label="Text formatting menu"
  tabindex="-1"
  onpointerdown={(e) => e.stopPropagation()}
  onclick={(e) => e.stopPropagation()}
  oncontextmenu={(e) => {
    e.preventDefault();
    e.stopPropagation();
  }}
  onkeydown={(e) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      onClose();
    }
  }}
>
  <div class="tcm-header">
    <span class="tcm-title">Text Options</span>
    <button type="button" class="tcm-close" aria-label="Close menu" onclick={onClose}>
      <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
        <path
          d="M3.2 3.2L10.8 10.8M10.8 3.2L3.2 10.8"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linecap="round"
        />
      </svg>
    </button>
  </div>

  <!-- Style & Edit -->
  <div class="tcm-row-actions">
    <button
      type="button"
      class="tcm-edit-btn"
      onclick={() => {
        onEditText();
        onClose();
      }}
    >
      <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <path
          d="M11 2.8L13.2 5L5.4 12.8L2.8 13.2L3.2 10.6L11 2.8Z"
          stroke="currentColor"
          stroke-width="1.35"
          stroke-linejoin="round"
        />
      </svg>
      <span>Edit Text</span>
    </button>

    <div class="tcm-style-group" role="group" aria-label="Text style">
      <button
        type="button"
        class={["tcm-style-btn", bold && "active"]}
        title="Bold"
        aria-pressed={bold}
        onclick={() => onChange({ bold: !bold })}
      >
        <strong>B</strong>
      </button>
      <button
        type="button"
        class={["tcm-style-btn", italic && "active"]}
        title="Italic"
        aria-pressed={italic}
        onclick={() => onChange({ italic: !italic })}
      >
        <em>I</em>
      </button>
      <button
        type="button"
        class={["tcm-style-btn", underline && "active"]}
        title="Underline"
        aria-pressed={underline}
        onclick={() => onChange({ underline: !underline })}
      >
        <span style="text-decoration: underline;">U</span>
      </button>
    </div>
  </div>

  <div class="tcm-sep"></div>

  <!-- Font Size -->
  <div class="tcm-section">
    <div class="tcm-sec-head">
      <span class="tcm-label">Size</span>
      <span class="tcm-val">{Math.round(fontSize)} px</span>
    </div>
    <input
      type="range"
      class="tcm-slider"
      min="10"
      max="72"
      step="1"
      value={Math.round(fontSize)}
      oninput={(e) => handleSizeChange(Number((e.currentTarget as HTMLInputElement).value))}
    />
    <div class="tcm-size-grid">
      {#each SIZE_PRESETS as sz (sz)}
        <button
          type="button"
          class={["tcm-chip", Math.round(fontSize) === sz && "active"]}
          onclick={() => handleSizeChange(sz)}
        >
          {sz}
        </button>
      {/each}
    </div>
  </div>

  <div class="tcm-sep"></div>

  <!-- Text Color -->
  <div class="tcm-section">
    <div class="tcm-sec-head">
      <span class="tcm-label">Color</span>
      <span class="tcm-val">{color.toUpperCase()}</span>
    </div>
    <div class="tcm-color-row">
      {#each COLOR_PRESETS as preset (preset.hex)}
        <button
          type="button"
          class={["tcm-swatch", color.toLowerCase() === preset.hex && "active"]}
          style={`background: ${preset.hex};`}
          title={preset.label}
          aria-label={preset.label}
          onclick={() => onChange({ color: preset.hex })}
        ></button>
      {/each}
      <label class="tcm-color-custom" title="Custom Color">
        <input
          type="color"
          value={/^#[0-9a-fA-F]{6}$/.test(color) ? color : "#000000"}
          oninput={(e) => onChange({ color: (e.currentTarget as HTMLInputElement).value })}
        />
        <span>+</span>
      </label>
    </div>
  </div>

  <div class="tcm-sep"></div>

  <!-- Font Family -->
  <div class="tcm-section">
    <div class="tcm-sec-head">
      <span class="tcm-label">Font</span>
    </div>
    <div class="tcm-font-list">
      {#each TEXT_FONT_OPTIONS as opt (opt.id)}
        <button
          type="button"
          class={["tcm-font-btn", fontFamily === opt.id && "active"]}
          style={`font-family: ${opt.css};`}
          onclick={() => onChange({ font_family: opt.id })}
        >
          <span>{opt.label}</span>
          {#if fontFamily === opt.id}
            <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
              <path
                d="M2.4 6.2L4.9 8.6L9.6 3.5"
                stroke="currentColor"
                stroke-width="1.8"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
          {/if}
        </button>
      {/each}
    </div>
  </div>

  {#if bgColor !== undefined}
    <div class="tcm-sep"></div>
    <div class="tcm-section">
      <div class="tcm-sec-head">
        <span class="tcm-label">Box Background</span>
      </div>
      <div class="tcm-bg-row">
        {#each BG_PRESETS as bg (bg.value)}
          <button
            type="button"
            class={["tcm-chip", bgColor === bg.value && "active"]}
            onclick={() => onChange({ bg_color: bg.value })}
          >
            {bg.label}
          </button>
        {/each}
      </div>
    </div>
  {/if}

  <div class="tcm-sep"></div>

  <!-- Footer Actions -->
  <div class="tcm-footer">
    <button
      type="button"
      class="tcm-foot-btn"
      onclick={() => {
        onDuplicate();
        onClose();
      }}
    >
      Duplicate
    </button>
    <button
      type="button"
      class="tcm-foot-btn danger"
      onclick={() => {
        onDelete();
        onClose();
      }}
    >
      Delete
    </button>
  </div>
</div>

<style>
  .text-ctx-menu {
    position: fixed;
    z-index: 80;
    padding: 9px;
    border-radius: 12px;
    background: rgba(24, 25, 30, 0.98);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 20px 48px rgba(0, 0, 0, 0.62);
    backdrop-filter: blur(18px);
    color: #f4f4f6;
    display: flex;
    flex-direction: column;
    gap: 7px;
    user-select: none;
  }

  .tcm-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 2px;
  }

  .tcm-title {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: #a1a1aa;
  }

  .tcm-close {
    width: 22px;
    height: 22px;
    padding: 0;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: #9ca3af;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .tcm-close svg {
    width: 11px;
    height: 11px;
  }

  .tcm-close:hover {
    background: rgba(255, 255, 255, 0.08);
    color: #ffffff;
  }

  .tcm-row-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .tcm-edit-btn {
    flex: 1;
    height: 28px;
    padding: 0 10px;
    border-radius: 7px;
    border: 1px solid rgba(255, 255, 255, 0.12);
    background: #25262b;
    color: #f4f4f6;
    font-size: 12px;
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
  }

  .tcm-edit-btn svg {
    width: 13px;
    height: 13px;
  }

  .tcm-edit-btn:hover {
    background: #31333d;
    border-color: rgba(255, 255, 255, 0.24);
  }

  .tcm-style-group {
    display: inline-flex;
    gap: 2px;
    padding: 2px;
    border-radius: 7px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.08);
  }

  .tcm-style-btn {
    width: 24px;
    height: 24px;
    padding: 0;
    border-radius: 5px;
    border: 1px solid transparent;
    background: transparent;
    color: #a1a1aa;
    font-size: 12px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .tcm-style-btn:hover {
    color: #ffffff;
    background: rgba(255, 255, 255, 0.06);
  }

  .tcm-style-btn.active {
    background: #ffffff;
    color: #16171b;
    border-color: #ffffff;
  }

  .tcm-sep {
    height: 1px;
    background: rgba(255, 255, 255, 0.08);
  }

  .tcm-section {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .tcm-sec-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .tcm-label {
    font-size: 11px;
    font-weight: 500;
    color: #a1a1aa;
  }

  .tcm-val {
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: #d4d4d8;
    padding: 1px 5px;
    border-radius: 4px;
    background: #1a1b20;
    border: 1px solid rgba(255, 255, 255, 0.08);
  }

  .tcm-slider {
    width: 100%;
    accent-color: #ffffff;
    cursor: pointer;
    margin: 0;
  }

  .tcm-size-grid {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    gap: 3px;
  }

  .tcm-chip {
    height: 23px;
    padding: 0 4px;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.08);
    background: #23242a;
    color: #d4d4d8;
    font-family: var(--font-mono);
    font-size: 10.5px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .tcm-chip:hover {
    background: #31333d;
    color: #ffffff;
  }

  .tcm-chip.active {
    background: #ffffff;
    border-color: #ffffff;
    color: #16171b;
    font-weight: 700;
  }

  .tcm-color-row {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
  }

  .tcm-swatch {
    width: 20px;
    height: 20px;
    padding: 0;
    border-radius: 50%;
    border: 1.5px solid rgba(255, 255, 255, 0.25);
    transition: transform 100ms ease, box-shadow 100ms ease;
  }

  .tcm-swatch:hover {
    transform: scale(1.1);
  }

  .tcm-swatch.active {
    box-shadow: 0 0 0 2px #18191e, 0 0 0 3.5px #ffffff;
  }

  .tcm-color-custom {
    position: relative;
    width: 22px;
    height: 22px;
    border-radius: 6px;
    border: 1px dashed rgba(255, 255, 255, 0.3);
    background: #25262b;
    color: #e4e4e7;
    font-size: 13px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    overflow: hidden;
  }

  .tcm-color-custom input {
    position: absolute;
    inset: 0;
    opacity: 0;
    cursor: pointer;
  }

  .tcm-font-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .tcm-font-btn {
    width: 100%;
    height: 26px;
    padding: 0 8px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: #d4d4d8;
    font-size: 12px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    text-align: left;
  }

  .tcm-font-btn svg {
    width: 12px;
    height: 12px;
  }

  .tcm-font-btn:hover {
    background: rgba(255, 255, 255, 0.07);
    color: #ffffff;
  }

  .tcm-font-btn.active {
    background: #2d2f37;
    border-color: rgba(255, 255, 255, 0.16);
    color: #ffffff;
  }

  .tcm-bg-row {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 4px;
  }

  .tcm-footer {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 5px;
  }

  .tcm-foot-btn {
    height: 27px;
    border-radius: 7px;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: #25262b;
    color: #e4e4e7;
    font-size: 11.5px;
    font-weight: 500;
  }

  .tcm-foot-btn:hover {
    background: #31333d;
    border-color: rgba(255, 255, 255, 0.2);
    color: #ffffff;
  }

  .tcm-foot-btn.danger {
    color: #fca5a5;
  }

  .tcm-foot-btn.danger:hover {
    background: rgba(239, 68, 68, 0.18);
    border-color: rgba(239, 68, 68, 0.45);
    color: #fecaca;
  }
</style>
