<script lang="ts">
  import { shell } from "../lib/stores/shell.svelte";

  let searchQuery = $state("");
  let searchInputEl = $state<HTMLInputElement | undefined>(undefined);

  function handleSearchSubmit(e: SubmitEvent) {
    e.preventDefault();
    const query = searchQuery.trim();
    if (!query) {
      searchInputEl?.focus();
      return;
    }
    searchQuery = "";
    void shell.openSearchInBrowser(query);
  }
</script>

<section
  class="dash-hero"
  style={`background-image: url(${shell.backgroundUrl})`}
  aria-label="Dashboard"
>
  <div class="hero-scrim" aria-hidden="true"></div>

  <form class="search-wrap" onsubmit={handleSearchSubmit}>
    <div class="search-inner">
      <input
        bind:this={searchInputEl}
        type="text"
        class={["search-input", searchQuery.length > 0 && "has-value"]}
        placeholder="Search"
        aria-label="Search the web"
        bind:value={searchQuery}
      />
      <button
        type="submit"
        class="search-btn"
        aria-label="Search in Browser"
        title="Search in Browser"
      >
        <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
          <circle cx="11" cy="11" r="6.8" stroke="currentColor" stroke-width="2" />
          <path
            d="M16.2 16.2L20.4 20.4"
            stroke="currentColor"
            stroke-width="2.1"
            stroke-linecap="round"
          />
        </svg>
      </button>
    </div>
  </form>

  <div class="module-dock" aria-label="Launch modules">
    <button
      type="button"
      class="tile-btn"
      onclick={() => void shell.openModule("browser")}
    >
      <span class="tile-box">
        <svg viewBox="0 0 40 40" fill="none" aria-hidden="true">
          <circle cx="20" cy="20" r="14" stroke="currentColor" stroke-width="2.1" />
          <ellipse cx="20" cy="20" rx="6.2" ry="14" stroke="currentColor" stroke-width="1.9" />
          <path d="M6.3 20H33.7" stroke="currentColor" stroke-width="1.9" />
          <path d="M9 12.6H31" stroke="currentColor" stroke-width="1.75" />
          <path d="M9 27.4H31" stroke="currentColor" stroke-width="1.75" />
        </svg>
      </span>
      <span class="tile-label">Browser</span>
    </button>

    <button
      type="button"
      class="tile-btn"
      onclick={() => void shell.openWorkspaceHub()}
    >
      <span class="tile-box">
        <svg viewBox="0 0 40 40" fill="none" aria-hidden="true">
          <path
            d="M20 6L32.4 13V27L20 34L7.6 27V13L20 6Z"
            stroke="currentColor"
            stroke-width="2.1"
            stroke-linejoin="round"
          />
          <path
            d="M7.6 13L20 20L32.4 13"
            stroke="currentColor"
            stroke-width="1.9"
            stroke-linejoin="round"
          />
          <path d="M20 20V34" stroke="currentColor" stroke-width="1.9" stroke-linejoin="round" />
        </svg>
      </span>
      <span class="tile-label">Workspace</span>
    </button>
  </div>
</section>

<style>
  .dash-hero {
    position: relative;
    width: 100%;
    height: 100%;
    background-size: cover;
    background-position: center 44%;
    overflow: hidden;
    user-select: none;
  }

  .hero-scrim {
    position: absolute;
    inset: 0;
    background: linear-gradient(
      180deg,
      rgba(15, 23, 42, 0.14) 0%,
      rgba(15, 23, 42, 0.04) 45%,
      rgba(15, 23, 42, 0.22) 100%
    );
    pointer-events: none;
  }

  .search-wrap {
    position: absolute;
    top: 22px;
    left: 50%;
    transform: translateX(-50%);
    width: min(376px, calc(100% - 48px));
    padding: 4px;
    border-radius: 13px;
    background: rgba(255, 255, 255, 0.22);
    border: 1px solid rgba(255, 255, 255, 0.34);
    backdrop-filter: blur(12px);
    box-shadow: 0 8px 24px rgba(15, 23, 42, 0.18);
    z-index: 4;
  }

  .search-inner {
    position: relative;
    height: 40px;
    border-radius: 9px;
    background: rgba(30, 34, 44, 0.44);
    display: flex;
    align-items: center;
  }

  .search-input {
    width: 100%;
    height: 100%;
    padding: 0 42px;
    border: none;
    background: transparent;
    color: #ffffff;
    font-size: 18px;
    font-weight: 400;
    text-align: center;
    user-select: text;
  }

  .search-input.has-value {
    font-size: 14.5px;
    text-align: left;
    padding-left: 14px;
  }

  .search-input::placeholder {
    color: rgba(255, 255, 255, 0.9);
  }

  .search-input:focus {
    outline: none;
    border-color: transparent;
  }

  .search-btn {
    position: absolute;
    right: 6px;
    width: 30px;
    height: 30px;
    padding: 0;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: rgba(255, 255, 255, 0.92);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .search-btn svg {
    width: 18px;
    height: 18px;
  }

  .search-btn:hover {
    background: rgba(255, 255, 255, 0.14);
    border-color: transparent;
  }

  .module-dock {
    position: absolute;
    top: 52%;
    left: 50%;
    transform: translate(-50%, -50%);
    display: flex;
    align-items: flex-start;
    gap: 54px;
    z-index: 4;
  }

  .tile-btn {
    border: none;
    background: transparent;
    padding: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    transition: transform 140ms ease;
  }

  .tile-btn:hover {
    background: transparent;
    border-color: transparent;
    transform: translateY(-3px);
  }

  .tile-box {
    width: 82px;
    height: 82px;
    border-radius: 18px;
    background: rgba(242, 246, 252, 0.62);
    border: 1px solid rgba(255, 255, 255, 0.62);
    backdrop-filter: blur(12px);
    box-shadow: 0 12px 28px rgba(15, 23, 42, 0.22);
    color: #16181f;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: background 140ms ease, box-shadow 140ms ease;
  }

  .tile-box svg {
    width: 42px;
    height: 42px;
  }

  .tile-btn:hover .tile-box {
    background: rgba(255, 255, 255, 0.8);
    box-shadow: 0 16px 34px rgba(15, 23, 42, 0.28);
  }

  .tile-label {
    font-size: 13px;
    font-weight: 600;
    color: #ffffff;
    text-shadow: 0 1px 6px rgba(15, 23, 42, 0.72);
    letter-spacing: 0.01em;
  }
</style>
