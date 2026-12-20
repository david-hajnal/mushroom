import { paint } from "./christmas.js";

export function inSeason(config, zone, now) {
  if (!config.seasonal) return true;
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone: zone, month: "2-digit", day: "2-digit",
  }).formatToParts(now);
  const date = parts.find(p => p.type === "month").value + "-" +
    parts.find(p => p.type === "day").value;
  const { start, end } = config;
  return start <= end ? date >= start && date <= end : date >= start || date <= end;
}

export function scheduler(draw, fps) {
  const interval = 1000 / fps;
  let timer = null, origin, next, elapsed = 0;
  function tick() {
    const now = performance.now();
    if (now >= next) {
      draw(elapsed + (now - origin) / 1000);
      next += (1 + Math.floor((now - next) / interval)) * interval;
    }
    timer = setTimeout(tick, Math.ceil(next - performance.now()));
  }
  return running => {
    if (running === (timer !== null)) return;
    if (running) {
      origin = performance.now();
      next = origin + interval;
      timer = setTimeout(tick, Math.ceil(interval));
    } else {
      clearTimeout(timer);
      timer = null;
      elapsed += (performance.now() - origin) / 1000;
    }
  };
}

function mount(slot, config) {
  const cards = document.createElement("div");
  cards.className = "pixel-cards";
  const painters = config.scenes.map(name => {
    const card = document.createElement("div");
    const canvas = document.createElement("canvas");
    const caption = document.createElement("div");
    caption.textContent = name.replace("_", " ").toUpperCase();
    card.append(canvas, caption);
    cards.append(card);
    return paint(canvas, name);
  });
  const draw = time => { for (const painter of painters) painter(time); };
  draw(0);
  slot.append(cards);
  slot.hidden = false;
  const run = scheduler(draw, config.fps);
  const motion = matchMedia("(prefers-reduced-motion: reduce)");
  let visible = false, disposed = false;
  const sync = () => run(!disposed && visible && !cards.hidden && !document.hidden && !motion.matches);
  const intersection = new IntersectionObserver(entries => {
    visible = entries.at(-1).isIntersecting;
    sync();
  });
  intersection.observe(cards);
  motion.addEventListener("change", sync);
  document.addEventListener("visibilitychange", sync);

  // The slot shares the flexible agenda track but contributes no intrinsic size.
  const events = document.getElementById("events");
  const calendar = document.getElementById("calendar");
  function fit() {
    const box = slot.getBoundingClientRect();
    const top = calendar.hidden ? 0 : events.getBoundingClientRect().bottom - box.top + 12;
    const count = painters.length;
    const height = box.height - top;
    const width = Math.floor(Math.min((box.width + 8) / count - 10, (height - 25) * 16 / 11));
    cards.hidden = width < 128;
    if (!cards.hidden) {
      const size = Math.floor(width / 64) * 64;
      cards.style.width = ((size + 10) * count - 8) + "px";
      cards.style.top = Math.floor(top + (height - size * 11 / 16 - 25) / 2) + "px";
    }
    sync();
  }
  const resize = new ResizeObserver(fit);
  for (const el of [slot, calendar, events, document.getElementById("timeline")]) resize.observe(el);
  fit();
  return () => {
    disposed = true;
    run(false);
    resize.disconnect();
    intersection.disconnect();
    motion.removeEventListener("change", sync);
    document.removeEventListener("visibilitychange", sync);
    cards.remove();
    slot.hidden = true;
  };
}

let key, dispose;
export function update(config, zone, now) {
  const active = config && inSeason(config, zone, now);
  const next = active ? JSON.stringify([config.scenes, config.fps]) : null;
  if (next === key) return;
  dispose?.();
  dispose = active ? mount(document.getElementById("pixel-art"), config) : null;
  key = next;
}
