<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    calendarDeleteEvent,
    calendarListEvents,
    calendarOpenWeb,
    calendarSendToWork,
    calendarUpsertEvent,
    isTauriRuntime,
    onCalendarChanged,
  } from "../lib/api";
  import { shell } from "../lib/stores/shell.svelte";
  import type { CalendarPopupEvent } from "../lib/types";

  const MONTH_NAMES = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
  ];

  const MONTH_SHORT = [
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

  const WEEKDAYS = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
  const WEEKDAY_NAMES = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

  const EVENT_COLORS = [
    { hex: "#60a5fa", label: "Blue" },
    { hex: "#34d399", label: "Green" },
    { hex: "#fbbf24", label: "Amber" },
    { hex: "#f87171", label: "Red" },
    { hex: "#a78bfa", label: "Violet" },
  ];

  function toIsoDate(y: number, m: number, d: number): string {
    return `${String(y).padStart(4, "0")}-${String(m).padStart(2, "0")}-${String(d).padStart(2, "0")}`;
  }

  function todayIso(): string {
    const now = new Date();
    return toIsoDate(now.getFullYear(), now.getMonth() + 1, now.getDate());
  }

  function formatReadableDate(iso: string): string {
    const parts = iso.split("-").map(Number);
    if (parts.length !== 3 || parts.some((n) => !Number.isFinite(n))) return iso;
    const [y, m, d] = parts;
    const dt = new Date(y, m - 1, d);
    const wd = WEEKDAY_NAMES[dt.getDay()] ?? "";
    const mon = MONTH_SHORT[m - 1] ?? "";
    return `${wd}, ${d} ${mon} ${y}`;
  }

  function formatShortDate(iso: string): string {
    const parts = iso.split("-").map(Number);
    if (parts.length !== 3 || parts.some((n) => !Number.isFinite(n))) return iso;
    const [, m, d] = parts;
    return `${d} ${MONTH_SHORT[m - 1] ?? ""}`;
  }

  const nowInit = new Date();
  let viewYear = $state(nowInit.getFullYear());
  let viewMonth = $state(nowInit.getMonth() + 1); // 1-12
  let selectedDate = $state(todayIso());
  let agendaTab = $state<"day" | "upcoming">("day");

  let events = $state<CalendarPopupEvent[]>([]);
  let titleInput = $state("");
  let timeInput = $state("");
  let notesInput = $state("");
  let colorInput = $state("#60a5fa");
  let showNotesField = $state(false);
  let saving = $state(false);
  let pinned = $state(true);
  let notice = $state<string | null>(null);
  let errorText = $state<string | null>(null);

  let titleEl = $state<HTMLInputElement | undefined>(undefined);
  let noticeTimer: ReturnType<typeof setTimeout> | null = null;
  let unlistenCalendar: (() => void) | null = null;
  let disposed = false;

  const todayStr = todayIso();

  const eventsByDate = $derived.by(() => {
    const map = new Map<string, CalendarPopupEvent[]>();
    for (const ev of events) {
      const list = map.get(ev.date);
      if (list) list.push(ev);
      else map.set(ev.date, [ev]);
    }
    return map;
  });

  interface CalendarCell {
    iso: string;
    day: number;
    year: number;
    month: number;
    inMonth: boolean;
    isToday: boolean;
    isSelected: boolean;
    dots: string[];
  }

  const calendarCells = $derived.by(() => {
    const firstWeekday = new Date(viewYear, viewMonth - 1, 1).getDay();
    const daysInCurrent = new Date(viewYear, viewMonth, 0).getDate();
    const prevMonthYear = viewMonth === 1 ? viewYear - 1 : viewYear;
    const prevMonthNum = viewMonth === 1 ? 12 : viewMonth - 1;
    const daysInPrev = new Date(prevMonthYear, prevMonthNum, 0).getDate();
    const nextMonthYear = viewMonth === 12 ? viewYear + 1 : viewYear;
    const nextMonthNum = viewMonth === 12 ? 1 : viewMonth + 1;

    const cells: CalendarCell[] = [];

    // Leading days from previous month
    for (let i = firstWeekday - 1; i >= 0; i--) {
      const d = daysInPrev - i;
      const iso = toIsoDate(prevMonthYear, prevMonthNum, d);
      const dayEvs = eventsByDate.get(iso) ?? [];
      cells.push({
        iso,
        day: d,
        year: prevMonthYear,
        month: prevMonthNum,
        inMonth: false,
        isToday: iso === todayStr,
        isSelected: iso === selectedDate,
        dots: dayEvs.slice(0, 3).map((e) => e.color),
      });
    }

    // Current month days
    for (let d = 1; d <= daysInCurrent; d++) {
      const iso = toIsoDate(viewYear, viewMonth, d);
      const dayEvs = eventsByDate.get(iso) ?? [];
      cells.push({
        iso,
        day: d,
        year: viewYear,
        month: viewMonth,
        inMonth: true,
        isToday: iso === todayStr,
        isSelected: iso === selectedDate,
        dots: dayEvs.slice(0, 3).map((e) => e.color),
      });
    }

    // Trailing days from next month to fill 42 cells (6 rows)
    const remaining = 42 - cells.length;
    for (let d = 1; d <= remaining; d++) {
      const iso = toIsoDate(nextMonthYear, nextMonthNum, d);
      const dayEvs = eventsByDate.get(iso) ?? [];
      cells.push({
        iso,
        day: d,
        year: nextMonthYear,
        month: nextMonthNum,
        inMonth: false,
        isToday: iso === todayStr,
        isSelected: iso === selectedDate,
        dots: dayEvs.slice(0, 3).map((e) => e.color),
      });
    }

    return cells;
  });

  const selectedDayEvents = $derived(eventsByDate.get(selectedDate) ?? []);

  const upcomingEvents = $derived.by(() =>
    events.filter((e) => e.date >= todayStr).slice(0, 30),
  );

  const visibleEvents = $derived(
    agendaTab === "day" ? selectedDayEvents : upcomingEvents,
  );

  function flashNotice(msg: string) {
    notice = msg;
    if (noticeTimer !== null) clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => {
      notice = null;
      noticeTimer = null;
    }, 2000);
  }

  function shiftMonth(delta: number) {
    let m = viewMonth + delta;
    let y = viewYear;
    if (m < 1) {
      m = 12;
      y -= 1;
    } else if (m > 12) {
      m = 1;
      y += 1;
    }
    viewYear = y;
    viewMonth = m;
  }

  function jumpToToday() {
    const now = new Date();
    viewYear = now.getFullYear();
    viewMonth = now.getMonth() + 1;
    selectedDate = toIsoDate(viewYear, viewMonth, now.getDate());
    agendaTab = "day";
  }

  function pickCell(cell: CalendarCell) {
    selectedDate = cell.iso;
    viewYear = cell.year;
    viewMonth = cell.month;
    agendaTab = "day";
  }

  async function handleAddEvent(e?: SubmitEvent) {
    e?.preventDefault();
    const cleanTitle = titleInput.trim();
    if (!cleanTitle || saving) return;

    saving = true;
    errorText = null;
    try {
      const next = await calendarUpsertEvent({
        id: "",
        date: selectedDate,
        time: timeInput.trim(),
        title: cleanTitle,
        notes: notesInput.trim(),
        color: colorInput,
      });
      if (!disposed) {
        events = next;
        titleInput = "";
        timeInput = "";
        notesInput = "";
        showNotesField = false;
        flashNotice("Event saved");
        titleEl?.focus();
      }
    } catch (err) {
      if (!disposed) errorText = String(err);
    } finally {
      if (!disposed) saving = false;
    }
  }

  async function handleDeleteEvent(id: string) {
    errorText = null;
    try {
      const next = await calendarDeleteEvent(id);
      if (!disposed) {
        events = next;
        flashNotice("Event removed");
      }
    } catch (err) {
      if (!disposed) errorText = String(err);
    }
  }

  async function handleOpenGoogleCalendar(date: string | null = null, ev: CalendarPopupEvent | null = null) {
    errorText = null;
    try {
      await calendarOpenWeb(date, ev);
      flashNotice(ev ? "Opened event in Google Calendar" : "Opened Google Calendar");
    } catch (err) {
      errorText = String(err);
    }
  }

  async function handleSendToWork(ev: CalendarPopupEvent) {
    errorText = null;
    try {
      await calendarSendToWork(ev);
      flashNotice("Queued for .work board");
    } catch (err) {
      errorText = String(err);
    }
  }

  async function togglePin() {
    pinned = !pinned;
    if (isTauriRuntime()) {
      try {
        await getCurrentWindow().setAlwaysOnTop(pinned);
      } catch {
        // ignore if unsupported
      }
    }
  }

  function handleHeaderDrag(e: MouseEvent) {
    if (e.button !== 0 || !isTauriRuntime()) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest("button, select, input")) return;
    void getCurrentWindow().startDragging();
  }

  function closePopup() {
    if (isTauriRuntime()) {
      void getCurrentWindow().close();
    } else {
      window.close();
    }
  }

  function handleGlobalKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      closePopup();
    }
  }

  onMount(async () => {
    disposed = false;
    window.addEventListener("keydown", handleGlobalKeydown);

    try {
      const loaded = await calendarListEvents();
      if (!disposed) events = loaded;
    } catch {
      // ignore outside desktop runtime
    }

    const off = await onCalendarChanged((next) => {
      if (!disposed) events = next;
    });
    if (disposed) {
      off();
      return;
    }
    unlistenCalendar = off;
  });

  onDestroy(() => {
    disposed = true;
    if (noticeTimer !== null) clearTimeout(noticeTimer);
    window.removeEventListener("keydown", handleGlobalKeydown);
    unlistenCalendar?.();
    unlistenCalendar = null;
  });
