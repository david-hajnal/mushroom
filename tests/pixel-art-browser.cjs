// Optional development check. Run from the repository root with Playwright available.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { chromium } = require("playwright");

const noon = Date.parse("2026-12-24T11:00:00Z");
const later = minutes => new Date(noon + minutes * 60000).toISOString();
const readings = {
  living_temperature: { value: 21, unit: "°C" },
  second_room_temperature: { value: 20, unit: "°C" },
  co2: { value: 775, unit: "ppm" },
};
const art = { fps: 8, seasonal: true, start: "12-01", end: "01-06", scenes: ["fireplace", "woods_cabin"] };
const data = {
  timezone: "Europe/Budapest", pending: [], pixel_art: art,
  enabled: ["forecast", "calendar", "transit", "news"],
  providers: { forecast: "fresh", calendar: "fresh", transit: "fresh", news: "fresh" },
  periods: [
    { name: "daytime", start: "09:00", sections: "weather climate calendar pixel_art transit news lighting".split(" ") },
    { name: "evening", start: "18:00", sections: "weather climate history calendar forecast pixel_art lighting".split(" ") },
    { name: "night", start: "20:00", sections: ["weather", "climate"] },
  ],
  forecast: { date: "2026-12-25", low: -5, high: 1 },
  weather: { condition_code: 0, temperature_c: -2 },
  calendar: {
    status: "fresh",
    events: [25, 85].map((m, i) => ({
      id: "demo:" + i, start: later(m), end: later(m + 45),
      title: ["Winter walk", "Bake gingerbread"][i],
    })),
  },
  news: { status: "fresh", items: [
    { id: "item", title: "Winter market opens by the river", published_at: later(-60), source: "Local" },
  ] },
  transit: { status: "fresh", departures: [
    { route: "4", mode: "tram", destination: "City Centre", scheduled_time: later(8) },
  ] },
  home_assistant: {
    enabled: Object.keys(readings), readings, pending: [], history_hours: 12,
    history: Array.from({ length: 144 }, (_, i) => ({
      time: Date.parse(later(450)) / 1000 - 300 * (144 - i), ppm: 800 + 180 * Math.sin(i / 15),
    })),
    devices: [{
      group: "lighting", label: "Lamp", control: ["lamp", 15], status: "fresh",
      reading: { value: "On", unit: "", light: {
        on: true, percent: 45, dimmable: true, bounds: [2700, 5500], kelvin: 4000,
      } },
    }],
  },
};

