const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const read = (file) => fs.readFileSync(path.join(__dirname, "../../static", file), "utf8");
const js = read("assets/app.js");
const context = vm.createContext({});
vm.runInContext(js.replace(/init\(\);\s*$/, ""), context);

test("Budapest periods follow local time through both DST changes and midnight", () => {
  const periods = ["07:00", "09:00", "18:00", "20:00"].map((start) => ({ start }));
  for (const [instant, start] of [
    ["2026-03-28T05:59Z", "20:00"], ["2026-03-29T05:00Z", "07:00"],
    ["2026-03-29T07:00Z", "09:00"], ["2026-10-25T00:30Z", "20:00"],
    ["2026-10-25T01:30Z", "20:00"], ["2026-10-25T06:00Z", "07:00"],
    ["2026-10-25T17:00Z", "18:00"], ["2026-10-25T19:00Z", "20:00"],
  ]) {
    assert.equal(context.periodAt(periods, "Europe/Budapest", new Date(instant)).start, start);
  }
  periods[0].start = "08:00";
  assert.equal(context.periodAt(periods.reverse(), "Europe/Budapest", new Date("2026-10-25T06:00Z")).start, "20:00");
});

test("CO₂ bands change at exactly 1000 and 1500 ppm", () => {
  assert.deepEqual([999, 1000, 1499, 1500].map(context.co2Color),
    ["#70e5a0", "#ffda52", "#ffda52", "#ff6666"]);
});