</script>

<div class="cal-shell">
  <!-- Draggable Matte Charcoal Header -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header class="cal-header" onmousedown={handleHeaderDrag}>
    <div class="cal-title-group">
      <svg class="cal-brand-ico" viewBox="0 0 20 20" fill="none" aria-hidden="true">
        <rect x="2.8" y="4" width="14.4" height="13.2" rx="2.2" stroke="currentColor" stroke-width="1.5" />
        <path d="M2.8 8H17.2M6.5 2.4V5.2M13.5 2.4V5.2" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
      </svg>
      <span class="cal-title">Calendar</span>
      <span class="cal-kbd">{shell.settings.keybind_calendar || "Alt+K"}</span>
    </div>

    <div class="cal-head-actions">
      <button
        type="button"
        class="cal-head-btn"
        title="Jump to today"
        onclick={jumpToToday}
      >
        Today
      </button>

      <button
        type="button"
        class="cal-head-btn accent"
        title="Open Google Calendar in Browser"
        onclick={() => void handleOpenGoogleCalendar(null, null)}
      >
        Web ↗
      </button>

      <button
        type="button"
        class={["cal-ico-btn", pinned && "pinned"]}
        title={pinned ? "Pinned always on top (click to unpin)" : "Pin always on top"}
        aria-label="Toggle always on top"
        aria-pressed={pinned}
        onclick={() => void togglePin()}
      >
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M5.5 2.6H10.5L9.8 6.8L12 8.6V9.8H8.5V13.4H7.5V9.8H4V8.6L6.2 6.8L5.5 2.6Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" />
        </svg>
      </button>

      <button
        type="button"
        class="cal-ico-btn close"
        title="Close (Esc)"
        aria-label="Close Calendar"
        onclick={closePopup}
      >
        <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
          <path d="M3.2 3.2L10.8 10.8M10.8 3.2L3.2 10.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
      </button>
    </div>
  </header>

  <!-- Month Switcher & View Tabs -->
  <div class="month-bar">
    <div class="month-nav">
      <button
        type="button"
        class="nav-arrow"
        aria-label="Previous month"
        onclick={() => shiftMonth(-1)}
      >
        <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
          <path d="M8.8 3L4.8 7L8.8 11" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
      </button>
      <span class="month-label">{MONTH_NAMES[viewMonth - 1]} {viewYear}</span>
      <button
        type="button"
        class="nav-arrow"
        aria-label="Next month"
        onclick={() => shiftMonth(1)}
      >
        <svg viewBox="0 0 14 14" fill="none" aria-hidden="true">
          <path d="M5.2 3L9.2 7L5.2 11" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
      </button>
    </div>

    <div class="tab-pill" role="tablist" aria-label="Agenda view">
      <button
        type="button"
        role="tab"
        aria-selected={agendaTab === "day"}
        class={["tab-opt", agendaTab === "day" && "active"]}
        onclick={() => (agendaTab = "day")}
      >
        Day
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={agendaTab === "upcoming"}
        class={["tab-opt", agendaTab === "upcoming" && "active"]}
        onclick={() => (agendaTab = "upcoming")}
      >
        Upcoming ({upcomingEvents.length})
      </button>
    </div>
  </div>

  <!-- Interactive Month Grid -->
  <div class="grid-wrap">
    <div class="weekday-row" aria-hidden="true">
      {#each WEEKDAYS as wd (wd)}
        <span class="weekday-cell">{wd}</span>
      {/each}
    </div>

    <div class="day-grid" role="grid" aria-label={`${MONTH_NAMES[viewMonth - 1]} ${viewYear}`}>
      {#each calendarCells as cell (cell.iso)}
        <button
          type="button"
          class={[
            "day-cell",
            !cell.inMonth && "outside",
            cell.isToday && "today",
            cell.isSelected && "selected",
          ]}
          aria-pressed={cell.isSelected}
          onclick={() => pickCell(cell)}
        >
          <span class="day-num">{cell.day}</span>
          <span class="dot-row" aria-hidden="true">
            {#each cell.dots as dotColor, i (i)}
              <span class="ev-dot" style={`background: ${dotColor};`}></span>
            {/each}
          </span>
        </button>
      {/each}
    </div>
  </div>

  <!-- Selected Day Agenda & Quick Add -->
  <div class="agenda-panel">
    <div class="agenda-head">
      <div class="agenda-title-wrap">
        <span class="agenda-date">
          {agendaTab === "day" ? formatReadableDate(selectedDate) : "Upcoming Schedule"}
        </span>
      </div>
      <button
        type="button"
        class="mini-gcal-btn"
        title="Open this date in Google Calendar Web"
        onclick={() => void handleOpenGoogleCalendar(selectedDate, null)}
      >
        Day on Google Cal ↗
      </button>
    </div>

    <!-- Quick Add Event Form -->
    <form class="add-form" onsubmit={(e) => void handleAddEvent(e)}>
      <div class="add-row">
        <input
          type="time"
          class="time-input"
          aria-label="Event time (optional)"
          title="Optional time (leave empty for all-day)"
          bind:value={timeInput}
        />
        <input
          bind:this={titleEl}
          type="text"
          class="title-input"
          placeholder="Add event, class, or deadline..."
          maxlength="160"
          bind:value={titleInput}
        />
        <button
          type="submit"
          class="add-submit"
          disabled={!titleInput.trim() || saving}
        >
          + Add
        </button>
      </div>

      <div class="add-meta-row">
        <div class="color-strip" role="radiogroup" aria-label="Event color">
          {#each EVENT_COLORS as c (c.hex)}
            <button
              type="button"
              class={["color-dot", colorInput === c.hex && "active"]}
              style={`background: ${c.hex};`}
              title={c.label}
              aria-label={c.label}
              onclick={() => (colorInput = c.hex)}
            ></button>
          {/each}
        </div>
        <button
          type="button"
          class={["note-toggle", showNotesField && "active"]}
          onclick={() => (showNotesField = !showNotesField)}
        >
          {showNotesField ? "− Note" : "+ Note"}
        </button>
      </div>

      {#if showNotesField}
        <input
          type="text"
          class="notes-input"
          placeholder="Optional location or details..."
          maxlength="400"
          bind:value={notesInput}
        />
      {/if}
    </form>

    {#if errorText}
      <div class="cal-error">{errorText}</div>
    {/if}

    <!-- Events List -->
    <div class="events-scroll">
      {#if visibleEvents.length === 0}
        <div class="empty-agenda">
          <span>
            {agendaTab === "day"
              ? "No events scheduled for this day."
              : "No upcoming events yet."}
          </span>
        </div>
      {:else}
        {#each visibleEvents as ev (ev.id)}
          <div class="ev-card">
            <span class="ev-bar" style={`background: ${ev.color};`}></span>
            <div class="ev-body">
              <div class="ev-top">
                <span class="ev-title">{ev.title}</span>
                <span class="ev-when">
                  {#if agendaTab === "upcoming"}
                    {formatShortDate(ev.date)}{ev.time ? ` · ${ev.time}` : ""}
                  {:else}
                    {ev.time || "All day"}
                  {/if}
                </span>
              </div>
              {#if ev.notes}
                <div class="ev-notes">{ev.notes}</div>
              {/if}
              <div class="ev-actions">
                <button
                  type="button"
                  class="ev-act"
                  title="Add this event to Google Calendar Web"
                  onclick={() => void handleOpenGoogleCalendar(ev.date, ev)}
                >
                  Google Cal ↗
                </button>
                <button
                  type="button"
                  class="ev-act"
                  title="Send event card to .work board"
                  onclick={() => void handleSendToWork(ev)}
                >
                  → .work
                </button>
                <button
                  type="button"
                  class="ev-act danger"
                  title="Delete event"
                  onclick={() => void handleDeleteEvent(ev.id)}
                >
                  Delete
                </button>
              </div>
            </div>
          </div>
        {/each}
      {/if}
    </div>
  </div>

  <!-- Footer -->
  <footer class="cal-footer">
    <span class="foot-status">
      {#if notice}
        <span class="foot-notice">{notice}</span>
      {:else}
        {selectedDayEvents.length} on day · {events.length} total
      {/if}
    </span>
    <button
      type="button"
      class="foot-gcal-btn"
      onclick={() => void handleOpenGoogleCalendar(null, null)}
    >
      Open Google Calendar ↗
    </button>
  </footer>
</div>

<style>
  .cal-shell {
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    background: #141519;
    color: #f4f4f6;
    border: 1px solid rgba(255, 255, 255, 0.12);
    box-sizing: border-box;
    overflow: hidden;
    user-select: none;
  }

  .cal-header {
    height: 40px;
    padding: 0 10px 0 12px;
    background: #1a1b20;
    border-bottom: 1px solid rgba(255, 255, 255, 0.09);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
  }

  .cal-title-group {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .cal-brand-ico {
    width: 16px;
    height: 16px;
    color: #e4e4e7;
    flex-shrink: 0;
  }

  .cal-title {
    font-size: 13px;
    font-weight: 600;
    color: #ffffff;
  }

  .cal-kbd {
    font-family: var(--font-mono);
    font-size: 10px;
    color: #a1a1aa;
    padding: 1px 6px;
    border-radius: 5px;
    background: #25262d;
    border: 1px solid rgba(255, 255, 255, 0.09);
  }

  .cal-head-actions {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .cal-head-btn {
    height: 24px;
    padding: 0 8px;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: #25262d;
    color: #d4d4d8;
    font-size: 11px;
    font-weight: 500;
  }

  .cal-head-btn:hover {
    background: #31333d;
    border-color: rgba(255, 255, 255, 0.22);
    color: #ffffff;
  }

  .cal-head-btn.accent {
    background: #2a2c35;
    color: #ffffff;
    border-color: rgba(255, 255, 255, 0.18);
  }

  .cal-ico-btn {
    width: 24px;
    height: 24px;
    padding: 0;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: #a1a1aa;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .cal-ico-btn svg {
    width: 13px;
    height: 13px;
  }

  .cal-ico-btn:hover {
    background: rgba(255, 255, 255, 0.08);
    color: #ffffff;
  }

  .cal-ico-btn.pinned {
    color: #ffffff;
    background: rgba(255, 255, 255, 0.1);
    border-color: rgba(255, 255, 255, 0.14);
  }

  .cal-ico-btn.close:hover {
    background: rgba(239, 68, 68, 0.22);
    color: #fecaca;
  }

  .month-bar {
    padding: 8px 12px 6px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
  }

  .month-nav {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .nav-arrow {
    width: 24px;
    height: 24px;
    padding: 0;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.08);
    background: #1e1f26;
    color: #d4d4d8;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .nav-arrow svg {
    width: 12px;
    height: 12px;
  }

  .nav-arrow:hover {
    background: #2c2e38;
    color: #ffffff;
  }

  .month-label {
    font-size: 13px;
    font-weight: 600;
    color: #ffffff;
    min-width: 112px;
    text-align: center;
  }

  .tab-pill {
    display: inline-flex;
    padding: 2px;
    border-radius: 7px;
    background: #1b1c22;
    border: 1px solid rgba(255, 255, 255, 0.08);
    gap: 2px;
  }

  .tab-opt {
    height: 22px;
    padding: 0 8px;
    border-radius: 5px;
    border: none;
    background: transparent;
    color: #9ca3af;
    font-size: 11px;
    font-weight: 500;
  }

  .tab-opt.active {
    background: #ffffff;
    color: #16171b;
    font-weight: 600;
  }

  .grid-wrap {
    padding: 0 12px 8px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    flex-shrink: 0;
  }

  .weekday-row {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    gap: 2px;
    margin-bottom: 3px;
  }

  .weekday-cell {
    text-align: center;
    font-size: 10px;
    font-weight: 600;
    color: #71717a;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    padding: 2px 0;
  }

  .day-grid {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    gap: 2px;
  }

  .day-cell {
    height: 31px;
    padding: 2px 0 0;
    border-radius: 7px;
    border: 1px solid transparent;
    background: transparent;
    color: #e4e4e7;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    transition: background 100ms ease, border-color 100ms ease;
  }

  .day-cell:hover {
    background: rgba(255, 255, 255, 0.07);
  }

  .day-cell.outside {
    color: #52525b;
  }

  .day-cell.today {
    border-color: rgba(255, 255, 255, 0.34);
    background: rgba(255, 255, 255, 0.06);
    font-weight: 700;
  }

  .day-cell.selected {
    background: #ffffff;
    border-color: #ffffff;
    color: #141519;
    font-weight: 700;
  }

  .day-num {
    font-size: 11.5px;
    line-height: 1;
    font-variant-numeric: tabular-nums;
  }

  .dot-row {
    height: 4px;
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }

  .ev-dot {
    width: 4px;
    height: 4px;
    border-radius: 50%;
  }

  .agenda-panel {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    padding: 8px 12px 6px;
    gap: 7px;
    overflow: hidden;
  }

  .agenda-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
  }

  .agenda-title-wrap {
    min-width: 0;
  }

  .agenda-date {
    font-size: 12px;
    font-weight: 600;
    color: #f4f4f6;
  }

  .mini-gcal-btn {
    height: 22px;
    padding: 0 7px;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: #202229;
    color: #d4d4d8;
    font-size: 10.5px;
    font-weight: 500;
    flex-shrink: 0;
  }

  .mini-gcal-btn:hover {
    background: #2d303a;
    color: #ffffff;
    border-color: rgba(255, 255, 255, 0.22);
  }

  .add-form {
    display: flex;
    flex-direction: column;
    gap: 5px;
    flex-shrink: 0;
  }

  .add-row {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .time-input {
    width: 78px;
    height: 28px;
    padding: 0 6px;
    border-radius: 7px;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: #1c1d23;
    color: #e4e4e7;
    font-size: 11px;
    font-family: var(--font-mono);
    color-scheme: dark;
    flex-shrink: 0;
  }

  .title-input,
  .notes-input {
    flex: 1;
    min-width: 0;
    height: 28px;
    padding: 0 8px;
    border-radius: 7px;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: #1c1d23;
    color: #f4f4f6;
    font-size: 12px;
    user-select: text;
  }

  .title-input:focus,
  .notes-input:focus,
  .time-input:focus {
    outline: none;
    border-color: rgba(255, 255, 255, 0.3);
  }

  .add-submit {
    height: 28px;
    padding: 0 10px;
    border-radius: 7px;
    border: 1px solid #ffffff;
    background: #ffffff;
    color: #16171b;
    font-size: 11.5px;
    font-weight: 600;
    flex-shrink: 0;
  }

  .add-submit:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .add-meta-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .color-strip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .color-dot {
    width: 13px;
    height: 13px;
    padding: 0;
    border-radius: 50%;
    border: 1.5px solid transparent;
  }

  .color-dot.active {
    box-shadow: 0 0 0 2px #141519, 0 0 0 3.5px #ffffff;
  }

  .note-toggle {
    height: 20px;
    padding: 0 7px;
    border-radius: 5px;
    border: 1px solid rgba(255, 255, 255, 0.08);
    background: transparent;
    color: #9ca3af;
    font-size: 10.5px;
  }

  .note-toggle:hover,
  .note-toggle.active {
    color: #ffffff;
    background: rgba(255, 255, 255, 0.08);
  }

  .cal-error {
    padding: 5px 8px;
    border-radius: 7px;
    background: rgba(239, 68, 68, 0.14);
    border: 1px solid rgba(239, 68, 68, 0.35);
    color: #fca5a5;
    font-size: 11px;
    flex-shrink: 0;
  }

  .events-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding-right: 2px;
  }

  .empty-agenda {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    color: #71717a;
    font-size: 11.5px;
    padding: 12px;
    text-align: center;
  }

  .ev-card {
    display: flex;
    gap: 8px;
    padding: 7px 9px;
    border-radius: 8px;
    background: #1b1c22;
    border: 1px solid rgba(255, 255, 255, 0.08);
  }

  .ev-bar {
    width: 3px;
    border-radius: 999px;
    flex-shrink: 0;
  }

  .ev-body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .ev-top {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }

  .ev-title {
    font-size: 12px;
    font-weight: 600;
    color: #f4f4f6;
    word-break: break-word;
    user-select: text;
  }

  .ev-when {
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: #a1a1aa;
    white-space: nowrap;
    flex-shrink: 0;
  }

  .ev-notes {
    font-size: 11px;
    color: #9ca3af;
    word-break: break-word;
    user-select: text;
  }

  .ev-actions {
    display: flex;
    align-items: center;
    gap: 5px;
    margin-top: 2px;
  }

  .ev-act {
    height: 20px;
    padding: 0 7px;
    border-radius: 5px;
    border: 1px solid rgba(255, 255, 255, 0.09);
    background: #24262e;
    color: #d4d4d8;
    font-size: 10px;
    font-weight: 500;
  }

  .ev-act:hover {
    background: #32343f;
    color: #ffffff;
    border-color: rgba(255, 255, 255, 0.2);
  }

  .ev-act.danger {
    margin-left: auto;
    color: #fca5a5;
  }

  .ev-act.danger:hover {
    background: rgba(239, 68, 68, 0.18);
    border-color: rgba(239, 68, 68, 0.4);
    color: #fecaca;
  }

  .cal-footer {
    height: 36px;
    padding: 0 12px;
    background: #1a1b20;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
  }

  .foot-status {
    font-size: 11px;
    color: #9ca3af;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .foot-notice {
    color: #86efac;
  }

  .foot-gcal-btn {
    height: 24px;
    padding: 0 10px;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.16);
    background: #272932;
    color: #ffffff;
    font-size: 11px;
    font-weight: 600;
    flex-shrink: 0;
  }

  .foot-gcal-btn:hover {
    background: #343744;
    border-color: rgba(255, 255, 255, 0.28);
  }
</style>
