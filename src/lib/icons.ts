export type SearchEngineId = "duckduckgo" | "google" | "bing" | "brave";

export interface SearchEngineOption {
  id: SearchEngineId;
  label: string;
  shortLabel: string;
}

export const SEARCH_ENGINES: SearchEngineOption[] = [
  { id: "duckduckgo", label: "DuckDuckGo", shortLabel: "DDG" },
  { id: "google", label: "Google", shortLabel: "Google" },
  { id: "bing", label: "Bing", shortLabel: "Bing" },
  { id: "brave", label: "Brave", shortLabel: "Brave" },
];

export function normalizeSearchEngine(raw: string | undefined): SearchEngineId {
  const v = (raw ?? "").trim().toLowerCase();
  if (v === "google" || v === "bing" || v === "brave" || v === "duckduckgo") {
    return v;
  }
  return "duckduckgo";
}

export function extractHostname(url: string): string {
  const clean = url.trim();
  if (!clean || clean === "about:blank") return "";
  try {
    const parsed = new URL(/^https?:\/\//i.test(clean) ? clean : `https://${clean}`);
    return parsed.hostname.replace(/^www\./i, "").toLowerCase();
  } catch {
    return "";
  }
}

export type SiteIconKind =
  | "youtube"
  | "google"
  | "duckduckgo"
  | "bing"
  | "brave"
  | "github"
  | "wikipedia"
  | "khanacademy"
  | "desmos"
  | "rust"
  | "stackoverflow"
  | "mdn"
  | "translate"
  | "newtab"
  | "globe";

export function detectSiteIcon(url: string): SiteIconKind {
  if (!url || url === "about:blank") return "newtab";
  const host = extractHostname(url);
  if (!host) return "globe";
  if (host === "youtube.com" || host.endsWith(".youtube.com") || host === "youtu.be") {
    return "youtube";
  }
  if (host === "translate.google.com") return "translate";
  if (host === "google.com" || host.endsWith(".google.com")) return "google";
  if (host === "duckduckgo.com" || host.endsWith(".duckduckgo.com")) return "duckduckgo";
  if (host === "bing.com" || host.endsWith(".bing.com")) return "bing";
  if (host === "search.brave.com" || host === "brave.com" || host.endsWith(".brave.com")) {
    return "brave";
  }
  if (host === "github.com" || host.endsWith(".github.com")) return "github";
  if (host === "wikipedia.org" || host.endsWith(".wikipedia.org")) return "wikipedia";
  if (host === "khanacademy.org" || host.endsWith(".khanacademy.org")) return "khanacademy";
  if (host === "desmos.com" || host.endsWith(".desmos.com")) return "desmos";
  if (
    host === "rust-lang.org" ||
    host.endsWith(".rust-lang.org") ||
    host === "docs.rs" ||
    host === "crates.io"
  ) {
    return "rust";
  }
  if (host === "stackoverflow.com" || host.endsWith(".stackoverflow.com")) {
    return "stackoverflow";
  }
  if (host === "developer.mozilla.org") return "mdn";
  return "globe";
}

export function formatRelativeTime(timestampMs: number): string {
  if (!timestampMs || timestampMs <= 0) return "";
  const diffSec = Math.max(0, Math.floor((Date.now() - timestampMs) / 1000));
  if (diffSec < 60) return "Just now";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m ago`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h ago`;
  const diffDay = Math.floor(diffHr / 24);
  if (diffDay === 1) return "Yesterday";
  if (diffDay < 7) return `${diffDay}d ago`;
  return new Date(timestampMs).toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
  });
}

export function formatFileSize(bytes: number): string {
  if (!bytes || bytes <= 0) return "0 KB";
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(kb < 10 ? 1 : 0)} KB`;
  const mb = kb / 1024;
  return `${mb.toFixed(1)} MB`;
}