test("all assets and API calls resolve under both Ingress and standalone roots", () => {
  const refs = [...read("index.html").matchAll(/(?:src|href)="([^"]+)"/g), ...js.matchAll(/fetch\("([^"]+)"/g)];
  const css = [...read("assets/style.css").matchAll(/url\(["']([^"']+)/g)];
  assert.ok(refs.length >= 5 && css.length >= 15);
  for (const base of ["https://example.test/", "https://example.test/api/hassio_ingress/abc/"]) {
    for (const [, ref] of refs) {
      const url = new URL(ref, base).href;
      assert.ok(url.startsWith(base + "assets/") || url.startsWith(base + "api/v1/"), url);
    }
    for (const [, ref] of css) {
      const url = new URL(ref, base + "assets/style.css").href;
      assert.ok(url.startsWith(base + "assets/"), url);
      assert.ok(read(url.slice(base.length)).length > 0);
    }
  }
});

function display() {
  function element() {
    return {
      dataset: {}, style: {}, children: [], classes: new Set(),
      get classList() { return { toggle: (key, on) => on ? this.classes.add(key) : this.classes.delete(key) }; },
      get childElementCount() { return this.children.length; },
      appendChild(child) { this.children.push(child); },
      append(...children) { this.children.push(...children); },
      replaceChildren(...children) { this.children = children; },
      getContext() { return { fillRect() {} }; },
    };
  }
  const nodes = Object.fromEntries([...read("index.html").matchAll(/id="([^"]+)"/g)].map(([, id]) => [id, element()]));
  const ctx = vm.createContext({
    document: { getElementById: id => nodes[id], createElement: element, body: element() },
    AbortController, setTimeout, clearTimeout,
  });
  vm.runInContext(js.replace(/init\(\);\s*$/, ""), ctx);
  return { ctx, nodes };
}

test("scheduled chart retains its area through loading, sparse history, outage and recovery", () => {
  const { ctx, nodes } = display();
  const home = {
    enabled: ["co2"], pending: [], readings: { co2: { value: "840", unit: "ppm" } },
    history_hours: 1, history: [], history_outcome: "loading",
  };
  const render = (...sections) => ctx.renderIndoor(home, new Set(sections));
  const note = nodes["history-message"];
  render("history");
  assert.equal(note.hidden, false);
  assert.ok(note.classes.has("waiting"));
  home.history_outcome = "empty";
  render("history");
  assert.equal(note.textContent, "Insufficient history");
  const end = Math.floor(Date.now() / 300000) * 300;
  home.history.push({ time: end - 600, ppm: 810 });
  home.history_outcome = "success";
  render("history");
  assert.equal(note.textContent, "Insufficient history");
  home.history_outcome = "failed";
  render("history");
  assert.equal(note.textContent, "History unavailable");
  assert.match(nodes.co2.children[0].textContent, /840 ppm/);
  home.history.push({ time: end - 300, ppm: 820 });
  home.history_status = "stale";
  render("history");
  assert.equal(nodes["co2-chart"].hidden, false);
  assert.match(nodes["history-caption"].textContent, /stale/);
  render("climate");
  assert.equal(nodes["co2-chart"].hidden, true);
  assert.equal(nodes.co2.hidden, false);
  home.history_status = "fresh";
  render("history");
  assert.equal(nodes["co2-chart"].hidden, false);
  assert.equal(note.hidden, true);
  home.history_hours = 0;
  render("history");
  assert.equal(nodes.indoor.hidden, true);
});

test("cold start, HTTP error, empty results, partial failure, disconnection and recovery", async () => {
  const { ctx, nodes } = display();
  const d = {
    periods: [{ name: "test", start: "00:00", sections: ["weather", "calendar", "transit", "news"] }],
    enabled: ["calendar", "transit", "forecast", "aqi"], pending: ["calendar", "transit", "forecast", "aqi"],
    providers: { calendar: "unavailable", transit: "unavailable", news: "unavailable", forecast: "unavailable", aqi: "unavailable" },
    calendar: { events: [] }, transit: { departures: [] }, news: { items: [] },
    weather: { temperature_c: 0, condition_code: 0, pressure_hpa: 0, european_aqi: -1 },
  };
  const poll = async (ok) => {
    ctx.fetch = async url => ({ ok, status: ok ? 200 : 503,
      json: async () => url.endsWith("dashboard") ? structuredClone(d) : [] });
    await ctx.fetchDashboard();
  };
  await poll(false);
  assert.equal(nodes.connection.textContent, "Offline");
  await poll(true);
  assert.equal(nodes.news.hidden, true);
  assert.equal(nodes.temperature.hidden, true);
  assert.equal(nodes["transit-message"].textContent, "Waiting for data");
  assert.ok(nodes.events.children[0].classes.has("waiting"));
  await poll(false);
  assert.equal(nodes["transit-message"].textContent, "Unavailable");
  d.pending = [];
  d.providers.calendar = d.providers.forecast = "fresh";
  d.weather.temperature_c = 12;
  await poll(true);
  assert.match(nodes.events.children[0].textContent, /No events/);
  assert.equal(nodes["transit-message"].textContent, "Unavailable");
  assert.equal(nodes["wx-temp"].textContent, "12.0");
  assert.equal(nodes["wx-aqi"].textContent, "AQI · Unavailable");
  await poll(false);
  assert.match(nodes["wx-condition"].textContent, /stale/);
  d.providers.transit = "fresh";
  await poll(true);
  assert.equal(nodes.connection.textContent, "");
  assert.equal(nodes["transit-message"].textContent, "No upcoming departures");
  assert.doesNotMatch(nodes["wx-condition"].textContent, /stale/);
});

test("individual HA sensors finish independently and an unconfigured room stays hidden", () => {
  const { ctx, nodes } = display();
  const home = {
    enabled: ["living_temperature", "living_humidity", "power"],
    pending: ["living_humidity", "power"],
    readings: { living_temperature: { value: "21", unit: "°C", status: "fresh" } },
    history_hours: 24,
  };
  const render = () => ctx.renderIndoor(home, new Set(["climate", "history", "energy"]));
  render();
  assert.equal(nodes.rooms.childElementCount, 1);
  assert.equal(nodes.rooms.children[0].children[1].textContent, "21.0°C");
  assert.ok(nodes.rooms.children[0].children[2].classes.has("waiting"));
  assert.equal(nodes.air.hidden, true);
  assert.equal(nodes.energy.hidden, false);
  assert.ok(nodes.energy.children[0].classes.has("waiting"));
  home.pending = [];
  home.readings.power = { value: "0", unit: "W", status: "fresh" };
  home.readings.living_temperature.status = "stale";
  render();
  assert.match(nodes.rooms.children[0].children[1].textContent, /21.0°C · stale/);
  assert.match(nodes.rooms.children[0].children[2].textContent, /Unavailable/);
  assert.equal(nodes.energy.children[0].textContent, "Power 0 W");
  assert.equal(nodes.energy.children[2].hidden, true);
});

test("device rows respect periods, preserve text and isolate missing readings", () => {
  const node = () => ({
    children: [], append(child) { this.children.push(child); },
    replaceChildren() { this.children = []; },
  });
  const panel = node();
  context.document = { createElement: node, getElementById: () => panel };
  const devices = [
    { group: "lighting", label: "<Lamp>", reading: { value: "On · 50%", unit: "" }, status: "fresh" },
    { group: "lighting", label: "Desk", status: "unavailable", reading: null },
    { group: "indoor", label: "Air", reading: { value: "21.567", unit: "°C" }, status: "stale" },
  ];
  assert.equal(context.renderDevices(devices, new Set(["lighting"])), true);
  assert.equal(panel.children.length, 1);
  assert.deepEqual(panel.children[0].children.map(n => n.textContent), ["Lights", "<Lamp> On · 50%", "Desk Unavailable"]);
  devices[1].pending = true;
  context.renderDevices(devices, new Set(["lighting"]));
  assert.equal(panel.children[0].children[2].textContent, "Desk Waiting for data");
  const offline = structuredClone(devices);
  context.disconnected({providers:{}, calendar:{}, transit:{}, news:{}, home_assistant:{devices:offline, readings:{}}});
  context.renderDevices(offline, new Set(["lighting"]));
  assert.equal(panel.children[0].children[1].textContent, "<Lamp> On · 50% · stale");
  assert.equal(panel.children[0].children[2].textContent, "Desk Unavailable");
  context.renderDevices(devices, new Set(["lighting"]));
  assert.equal(panel.children[0].children[1].textContent, "<Lamp> On · 50%");
  context.renderDevices(devices, new Set(["indoor"]));
  assert.equal(panel.children[0].children[1].textContent, "Air 21.6°C · stale");
  assert.equal(context.renderDevices([], new Set(["indoor"])), false);
  assert.equal(panel.children.length, 0);
});
