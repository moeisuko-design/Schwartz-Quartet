<script lang="ts">
  import { detectSiteIcon, type SiteIconKind } from "../lib/icons";

  let {
    url = "",
    kind,
    size = 18,
  }: {
    url?: string;
    kind?: SiteIconKind;
    size?: number;
  } = $props();

  const iconKind = $derived<SiteIconKind>(kind ?? detectSiteIcon(url));
</script>

<span class="site-ico" style={`width:${size}px;height:${size}px`} aria-hidden="true">
  {#if iconKind === "youtube"}
    <svg viewBox="0 0 24 24" fill="none">
      <rect x="2" y="5" width="20" height="14" rx="4" fill="#FF0000" />
      <path d="M10 9L15.6 12L10 15V9Z" fill="#FFFFFF" />
    </svg>
  {:else if iconKind === "google"}
    <svg viewBox="0 0 24 24" fill="none">
      <path d="M21.2 12.2c0-.7-.1-1.3-.2-1.9H12v3.6h5.2c-.2 1.2-.9 2.2-1.9 2.9v2.4h3.1c1.8-1.7 2.8-4.1 2.8-7z" fill="#4285F4" />
      <path d="M12 21.5c2.6 0 4.8-.9 6.4-2.3l-3.1-2.4c-.9.6-2 .9-3.3.9-2.5 0-4.7-1.7-5.4-4H3.4v2.5c1.6 3.1 4.8 5.3 8.6 5.3z" fill="#34A853" />
      <path d="M6.6 13.7c-.2-.6-.3-1.1-.3-1.7s.1-1.2.3-1.7V7.8H3.4C2.8 9.1 2.5 10.5 2.5 12s.3 2.9.9 4.2l3.2-2.5z" fill="#FBBC05" />
      <path d="M12 6.3c1.4 0 2.7.5 3.7 1.4l2.8-2.8C16.8 3.3 14.6 2.5 12 2.5 8.2 2.5 5 4.7 3.4 7.8l3.2 2.5c.7-2.3 2.9-4 5.4-4z" fill="#EA4335" />
    </svg>
  {:else if iconKind === "duckduckgo"}
    <svg viewBox="0 0 24 24" fill="none">
      <circle cx="12" cy="12" r="9.5" fill="#DE5833" />
      <path d="M9.5 15.8c0-2.5 1.1-5.6 2.2-7.1.8-1.1 2.3-1.2 3.1-.2.7.9.5 2.3-.3 3.1l2 .6c.5.2.5.9 0 1.1l-2.3.7c.3 1 .1 2-.5 2.8-1.2.4-2.8.4-4.2-1z" fill="#FFFFFF" />
      <circle cx="13.2" cy="9.7" r="0.8" fill="#1E1F24" />
    </svg>
  {:else if iconKind === "bing"}
    <svg viewBox="0 0 24 24" fill="none">
      <path d="M6 3.5L10 5V15.4L15.3 12.4L13.1 11.4L11.7 8L19 10.6V14.4L10 19.6L6 17.4V3.5Z" fill="#008373" />
    </svg>
  {:else if iconKind === "brave"}
    <svg viewBox="0 0 24 24" fill="none">
      <path d="M12 2.8L19.4 6L18 14.8L12 21.2L6 14.8L4.6 6L12 2.8Z" fill="#FB542B" />
      <path d="M12 6.8L15.5 8.4L14.4 13.8L12 16.4L9.6 13.8L8.5 8.4L12 6.8Z" fill="#FFFFFF" />
    </svg>
  {:else if iconKind === "github"}
    <svg viewBox="0 0 24 24" fill="none">
      <path
        fill="#E5E7EB"
        fill-rule="evenodd"
        clip-rule="evenodd"
        d="M12 2.5C6.75 2.5 2.5 6.75 2.5 12c0 4.2 2.72 7.75 6.5 9 .47.09.65-.2.65-.45v-1.6c-2.64.57-3.2-1.27-3.2-1.27-.43-1.1-1.06-1.4-1.06-1.4-.86-.59.07-.58.07-.58.95.07 1.45.98 1.45.98.85 1.45 2.22 1.03 2.76.79.09-.61.33-1.03.6-1.27-2.11-.24-4.33-1.06-4.33-4.7 0-1.04.37-1.89.98-2.55-.1-.24-.43-1.21.09-2.52 0 0 .8-.26 2.61.97a9.1 9.1 0 0 1 4.76 0c1.81-1.23 2.61-.97 2.61-.97.52 1.31.19 2.28.1 2.52.61.66.98 1.51.98 2.55 0 3.65-2.22 4.46-4.34 4.69.34.3.65.88.65 1.77v2.62c0 .25.17.55.66.45A9.5 9.5 0 0 0 21.5 12c0-5.25-4.25-9.5-9.5-9.5Z"
      />
    </svg>
  {:else if iconKind === "wikipedia"}
    <svg viewBox="0 0 24 24" fill="none">
      <circle cx="12" cy="12" r="9.2" stroke="#D4D4D8" stroke-width="1.5" />
      <path d="M6.2 8.2L9.1 16.2L12 10.2L14.9 16.2L17.8 8.2" stroke="#FFFFFF" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  {:else if iconKind === "khanacademy"}
    <svg viewBox="0 0 24 24" fill="none">
      <path d="M12 3.2L19.5 7.5V16.5L12 20.8L4.5 16.5V7.5L12 3.2Z" fill="#14BF96" />
      <path d="M12 15.8C9.8 14.5 8.8 12.2 9.4 9.7C11.4 10.1 12.6 11.4 13.1 13.2C13.6 11.4 14.8 10.1 16.6 9.7C17 12.2 15.6 14.6 12 15.8Z" fill="#FFFFFF" />
      <circle cx="12" cy="8.2" r="1.4" fill="#FFFFFF" />
    </svg>
  {:else if iconKind === "desmos"}
    <svg viewBox="0 0 24 24" fill="none">
      <rect x="3" y="3" width="18" height="18" rx="4" fill="#1D7A46" />
      <path d="M6 15.5C8.4 15.5 9.5 8.5 12 8.5C14.5 8.5 15.6 15.5 18 15.5" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" />
    </svg>
  {:else if iconKind === "rust"}
    <svg viewBox="0 0 24 24" fill="none">
      <circle cx="12" cy="12" r="8.2" stroke="#E4E4E7" stroke-width="1.8" stroke-dasharray="2.4 1.8" />
      <circle cx="12" cy="12" r="4.8" stroke="#E4E4E7" stroke-width="1.6" />
      <circle cx="12" cy="12" r="1.4" fill="#E4E4E7" />
    </svg>
  {:else if iconKind === "stackoverflow"}
    <svg viewBox="0 0 24 24" fill="none">
      <path d="M6 14.5V19H18V14.5" stroke="#A1A1AA" stroke-width="1.8" stroke-linecap="round" />
      <path d="M8.5 16.2H15.5M8.8 13.1L15.6 14.5M9.8 10.1L16.1 13M11.6 7.3L16.9 11.6" stroke="#F48024" stroke-width="1.7" stroke-linecap="round" />
    </svg>
  {:else if iconKind === "mdn"}
    <svg viewBox="0 0 24 24" fill="none">
      <rect x="3" y="3" width="18" height="18" rx="3.5" stroke="#D4D4D8" stroke-width="1.5" />
      <path d="M6.8 16V8.2L9.8 13L12.8 8.2V16M15.4 8.2V16M15.4 12.1H17.6" stroke="#FFFFFF" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  {:else if iconKind === "translate"}
    <svg viewBox="0 0 24 24" fill="none">
      <path d="M4 6.5H13M8.5 4V6.5M11.2 6.5C10.3 10.2 8.2 13.1 4.8 15.2M6.4 9.5C7.7 11.4 9.3 13 11.4 14.3" stroke="#E4E4E7" stroke-width="1.7" stroke-linecap="round" />
      <path d="M13.2 19L16.6 10.5L20 19M14.4 16.2H18.8" stroke="#A5B4FC" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  {:else if iconKind === "newtab"}
    <svg viewBox="0 0 24 24" fill="none">
      <circle cx="12" cy="12" r="8.5" stroke="#A1A1AA" stroke-width="1.6" />
      <path d="M12 8.2V15.8M8.2 12H15.8" stroke="#E4E4E7" stroke-width="1.6" stroke-linecap="round" />
    </svg>
  {:else}
    <svg viewBox="0 0 24 24" fill="none">
      <circle cx="12" cy="12" r="8.8" stroke="#D4D4D8" stroke-width="1.6" />
      <ellipse cx="12" cy="12" rx="3.9" ry="8.8" stroke="#D4D4D8" stroke-width="1.4" />
      <path d="M3.6 12H20.4" stroke="#D4D4D8" stroke-width="1.4" />
    </svg>
  {/if}
</span>

<style>
  .site-ico {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .site-ico svg {
    width: 100%;
    height: 100%;
    display: block;
  }
</style>
