// Magic Mirror — frontend (Slice 1).
//
// Native ES module. No framework, no build step. Fetches the combined
// dashboard payload, renders it with DOM text nodes (untrusted provider
// strings are never injected as HTML), and keeps the clock / relative times
// live. Dynamic positioning uses element.style (allowed by the CSP, which
// forbids inline <style> attributes and external scripts only).
//
// Spec references: §5 (API shape), §6 (frontend rules), §9 (security).

const $ = (id) => document.getElementById(id);

const DAY_START_HOUR = 7;
const DAY_END_HOUR = 22;
const IMMINENT_MINUTES = 45;
const POLL_MS = 30_000;
const CLOCK_MS = 1_000;
const RELATIVE_MS = 15_000;

const DEFAULT_TZ = "Europe/Budapest";
const DEFAULT_LOCALE = "en-GB";

let state = {
  tz: DEFAULT_TZ,
  locale: DEFAULT_LOCALE,
  dashboard: null,
  lastSuccess: null,
  error: null,
};

let pollController = null;

const CALENDAR_STORAGE_KEY = "mirror.hiddenCalendars";
let hiddenCalendars;
try {
  const saved = JSON.parse(localStorage.getItem(CALENDAR_STORAGE_KEY) || "[]");
  hiddenCalendars = new Set(Array.isArray(saved) ? saved.filter((id) => typeof id === "string") : []);
} catch {
  hiddenCalendars = new Set();
}
let calendars = [];

function visibleCalendarSection(section) {
  if (!section) return section;
  return {
    ...section,
    events: section.events.filter((event) =>
      ![...hiddenCalendars].some((id) => event.id.startsWith(`${id}:`))),
  };
}

function calendarChoices() {
  const choices = new Map(calendars);
  // Older snapshots have events but no discovery metadata. Keep their
  // calendars selectable while discovery is offline or still loading.
  for (const event of state.dashboard?.calendar?.events ?? []) {
    const match = event.id.match(/^(https?:\/\/.*?\/):/);
    if (!match || choices.has(match[1])) continue;
    const id = match[1];
    const segment = new URL(id).pathname.split("/").filter(Boolean).pop() || "Calendar";
    let name = segment;
    try { name = decodeURIComponent(segment); } catch { /* Keep the original path segment. */ }
    choices.set(id, name);
  }
  return [...choices];
}

function renderCalendarOptions() {
  const choices = calendarChoices();
  const host = $("calendar-options");
  // Do not replace a focused checkbox during periodic dashboard refreshes.
  const signature = JSON.stringify(choices);
  if (host.dataset.calendars === signature) return;
  host.dataset.calendars = signature;
  clear(host);
  if (!choices.length) {
    host.textContent = "No calendars available yet.";
    return;
  }
  for (const [id, name] of choices) {
    const label = el("label", "calendar-option");
    const input = el("input");
    input.type = "checkbox";
    input.checked = !hiddenCalendars.has(id);
    input.addEventListener("change", () => {
      if (input.checked) hiddenCalendars.delete(id);
      else hiddenCalendars.add(id);
      try {
        localStorage.setItem(CALENDAR_STORAGE_KEY, JSON.stringify([...hiddenCalendars]));
        $("calendar-save-status").textContent = "Saved in this browser.";
      } catch {
        $("calendar-save-status").textContent = "Applies for this session; browser storage is unavailable.";
      }
      renderCalendar();
    });
    label.append(input, el("span", null, name));
    host.appendChild(label);
  }
}

function initCalendarMenu() {
  const toggle = $("menu-toggle");
  const panel = $("calendar-panel");
  function close() {
    panel.hidden = true;
    toggle.setAttribute("aria-expanded", "false");
  }
  toggle.addEventListener("click", () => {
    panel.hidden = !panel.hidden;
    toggle.setAttribute("aria-expanded", String(!panel.hidden));
  });
  document.addEventListener("click", (event) => {
    if (!$("calendar-menu").contains(event.target)) close();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !panel.hidden) {
      close();
      toggle.focus();
    }
  });
}

function renderCalendar() {
  const section = visibleCalendarSection(state.dashboard?.calendar);
  renderDayGrid(section);
}

/* ------------------------------------------------------------------ *
 * Timezone helpers (Intl-based, DST-safe)
 * ------------------------------------------------------------------ */

function zonedDateParts(tz, date) {
  const dtf = new Intl.DateTimeFormat("en-CA", {
    timeZone: tz,
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  });
  const map = {};
  for (const p of dtf.formatToParts(date)) map[p.type] = p.value;
  return { year: +map.year, month: +map.month, day: +map.day };
}

