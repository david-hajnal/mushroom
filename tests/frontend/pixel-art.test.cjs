const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

function load(globals = {}) {
  const ctx = vm.createContext(globals);
  for (const file of ["christmas", "pixel-art"]) {
    const source = fs.readFileSync(path.join(__dirname, "../../static/assets", file + ".js"), "utf8");
    vm.runInContext(source.replace(/^import .*$/m, "").replaceAll("export function", "function"), ctx);
  }
  return ctx;
}

const zone = "Europe/Budapest";
const config = { seasonal: true, start: "12-01", end: "01-06", fps: 8, scenes: ["woods_cabin", "fireplace"] };

test("inclusive season follows Budapest midnight, including New Year", () => {
  const { inSeason } = load();
  for (const [instant, active] of [
    ["2026-11-30T22:59Z", false], ["2026-11-30T23:00Z", true],
    ["2026-12-24T11:00Z", true], ["2026-12-31T22:59Z", true],
    ["2026-12-31T23:00Z", true], ["2027-01-06T22:59Z", true],
    ["2027-01-06T23:00Z", false],
  ]) assert.equal(inSeason(config, zone, new Date(instant)), active, instant);
  const summer = new Date("2026-06-01T10:00Z");
  assert.equal(inSeason({ ...config, seasonal: false }, zone, summer), true);
  assert.equal(inSeason({ ...config, start: "06-01", end: "06-01" }, zone, summer), true);
  assert.equal(inSeason(config, "UTC", new Date("2026-11-30T23:00Z")), false);
});

test("one monotonic timer skips missed frames and excludes paused time", () => {
  let now = 0, pending;
  const { scheduler } = load({
    performance: { now: () => now },
    setTimeout(fn, delay) {
      assert.equal(pending, undefined);
      pending = { fn, delay };
      return 1;
    },
    clearTimeout() { pending = undefined; },
  });
  const frames = [];
  const run = scheduler(t => frames.push(t), 8);
  function step(ms) {
    now += ms;
    const { fn } = pending;
    pending = undefined;
    fn();
  }
  run(true);
  run(true);
  step(130);
  assert.equal(pending.delay, 120);
  step(1000);
  assert.deepEqual(frames, [0.13, 1.13]);
  run(false);
  now += 60000;
  run(true);
  step(125);
  assert.equal(frames.at(-1), 1.255);
  run(false);
  assert.equal(pending, undefined);
});

test("refreshes reuse both canvases and layers, periods release all observers and listeners", () => {
  const motion = new EventTarget();
  motion.matches = true;
  const document = new EventTarget();
  const slot = { hidden: true, append(node) { this.cards = node; },
    getBoundingClientRect: () => ({ top: 0, width: 800, height: 600 }) };
  let created = 0, frames = 0, timers = 0, observers = 0, intersect;
  const layers = new Set();
  document.createElement = tag => {
    if (tag === "canvas") created++;
    return {
      style: {}, append() {}, remove() { delete slot.cards; },
      getContext: () => ({ fillRect() {}, drawImage(layer) { layers.add(layer); frames++; } }),
    };
  };
  const hosts = { "pixel-art": slot, calendar: { hidden: true }, events: {} };
  document.getElementById = id => hosts[id] ?? null;
  class Observer {
    constructor() { observers++; }
    observe(target) { assert.ok(target, "observer requires a live element"); }
    disconnect() { observers--; }
  }
  const { update } = load({
    document, matchMedia: () => motion, performance: { now: () => 0 },
    ResizeObserver: Observer,
    IntersectionObserver: class extends Observer {
      constructor(fn) { super(); intersect = visible => fn([{ isIntersecting: visible }]); }
    },
    setTimeout() { timers++; return 1; }, clearTimeout() { timers--; },
  });
  const now = new Date("2026-12-24T10:00Z");
  update(null);
  assert.equal(created, 0);
  update(config, zone, now);
  intersect(true);
  assert.equal(frames, 2);
  assert.equal(timers, 0);
  motion.matches = false;
  motion.dispatchEvent(new Event("change"));
  for (let i = 0; i < 50; i++) update({ ...config }, zone, now);
  assert.equal(created, 4);
  assert.equal(layers.size, 2);
  assert.equal(timers, 1);
  document.hidden = true;
  document.dispatchEvent(new Event("visibilitychange"));
  assert.equal(timers, 0);
  document.hidden = false;
  document.dispatchEvent(new Event("visibilitychange"));
  assert.equal(timers, 1);
  intersect(false);
  assert.equal(timers, 0);
  intersect(true);
  update(null);
  assert.equal(slot.hidden, true);
  assert.equal(observers, 0);
  motion.dispatchEvent(new Event("change"));
  assert.equal(timers, 0);
  update({ ...config, scenes: ["fireplace"] }, zone, now);
  intersect(true);
  assert.equal(created, 6);
  update(config, zone, new Date("2027-01-06T23:00Z"));
  assert.equal(slot.cards, undefined);
  assert.equal(observers, 0);
  assert.equal(timers, 0);
});