async function check(browser) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "mirror-art-"));
  console.log(dir);
  const page = await browser.newPage({ timezoneId: "UTC", reducedMotion: "reduce" });
  const errors = [];
  page.on("pageerror", error => errors.push(error));
  await page.clock.setFixedTime(new Date(noon));
  function serve(route) {
    const file = new URL(route.request().url()).pathname;
    if (file === "/api/v1/dashboard") return route.fulfill({ json: data });
    if (file === "/api/v1/calendars") return route.fulfill({ json: [] });
    return route.fulfill({ path: "static" + (file === "/" ? "/index.html" : file) });
  }
  await page.route("**/*", serve);
  const snapshot = name => page.screenshot({ path: path.join(dir, name + ".png"), fullPage: true });
  const cards = page.locator(".pixel-cards");
  async function settle() {
    await page.evaluate(async () => {
      await document.fonts.ready;
      await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
    });
  }
  async function open(enabled) {
    data.pixel_art = enabled ? art : undefined;
    await page.goto("http://mirror.test/");
    await page.locator(".light-button").waitFor();
    if (enabled) await cards.waitFor({ state: "attached" });
    await settle();
    return page.evaluate(() => document.documentElement.scrollHeight);
  }
  async function geometry() {
    await settle();
    const boxes = await page.locator(".pixel-cards canvas:visible").evaluateAll(nodes =>
      nodes.map(node => node.getBoundingClientRect().toJSON()));
    if (!boxes.length) return;
    assert.equal(boxes.length, 2);
    const [left, right] = boxes;
    assert.equal(left.top, right.top);
    assert.equal(left.width, right.width);
    assert.equal(left.width * 11, left.height * 16);
    assert.equal(left.width % 64, 0);
    const agenda = await page.locator("#events").boundingBox();
    assert.ok(left.top > agenda.y + agenda.height);
    const slot = await page.locator("#pixel-art").boundingBox();
    const box = await cards.boundingBox();
    assert.ok(box.y + box.height <= slot.y + slot.height);
  }

  for (const [width, height] of [[1080,1920], [1080,2160], [768,1024], [1024,1366],
    [1920,1080], [390,844], [800,1280], [1280,720]]) {
    await page.setViewportSize({ width, height });
    const baseline = await open(false);
    const grid = await page.locator("#day-grid").boundingBox();
    const first = await page.locator("#day-grid .event-block").first().boundingBox();
    // Budapest noon plus 25 minutes, in the 07:00–22:00 window.
    assert.ok(grid.height > 0);
    assert.ok(Math.abs(first.y - grid.y - grid.height * 325 / 900) < 1);
    assert.ok(Math.abs(first.height - grid.height * 45 / 900) < 1);
    assert.equal(await cards.count(), 0);
    if (height === 1920) await snapshot("disabled");
    assert.equal(await open(true), baseline);
    await geometry();
    await snapshot(width + "x" + height);
    if (height === 1920) {
      await cards.screenshot({ path: path.join(dir, "cards.png") });
      await snapshot("daytime");
    }
    await page.locator(".light-button").click();
    await page.locator("#light-panel").waitFor();
    await geometry();
    if (height === 1920) await snapshot("lighting");
  }

  await page.setViewportSize({ width: 1080, height: 1920 });
  await page.clock.setFixedTime(new Date(later(450)));
  await open(true);
  await geometry();
  await snapshot("evening");
  // Use the production painters with exact frame times for repeatable close-ups.
  const markup = await cards.evaluate(pair => pair.outerHTML);
  await page.route("http://mirror.test/studio", route => route.fulfill({
    contentType: "text/html",
    body: '<!doctype html><link rel="stylesheet" href="/assets/style.css">' + markup,
  }));
  await page.goto("http://mirror.test/studio");
  await page.evaluate(async () => {
    const { paint } = await import("./assets/christmas.js");
    const pair = document.querySelector(".pixel-cards");
    pair.style.width = "780px";
    pair.style.top = "0";
    window.painters = [...pair.querySelectorAll("canvas")].map((canvas, i) =>
      paint(canvas, ["fireplace", "woods_cabin"][i]));
  });
  for (let frame = 0; frame < 48; frame++) {
    await page.evaluate(t => window.painters.forEach(draw => draw(t)), frame / 8);
    await cards.screenshot({ path: path.join(dir, "frame" + String(frame).padStart(2, "0") + ".png") });
    if (frame === 0) {
      for (const [i, name] of art.scenes.entries())
        await cards.locator("canvas").nth(i).screenshot({ path: path.join(dir, name + ".png") });
    }
  }
  // Cross two real period boundaries in the running dashboard. Keep the
  // operating system in UTC so a browser-local schedule fails these checks.
  const live = await browser.newPage({ timezoneId: "UTC", viewport: { width: 1080, height: 1920 } });
  live.on("pageerror", error => errors.push(error));
  await live.route("**/*", serve);
  await live.clock.install({ time: new Date(later(355)) });
  await live.goto("http://mirror.test/");
  const canvases = live.locator("#pixel-art canvas");
  await canvases.first().waitFor();
  const original = await canvases.first().elementHandle();
  const refreshed = live.waitForResponse(response => response.url().endsWith("/api/v1/calendars"));
  await live.clock.fastForward(31000);
  await refreshed;
  await live.clock.fastForward(5 * 60000);
  await live.locator('body[data-period="evening"]').waitFor();
  assert.ok(await original.evaluate(canvas => canvas.isConnected));
  await live.clock.fastForward(2 * 3600000);
  await live.locator('body[data-period="night"]').waitFor();
  await canvases.first().waitFor({ state: "detached" });
  await live.clock.fastForward(13 * 3600000);
  await live.locator('body[data-period="daytime"]').waitFor();
  await canvases.first().waitFor();
  assert.equal(await canvases.count(), 2);
  assert.deepEqual(errors, []);
}

chromium.launch({ executablePath: process.env.CHROMIUM_PATH }).then(async browser => {
  try { await check(browser); } finally { await browser.close(); }
}).catch(error => { console.error(error); process.exitCode = 1; });