function zoneOffsetMs(tz, date) {
  const dtf = new Intl.DateTimeFormat("en-US", {
    timeZone: tz,
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
  const map = {};
  for (const p of dtf.formatToParts(date)) map[p.type] = p.value;
  const asUTC = Date.UTC(
    map.year,
    map.month - 1,
    map.day,
    map.hour % 24,
    map.minute,
    map.second,
  );
  return asUTC - date.getTime();
}

// Convert a desired zone wall-clock (expressed as a UTC-like ms number) to the
// real instant, refining against the zone offset (handles DST).
function zonedToInstant(tz, wall) {
  let instant = wall - zoneOffsetMs(tz, new Date(wall));
  instant = wall - zoneOffsetMs(tz, new Date(instant));
  return instant;
}

function dayWindow(tz, date) {
  const { year, month, day } = zonedDateParts(tz, date);
  const startWall = Date.UTC(year, month - 1, day, DAY_START_HOUR, 0, 0);
  const endWall = Date.UTC(year, month - 1, day, DAY_END_HOUR, 0, 0);
  return {
    start: zonedToInstant(tz, startWall),
    end: zonedToInstant(tz, endWall),
  };
}

function clamp01(x) {
  return Math.min(1, Math.max(0, x));
}

function pct(instant, window) {
  const span = window.end - window.start;
  if (span <= 0) return 0;
  return clamp01((instant - window.start) / span) * 100;
}

/* ------------------------------------------------------------------ *
 * Day-grid geometry (pure, DOM-free — safe in a minimal vm context)
 * ------------------------------------------------------------------ */

// Split events into all-day and timed buckets, preserving input order.
function classifyCalendarEvents(events) {
  const allDay = [];
  const timed = [];
  for (const ev of events ?? []) {
    (ev.all_day ? allDay : timed).push(ev);
  }
  return { allDay, timed };
}

// Position of a timed event inside the day window, clamped to [0, 100].
// Events starting before the window pin to the top; events ending after
// the window pin to the bottom; events spanning the whole window fill it.
function eventGridGeometry(ev, window) {
  const start = parseInstant(ev.start);
  const end = parseInstant(ev.end);
  if (start == null || end == null || end <= start) {
    return { topPct: 0, heightPct: 0 };
  }
  const topPct = pct(start, window);
  const bottomPct = pct(end, window);
  return { topPct, heightPct: bottomPct - topPct };
}

// One grid line per hour boundary of the day window (7:00 through 22:00),
// ordered ascending. Labels match the ruler's "HH:00" style.
function hourGridLines(window) {
  const lines = [];
  for (let hour = DAY_START_HOUR; hour <= DAY_END_HOUR; hour++) {
    const instant = window.start + (hour - DAY_START_HOUR) * 3_600_000;
    lines.push({
      hour,
      label: `${String(hour).padStart(2, "0")}:00`,
      topPct: pct(instant, window),
    });
  }
  return lines;
}

/* ------------------------------------------------------------------ *
 * Formatting
 * ------------------------------------------------------------------ */

function fmtTime(tz, date) {
  return new Intl.DateTimeFormat(state.locale, {
    timeZone: tz,
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  }).format(date);
}

function fmtSeconds(tz, date) {
  return new Intl.DateTimeFormat(state.locale, {
    timeZone: tz,
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  })
    .format(date)
    .split(":")
    .pop();
}

function fmtDate(tz, date) {
  const s = new Intl.DateTimeFormat(state.locale, {
    timeZone: tz,
    weekday: "long",
    day: "2-digit",
    month: "short",
  }).format(date);
  return s.toUpperCase();
}

function fmtClock(tz, date) {
  return new Intl.DateTimeFormat(state.locale, {
    timeZone: tz,
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  }).format(date);
}

function fmtDay(tz, date) {
  return new Intl.DateTimeFormat(state.locale, {
    timeZone: tz,
    day: "2-digit",
    month: "short",
  })
    .format(date)
    .toUpperCase();
}

function fmtMinutes(ms) {
  const mins = Math.max(0, Math.ceil(ms / 60_000));
  return `${mins}M`;
}

function fmtDuration(ms) {
  const total = Math.max(0, Math.round(ms / 60_000));
  const h = Math.floor(total / 60);
  const m = total % 60;
  if (h > 0) return `${h}H ${m}M`;
  return `${m}M`;
}

function parseInstant(value) {
  const d = new Date(value);
  return Number.isNaN(d.getTime()) ? null : d.getTime();
}

/* ------------------------------------------------------------------ *
 * DOM helpers (text nodes only — no innerHTML with untrusted data)
 * ------------------------------------------------------------------ */

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
}

function clear(node) {
  node.replaceChildren();
}

/* ------------------------------------------------------------------ *
 * Clock (renders immediately, drift-safe)
 * ------------------------------------------------------------------ */

function renderClock() {
  const now = new Date();
  const tz = state.tz;
  const time = fmtTime(tz, now);
  const [hh, mm] = time.split(":");
  const seconds = fmtSeconds(tz, now);
  $("clock-time").textContent = `${hh}:${mm}`;
  $("clock-seconds").textContent = `:${seconds}`;
  $("clock-date").textContent = fmtDate(tz, now);
}

function scheduleClock() {
  // Align the next tick to the wall clock so ticks never drift.
  const now = Date.now();
  const delay = 1000 - (now % 1000);
  setTimeout(() => {
    renderClock();
    scheduleClock();
  }, delay);
}

/* ------------------------------------------------------------------ *
 * Weather glance
 * ------------------------------------------------------------------ */

const CONDITION_TEXT = {
  45: "COLD FOG",
  48: "RIME FOG",
  51: "LIGHT DRIZZLE",
  53: "DRIZZLE",
  55: "HEAVY DRIZZLE",
  61: "LIGHT RAIN",
  63: "RAIN",
  65: "HEAVY RAIN",
  66: "FREEZING RAIN",
  67: "FREEZING RAIN",
  71: "LIGHT SNOW",
  73: "SNOW",
  75: "HEAVY SNOW",
  77: "SNOW GRAINS",
  80: "RAIN SHOWERS",
  81: "RAIN SHOWERS",
  82: "HEAVY SHOWERS",
  85: "SNOW SHOWERS",
  86: "SNOW SHOWERS",
  95: "THUNDERSTORM",
  96: "STORM + HAIL",
  99: "STORM + HAIL",
  0: "CLEAR",
  1: "MAINLY CLEAR",
  2: "PARTLY CLOUDY",
  3: "OVERCAST",
};

const CONDITION_ICON = {
  0: "wx-clear",
  1: "wx-clear",
  2: "wx-partly-cloudy",
  3: "wx-overcast",
  45: "wx-fog",
  48: "wx-fog",
  51: "wx-drizzle",
  53: "wx-drizzle",
  55: "wx-drizzle",
  61: "wx-rain",
  63: "wx-rain",
  65: "wx-rain",
  66: "wx-rain",
  67: "wx-rain",
  71: "wx-snow",
  73: "wx-snow",
  75: "wx-snow",
  77: "wx-snow",
  80: "wx-rain",
  81: "wx-rain",
  82: "wx-rain",
  85: "wx-snow",
  86: "wx-snow",
  95: "wx-thunder",
  96: "wx-thunder",
  99: "wx-thunder",
};

function enabled(source, key) {
  return !!source?.enabled.includes(key);
}

function message(node, text, loading = false) {
  node.textContent = text;
  node.classList.toggle("waiting", loading);
}

function providerMessage(node, key, empty) {
  const d = state.dashboard;
  const waiting = d.pending.includes(key);
  const failed = d.providers[key] === "unavailable";
  message(node, waiting ? "Waiting for data" : failed ? "Unavailable" : empty, waiting);
}

function renderWeather(section) {
  const d = state.dashboard;
  const home = d.home_assistant;
  const local = home?.readings.weather;
  const available = enabled(d, "forecast") && d.providers.forecast !== "unavailable";
  const useLocal = local && (local.status === "fresh" || !available);
  $("temperature").hidden = !useLocal && !available;
  $("wx-icon").hidden = !!useLocal || !available;
  if (useLocal || available) {
    $("wx-temp").textContent = Number(useLocal ? local.value : section.temperature_c).toFixed(1);
    const icon = CONDITION_ICON[section.condition_code] ?? "wx-unknown";
    $("wx-icon").src = `assets/icons/${icon}.svg`;
    const condition = useLocal ? local.condition.replaceAll("-", " ") : CONDITION_TEXT[section.condition_code] ?? "—";
    const stale = (useLocal ? local.status : d.providers.forecast) === "stale";
    message($("wx-condition"), condition + (stale ? " · stale" : ""));
  } else {
    const waiting = d.pending.includes("forecast") || home?.pending.includes("weather");
    message($("wx-condition"), waiting ? "Waiting for data" : "Weather unavailable", !!waiting);
  }
  $("wx-pressure").hidden = !enabled(d, "forecast") || (!available && !useLocal);
  $("wx-dot").hidden = $("wx-pressure").hidden || !enabled(d, "aqi");
  $("wx-aqi").hidden = !enabled(d, "aqi");
  providerMessage($("wx-pressure"), "forecast", `${section.pressure_hpa} hPa${d.providers.forecast === "stale" ? " · stale" : ""}`);
  providerMessage($("wx-aqi"), "aqi", `AQI ${section.european_aqi}${d.providers.aqi === "stale" ? " · stale" : ""}`);
  if (d.providers.aqi === "unavailable") $("wx-aqi").textContent = "AQI · " + $("wx-aqi").textContent;
}

/* ------------------------------------------------------------------ *
 * Timeline ruler
 * ------------------------------------------------------------------ */

function renderRuler(window, events) {
  const labels = $("ruler-labels");
  clear(labels);
  const marks = [
    { t: "07:00", cls: "label" },
    { t: "10:00", cls: "label" },
    { t: "13:00", cls: "label" },
    { t: "16:00", cls: "label" },
    { t: "19:00", cls: "label" },
    { t: "22:00", cls: "label" },
  ];
  for (const m of marks) labels.appendChild(el("span", m.cls, m.t));

  const track = $("ruler-track");
  // Rebuild blocks + ticks, keep the now marker element.
  const nowEl = $("ruler-now");
  clear(track);

  // Ticks.
  const ticks = el("div", "ruler-ticks");
  const tickHeights = [8, 6, 8, 6, 10, 6, 8, 6, 8];
  for (const h of tickHeights) {
    const t = el("div", "tick");
    t.style.height = `${h}px`;
    ticks.appendChild(t);
  }
  track.appendChild(ticks);

  // Event blocks (clamped to the visible day span).
  for (const ev of events) {
    const s = parseInstant(ev.start);
    const e = parseInstant(ev.end);
    if (s == null || e == null) continue;
    const left = pct(s, window);
    const right = pct(e, window);
    if (right <= left) continue;
    const block = el("div", "ruler-block");
    block.style.left = `${left}%`;
    block.style.width = `${right - left}%`;
    track.appendChild(block);
  }

  // Now marker.
  const nowPct = pct(Date.now(), window);
  nowEl.style.left = `calc(${nowPct}% - 2px)`;
  nowEl.hidden = false;
  track.appendChild(nowEl);
}

/* ------------------------------------------------------------------ *
 * Event cards
 * ------------------------------------------------------------------ */

function urgency(ev, now) {
  const s = parseInstant(ev.start);
  let e = parseInstant(ev.end);
  if (s == null) return null;
  // An all-day event with no distinct end (no DTEND) collapses to a
  // zero-length span at midnight UTC and would read as instantly "past".
  // Treat it as lasting the whole day.
  if (ev.all_day && (e == null || e <= s)) e = s + 86_400_000;
  if (e != null && now >= e) return { kind: "past" };
  if (now >= s) return { kind: "ongoing", end: e };
  const until = s - now;
  // All-day events have no meaningful "imminent" window — they're either
  // happening or they're later.
  if (!ev.all_day && until <= IMMINENT_MINUTES * 60_000)
    return { kind: "imminent", until };
  return { kind: "later", until };
}

function renderEvents(section) {
  const host = $("events");
  clear(host);
  if (!section) return;

  const now = Date.now();
  const events = [...section.events].sort(
    (a, b) => (parseInstant(a.start) ?? 0) - (parseInstant(b.start) ?? 0),
  );

  // The single most urgent upcoming/ongoing event gets the hero treatment.
  let heroId = null;
  for (const ev of events) {
    const u = urgency(ev, now);
    if (u && (u.kind === "ongoing" || u.kind === "imminent")) {
      heroId = ev.id;
      break;
    }
  }

  for (const ev of events.slice(0, 6)) {
    const u = urgency(ev, now);
    const isHero = ev.id === heroId;
    const classes = ["event"];
    if (isHero) classes.push("imminent");
    if (ev.all_day) classes.push("allday");
    const card = el("div", classes.join(" "));

    const top = el("div", "event-top");
    const timeWrap = el("div", "event-time");
    const start = parseInstant(ev.start);
    const chipText =
      start == null
        ? "--:--"
        : ev.all_day
          ? fmtDay(state.tz, new Date(start))
          : fmtClock(state.tz, new Date(start));
    timeWrap.appendChild(el("span", "chip", chipText));
    if (u) {
      let badgeText;
      if (u.kind === "ongoing") badgeText = "NOW";
      else if (u.kind === "imminent") badgeText = `T-MINUS ${fmtMinutes(u.until)}`;
      else if (u.kind === "later") badgeText = `IN ${fmtDuration(u.until)}`;
      else badgeText = "DONE";
      timeWrap.appendChild(el("span", "badge", badgeText));
    }
    top.appendChild(timeWrap);
    if (ev.location) top.appendChild(el("span", "event-location", ev.location));
    card.appendChild(top);

    // The API always redacts event descriptions.
    const body = el("div", "event-body");
    body.appendChild(el("span", "title", ev.title));
    card.appendChild(body);

    host.appendChild(card);
  }
}

/* ------------------------------------------------------------------ *
 * Day grid (vertical day view — supersedes the horizontal ruler)
 * ------------------------------------------------------------------ */

function renderDayGrid(section) {
  const host = $("events");
  clear(host);
  if (!section) return;

  if (!section.events.length) {
    const note = el("p", "calendar-empty");
    providerMessage(note, "calendar", "No events in visible calendars.");
    host.appendChild(note);
  }

  const now = new Date();
  const window = dayWindow(state.tz, now);
  const { allDay, timed } = classifyCalendarEvents(section.events);

  // Date header: weekday + day number.
  const parts = zonedDateParts(state.tz, now);
  const weekday = new Intl.DateTimeFormat(state.locale, {
    timeZone: state.tz,
    weekday: "long",
  }).format(now);
  const header = el("div", "day-header");
  header.id = "day-header";
  header.appendChild(el("span", "day-weekday", weekday));
  header.appendChild(el("span", "day-number", String(parts.day)));
  const month = new Intl.DateTimeFormat(state.locale, { timeZone: state.tz, month: "short" });
  header.appendChild(el("span", "day-date", month.format(now)));
  host.appendChild(header);

  // All-day row: one full-width bar per all-day event.
  const allDayRow = el("div", "allday-row");
  allDayRow.id = "allday-row";
  for (const ev of allDay) {
    const bar = el("div", "allday-bar");
    bar.appendChild(el("span", "title", ev.title));
    const start = parseInstant(ev.start);
    if (start != null) bar.appendChild(el("span", "agenda-date", fmtDay(state.tz, new Date(start))));
    allDayRow.appendChild(bar);
  }
  host.appendChild(allDayRow);

  // Time grid: one line per hour, positioned event blocks, now indicator.
  const grid = el("div", "day-grid");
  grid.id = "day-grid";
  for (const line of hourGridLines(window)) {
    const hourLine = el("div", "hour-line");
    hourLine.style.top = `${line.topPct}%`;
    hourLine.appendChild(el("span", "hour-label", line.label));
    grid.appendChild(hourLine);
  }
  host.appendChild(grid);
  // Give simultaneous events separate columns within each overlapping group.
  const groups = [];
  timed.sort((a, b) => parseInstant(a.start) - parseInstant(b.start));
  for (const ev of timed) {
    const geo = eventGridGeometry(ev, window);
    const block = el("div", "event-block");
    block.appendChild(el("span", "title", ev.title));
    const s = parseInstant(ev.start);
    const e = parseInstant(ev.end);
    block.appendChild(
      el(
        "span",
        "time-range",
        `${s != null ? fmtClock(state.tz, new Date(s)) : "--:--"}–` +
          `${e != null ? fmtClock(state.tz, new Date(e)) : "--:--"}`,
      ),
    );
    if (geo.heightPct > 0) {
      block.style.top = `${geo.topPct}%`;
      block.style.height = `${geo.heightPct}%`;
      let group = groups.at(-1);
      if (!group || s >= group.end) {
        group = { end: e, columns: [] };
        groups.push(group);
      }
      group.end = Math.max(group.end, e);
      let column = group.columns.find(c => c.end <= s);
      if (!column) {
        column = { blocks: [] };
        group.columns.push(column);
      }
      column.end = e;
      column.blocks.push(block);
      grid.appendChild(block);
    } else {
      // The API returns a rolling, multi-day agenda. Keep events
      // through midnight and later dates visible outside today's time axis.
      block.className = "agenda-entry";
      if (s != null) block.appendChild(el("span", "agenda-date", fmtDay(state.tz, new Date(s))));
      host.appendChild(block);
    }
  }
  for (const { columns } of groups) {
    if (columns.length === 1) continue;
    columns.forEach(({ blocks }, i) => {
      for (const block of blocks) {
        block.style.left = `${100 * i / columns.length}%`;
        block.style.width = `${100 / columns.length}%`;
      }
    });
  }
  const nowLine = el("div", "now-line");
  nowLine.id = "now-line";
  nowLine.style.top = `${pct(Date.now(), window)}%`;
  grid.appendChild(nowLine);
}

/* ------------------------------------------------------------------ *
 * Transit
 * ------------------------------------------------------------------ */

const transitModes = {
  tram: "Tram", bus: "Bus", trolleybus: "Trolleybus",
  metro: "Metro", hev: "HÉV", night: "Night service", unknown: "Unknown mode",
};

function departureBadge(departure, compact = false) {
  const mode = Object.hasOwn(transitModes, departure.mode) ? departure.mode : "unknown";
  const badge = el("span", `route-badge mode-${mode}${compact ? " route-badge-small" : ""}`);
  badge.setAttribute("aria-label", `${transitModes[mode]}, route ${departure.route}`);
  badge.title = `${transitModes[mode]}, route ${departure.route}`;
  const icon = el("span", "mode-icon");
  icon.setAttribute("aria-hidden", "true");
  badge.appendChild(icon);
  badge.appendChild(el("span", null, departure.route));
  return badge;
}

function renderTransit(section) {
  const heroHost = $("transit-hero");
  const secHost = $("transit-secondary");
  clear(heroHost);
  clear(secHost);
  if (!section) return;

  const now = Date.now();
  const deps = section.departures
    .map((d) => ({ d, t: parseInstant(d.predicted_time ?? d.scheduled_time) }))
    .filter((x) => x.t != null && x.t >= now)
    .sort((a, b) => a.t - b.t);

  if (deps.length === 0) return;

  const [hero, ...rest] = deps;
  const hd = hero.d;
  const heroLeft = el("div", "left");
  heroLeft.appendChild(departureBadge(hd));
  const info = el("div");
  info.appendChild(el("span", "dest", hd.destination));
  const meta = el("div", "meta");
  const sched = parseInstant(hd.scheduled_time);
  meta.appendChild(
    el("span", "time", sched != null ? fmtClock(state.tz, new Date(sched)) : "--:--"),
  );
  if (hd.platform) {
    meta.appendChild(el("span", "dot", "•"));
    meta.appendChild(el("span", null, `PLATFORM ${hd.platform}`));
  }
  meta.appendChild(el("span", "dot", "•"));
  const delay = hd.delay_seconds;
  const status =
    !hd.realtime
      ? "SCHEDULED"
      : delay === 0
        ? "ON TIME"
        : delay > 0
          ? `+${Math.round(delay / 60)}M DELAY`
          : `${Math.round(delay / 60)}M EARLY`;
  meta.appendChild(el("span", "status", status));
  info.appendChild(meta);
  heroLeft.appendChild(info);
  heroHost.appendChild(heroLeft);

  const heroRight = el("div", "right");
  const mins = Math.max(0, Math.ceil((hero.t - now) / 60_000));
  heroRight.appendChild(el("div", "minutes", String(mins).padStart(2, "0")));
  heroRight.appendChild(el("div", "minutes-label", "MINUTES"));
  heroHost.appendChild(heroRight);

  for (const r of rest.slice(0, 2)) {
    const d = r.d;
    const item = el("div", "transit-item");
    const left = el("div");
    const row = el("div", "departure-row");
    row.appendChild(departureBadge(d, true));
    row.appendChild(el("span", "dest", d.destination));
    left.appendChild(row);
    if (d.platform) left.appendChild(el("span", "platform", `PLATFORM ${d.platform}`));
    item.appendChild(left);
    const right = el("div", "right");
    const sched = parseInstant(d.scheduled_time);
    right.appendChild(
      el("div", "time", sched != null ? fmtClock(state.tz, new Date(sched)) : "--:--"),
    );
    const mins2 = Math.max(0, Math.ceil((r.t - now) / 60_000));
    right.appendChild(el("div", "mins", `${mins2}M`));
    item.appendChild(right);
    secHost.appendChild(item);
  }
}

/* ------------------------------------------------------------------ *
 * News
 * ------------------------------------------------------------------ */

let newsSignature = null;

function renderNews(section) {
  const host = $("news-track");
  if (!section || section.items.length === 0) {
    newsSignature = null;
    clear(host);
    return;
  }

  // Skip re-render when the feed is unchanged: rebuilding the DOM would
  // restart the ticker animation on every 15s relative-time refresh.
  const signature = section.items
    .map((i) => `${i.id}|${i.title}|${i.published_at}`)
    .join("\u0000");
  if (signature === newsSignature) return;
  newsSignature = signature;

  clear(host);
  const buildItem = (item) => {
    const row = el("div", "news-item");
    const pub = parseInstant(item.published_at);
    row.appendChild(
      el("span", "time", pub != null ? fmtClock(state.tz, new Date(pub)) : "--:--"),
    );
    row.appendChild(el("span", "sep", "//"));
    row.appendChild(el("p", "text", item.title));
    return row;
  };

  // Render every item once, then duplicate the set so the track is exactly
  // 2x the content width — the -50% loop point is mathematically exact.
  const items = section.items.map(buildItem);
  for (const row of items) host.appendChild(row);
  for (const row of items) {
    const copy = row.cloneNode(true);
    copy.setAttribute("aria-hidden", "true");
    host.appendChild(copy);
  }

  // Constant scroll speed (~50px/s) regardless of content length.
  const half = host.scrollWidth / 2;
  host.style.animationDuration = `${Math.max(half / 50, 10)}s`;
}

/* ------------------------------------------------------------------ *
 * Orchestration
 * ------------------------------------------------------------------ */

function periodAt(periods, tz, now) {
  const local = new Intl.DateTimeFormat("en-GB", {
    timeZone: tz, hourCycle: "h23", hour: "2-digit", minute: "2-digit",
  }).format(now);
  const sorted = [...periods].sort((a, b) => a.start.localeCompare(b.start));
  return sorted.filter((p) => p.start <= local).at(-1) ?? sorted.at(-1);
}

function co2Color(ppm) {
  return ppm < 1000 ? "#70e5a0" : ppm < 1500 ? "#ffda52" : "#ff6666";
}

function drawHistory(home) {
  const canvas = $("co2-chart");
  const end = Math.floor(Date.now() / 300000) * 300;
  const points = home.history.filter(p => p.time >= end - home.history_hours * 3600 && p.time < end);
  const enough = points.length > 1;
  $("history-axis").hidden = !enough;
  canvas.hidden = !enough;
  $("history-caption").textContent = `Past ${home.history_hours}h${home.history_status === "stale" ? " · stale" : ""}`;
  $("history-message").hidden = enough;
  if (!enough) {
    const waiting = !points.length && home.history_outcome === "loading";
    const failed = home.history_outcome === "failed";
    message($("history-message"), waiting ? "Waiting for data" :
      failed ? "History unavailable" : "Insufficient history", waiting);
    return;
  }
  const step = 5;
  canvas.width = home.history_hours * 12 * step;
  canvas.height = 120;
  const ctx = canvas.getContext("2d");
  const max = Math.max(1600, ...points.map((p) => p.ppm));
  const axis = $("history-axis");
  clear(axis);
  for (const fraction of [0, 0.25, 0.5, 0.75, 1]) {
    const t = end - (1 - fraction) * home.history_hours * 3600;
    axis.appendChild(el("span", null, fmtClock(state.tz, new Date(t * 1000))));
  }
  // Position by UTC timestamp, keeping missing intervals empty even across DST.
  for (const { time, ppm } of points) {
    ctx.fillStyle = co2Color(ppm);
    const height = canvas.height * ppm / max;
    ctx.fillRect(canvas.width - (end - time) / 300 * step, canvas.height - height, step, height);
  }
  ctx.fillStyle = "#ffffff66";
  for (const threshold of [1000, 1500]) {
    ctx.fillRect(0, canvas.height * (1 - threshold / max), canvas.width, 1);
  }
}

const deviceTitles = {
  indoor: "Indoor", air_quality: "Air quality", electricity: "Electricity",
  lighting: "Lights", purifier: "Air purifier", ups: "UPS", diagnostics: "Diagnostics",
};

let editor = null;
const lightButtons = new Map();

function closeLight(restore = false) {
  if (!editor) return;
  const button = lightButtons.get(editor.key);
  clearTimeout(editor.timer);
  editor = null;
  $("light-panel").hidden = true;
  clear($("light-panel"));
  button?.setAttribute("aria-expanded", "false");
  if (restore) button?.focus();
}

function keepOpen(e) {
  clearTimeout(e.timer);
  e.timer = setTimeout(() => {
    if (editor === e) closeLight($("light-panel").contains(document.activeElement));
  }, e.seconds * 1000);
}

// A native range emits input for previews and change for a committed
// gesture. Serialize commits and keep only the latest per parameter.
async function sendLight(e, field, value) {
  e.queue.set(field, value);
  e.note.textContent = "Applying…";
  if (e.pending) return;
  e.pending = true;
  e.power.disabled = true;
  let failed = false;
  while (e.queue.size && e === editor) {
    const wait = (e.nextSend ?? 0) - Date.now();
    if (wait > 0) await new Promise(resolve => setTimeout(resolve, wait));
    if (e !== editor) break;
    e.nextSend = Date.now() + 250;
    const [name, target] = e.queue.entries().next().value;
    e.queue.delete(name);
    try {
      const response = await fetch("./api/v1/lighting/" + encodeURIComponent(e.key), {
        method: "POST", mode: "same-origin", redirect: "error",
        headers: { "Content-Type": "application/json", "X-Mirror-Control": "1" },
        signal: AbortSignal.timeout(13000),
        body: JSON.stringify({ [name]: target }),
      });
      if (!response.ok) failed = true;
    } catch { failed = true; }
  }
  e.pending = false;
  if (editor !== e) {
    if (!editor?.pending) await fetchDashboard();
    return;
  }
  e.power.disabled = false;
  e.note.textContent = failed ? "Not confirmed · check state" : "";
  if (failed) syncLight(e, e.light);
  await fetchDashboard();
}

function syncLight(e, light) {
  e.light = light;
  if (e.pending) return;
  e.power.textContent = light.on ? "On" : "Off";
  e.power.setAttribute("aria-checked", String(light.on));
  for (const [field, { input, label, title, unit }] of e.sliders) {
    if (e.dragging === field) continue;
    const dim = field === "brightness_pct";
    const bounds = dim ? (light.dimmable ? [1, 100] : null) : light.bounds;
    input.parentElement.hidden = !bounds;
    if (!bounds) continue;
    [input.min, input.max] = bounds;
    input.disabled = !light.on;
    const value = dim ? light.percent : light.kelvin;
    input.value = value ?? bounds[0];
    label.textContent = title + (light.on && value != null ? value + unit : "—");
  }
}

function openLight(device) {
  const [key, seconds] = device.control;
  const toggle = editor?.key === key;
  closeLight(toggle);
  if (toggle) return;
  const panel = $("light-panel");
  const power = el("button");
  const dismiss = el("button", null, "Close");
  const note = el("span", "light-status");
  note.setAttribute("role", "status");
  const e = editor = { key, seconds, power, note, sliders: new Map(), queue: new Map() };
  lightButtons.get(key).setAttribute("aria-expanded", "true");
  power.setAttribute("role", "switch");
  power.setAttribute("aria-label", device.label);
  power.onclick = () => sendLight(e, "on", !e.light.on);
  dismiss.onclick = () => closeLight(true);
  panel.onkeydown = event => {
    if (event.key === "Escape") closeLight(true);
    else keepOpen(e);
  };
  panel.onpointerdown = panel.onfocusin = () => keepOpen(e);
  panel.append(el("strong", null, device.label), power, dismiss, note);
  for (const [field, title, unit] of [
    ["brightness_pct", "Brightness ", "%"], ["color_temp_kelvin", "Warm → cool ", " K"],
  ]) {
    const wrap = el("label");
    const label = el("span");
    const input = el("input");
    input.type = "range";
    input.onpointerdown = () => { e.dragging = field; };
    input.onpointerup = () => { e.dragging = null; };
    input.oninput = () => {
      keepOpen(e);
      e.dragging = field;
      label.textContent = title + input.value + unit;
    };
    input.onchange = () => {
      e.dragging = null;
      sendLight(e, field, Number(input.value));
    };
    input.onblur = input.onpointercancel = () => {
      if (e.dragging === field) {
        e.dragging = null;
        syncLight(e, e.light);
      }
    };
    wrap.append(label, input);
    panel.append(wrap);
    e.sliders.set(field, { input, label, title, unit });
  }
  syncLight(e, device.reading.light);
  panel.hidden = false;
  keepOpen(e);
  power.focus();
}

function renderDevices(devices, visible) {
  const focused = document.activeElement?.dataset?.light;
  lightButtons.clear();
  const panel = $("devices");
  clear(panel);
  panel.hidden = true;
  for (const [group, title] of Object.entries(deviceTitles)) {
    if (!visible.has(group)) continue;
    const items = devices.filter(d => d.group === group);
    if (!items.length) continue;
    const row = el("div", "device-row");
    row.append(el("span", "room-label", title));
    for (const device of items) {
      const { label, reading, status, pending, control } = device;
      let text = pending ? "Waiting for data" : "Unavailable";
      if (reading && status !== "unavailable") {
        const { value, unit } = reading;
        const number = Number(value);
        const display = Number.isFinite(number) ? String(+number.toFixed(unit === "°C" ? 1 : 3)) : value;
        text = display + (unit && !["°C", "%"].includes(unit) ? " " : "") + unit;
        if (status === "stale") text += " · stale";
      }
      if (group === "lighting" && control && status === "fresh" && reading?.light) {
        const button = el("button", "light-button", label + " " + text);
        const [key] = control;
        button.dataset.light = key;
        button.setAttribute("aria-controls", "light-panel");
        button.setAttribute("aria-expanded", String(key === editor?.key));
        button.onclick = () => openLight(device);
        lightButtons.set(key, button);
        if (key === editor?.key) syncLight(editor, reading.light);
        row.append(button);
      } else row.append(el("span", null, label + " " + text));
    }
    panel.append(row);
    panel.hidden = false;
  }
  if (editor && !lightButtons.has(editor.key)) closeLight();
  if (focused) lightButtons.get(focused)?.focus();
  return !panel.hidden;
}

function renderIndoor(home, visible) {
  const readings = home?.readings ?? {};
  const measurement = (key, digits, label = "", className = "") => {
    const node = el("strong", className);
    node.hidden = !enabled(home, key);
    const r = readings[key];
    if (!r) {
      const waiting = home?.pending.includes(key);
      const name = key.endsWith("_humidity") ? "Humidity · " :
        key.endsWith("_temperature") ? "Temperature · " : label;
      message(node, name + (waiting ? "Waiting for data" : "Unavailable"), !!waiting);
      node.classList.toggle("missing", true);
    } else {
      const value = digits == null ? r.value : Number(r.value).toFixed(digits);
      const space = r.unit && !["°C", "%"].includes(r.unit) ? " " : "";
      node.textContent = `${label}${value}${space}${r.unit}${r.status === "stale" ? " · stale" : ""}`;
    }
    return node;
  };
  const rooms = $("rooms");
  clear(rooms);
  for (const [prefix, label] of [["living", "Living Room"], ["second_room", "Second room"]]) {
    if (!enabled(home, prefix + "_temperature") && !enabled(home, prefix + "_humidity")) continue;
    const room = el("div", "room");
    room.append(el("span", "room-label", label),
      measurement(prefix + "_temperature", 1),
      measurement(prefix + "_humidity", 0, "", "humidity"));
    rooms.appendChild(room);
  }
  const climate = visible.has("climate");
  const history = visible.has("history") && enabled(home, "co2") && home.history_hours > 0;
  rooms.hidden = !climate || !rooms.childElementCount;
  $("co2").hidden = !(history || (climate && enabled(home, "co2")));
  $("co2").replaceChildren(measurement("co2", 0, "CO₂  "));
  $("co2").style.color = readings.co2 ? co2Color(+readings.co2.value) : "";
  $("air-quality").hidden = !climate || !enabled(home, "air_quality");
  $("air-quality").replaceChildren(measurement("air_quality", null, "Air quality · "));
  $("air").hidden = $("co2").hidden && $("air-quality").hidden;
  for (const id of ["history-caption", "co2-chart", "history-axis", "history-message"]) $(id).hidden = !history;
  if (history) drawHistory(home);
  const energy = visible.has("energy") && (enabled(home, "energy") || enabled(home, "power"));
  $("energy").hidden = !energy;
  $("energy").replaceChildren(measurement("power", null, "Power "), "  ",
    measurement("energy", null, "Energy "), " · Experimental");
  const devices = renderDevices(home?.devices ?? [], visible);
  $("indoor").hidden = rooms.hidden && $("air").hidden && !energy && !devices;
}

let artModule;
function renderPresentation(d) {
  const period = periodAt(d.periods, state.tz, new Date());
  document.body.dataset.period = period.name;
  const visible = new Set(period.sections);
  if (d.pixel_art || artModule) {
    artModule ??= import("./pixel-art.js");
    artModule.then(({ update }) => update(visible.has("pixel_art") && d.pixel_art, state.tz, new Date()))
      .catch(() => { artModule = null; });
  }
  for (const name of ["calendar", "transit", "news"]) {
    $(name).hidden = !visible.has(name) || !enabled(d, name);
    $(name).classList.toggle("stale", d[name].status === "stale");
  }
  $("calendar-menu").hidden = $("calendar").hidden;
  $("current-weather").hidden = !visible.has("weather") ||
    !(enabled(d, "forecast") || enabled(d.home_assistant, "weather"));
  $("forecast").hidden = !visible.has("forecast") || !enabled(d, "forecast");
  $("weather-glance").hidden = $("current-weather").hidden && $("forecast").hidden;
  const f = d.forecast;
  providerMessage($("forecast"), "forecast", f
    ? `${fmtDay(state.tz, new Date(f.date + "T12:00Z"))}  ${Math.round(f.low)}° / ${Math.round(f.high)}°${d.providers.forecast === "stale" ? " · stale" : ""}`
    : "No forecast");
  renderIndoor(d.home_assistant, visible);
}

function renderAll() {
  const d = state.dashboard;
  if (!d) return;
  renderPresentation(d);
  renderWeather(d.weather);
  renderCalendar();
  renderCalendarOptions();
  renderTransit(d.transit);
  $("transit-message").hidden = !!$("transit-hero").childElementCount;
  providerMessage($("transit-message"), "transit", "No upcoming departures");
  $("news-message").hidden = !!d.news.items.length;
  providerMessage($("news-message"), "news", "No headlines");
  if (!$("news").hidden) renderNews(d.news);
}

function disconnected(d) {
  if (!d) return;
  d.pending = [];
  for (const key of Object.keys(d.providers)) {
    if (d.providers[key] === "fresh") d.providers[key] = "stale";
  }
  for (const key of ["calendar", "transit", "news"]) d[key].status = d.providers[key];
  const home = d.home_assistant;
  if (home) {
    home.pending = [];
    for (const device of home.devices ?? []) {
      device.pending = false;
      if (device.reading) device.status = device.reading.status = "stale";
    }
    home.history_outcome = "failed";
    home.history_status = d.providers.history;
    for (const reading of Object.values(home.readings)) reading.status = "stale";
  }
}

async function fetchDashboard() {
  pollController?.abort();
  const controller = pollController = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 8_000);
  try {
    const res = await fetch("./api/v1/dashboard", {
      signal: controller.signal,
      headers: { Accept: "application/json" },
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    if (!data?.providers || !Array.isArray(data.enabled) || !Array.isArray(data.pending)) throw new Error("bad payload");
    if (controller !== pollController) return;
    state.dashboard = data;
    state.tz = data.timezone || state.tz;
    state.lastSuccess = Date.now();
    state.error = null;
    message($("connection"), "");
    renderAll();
    renderClock();
    // Fetch after the dashboard has refreshed the calendar discovery cache.
    try {
      const response = await fetch("./api/v1/calendars", {
        signal: controller.signal,
        headers: { Accept: "application/json" },
      });
      if (response.ok) {
        calendars = await response.json();
        renderCalendarOptions();
      }
    } catch {
      // Keep the last successful menu when temporarily offline.
      if (!calendarChoices().length) $("calendar-options").textContent = "Calendars unavailable. Retrying…";
    }
  } catch (err) {
    if (controller !== pollController) return;
    message($("connection"), "Offline");
    disconnected(state.dashboard);
    renderAll();
    state.error = String(err?.message ?? err);
  } finally {
    clearTimeout(timeout);
  }
}

let firstPoll = true;
function poll() {
  fetchDashboard().finally(() => {
    setTimeout(poll, firstPoll ? 2500 : POLL_MS);
    firstPoll = false;
  });
}

function init() {
  message($("connection"), "Waiting for data", true);
  initCalendarMenu();
  renderClock();
  scheduleClock();
  poll();
  // Refresh relative times / urgency on a slower cadence.
  setInterval(() => {
    if (state.dashboard) renderAll();
  }, RELATIVE_MS);
}

init();
