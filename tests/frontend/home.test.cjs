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

function lights() {
  const { ctx, nodes } = display();
  const panel = nodes["light-panel"];
  const element = ctx.document.createElement;
  ctx.document.createElement = tag => {
    const node = element();
    node.tag = tag;
    node.setAttribute = (k, v) => { node[k] = v; };
    node.focus = () => { ctx.document.activeElement = node; };
    node.append = (...children) => {
      for (const child of children) child.parentElement = node;
      node.children.push(...children);
    };
    return node;
  };
  panel.contains = () => true;
  let timer;
  ctx.setTimeout = (fn, delay) => { timer = { fn, delay }; };
  ctx.clearTimeout = () => { timer = null; };
  const requests = [];
  ctx.AbortSignal = AbortSignal;
  ctx.fetch = (url, opts) => new Promise(resolve => requests.push({ url, opts, resolve }));
  ctx.fetchDashboard = async () => {};
  const device = (key, on) => ({
    group: "lighting", label: key, control: [key, 15], status: "fresh",
    reading: { value: on ? "On" : "Off", unit: "", light: {
      on, percent: 45, dimmable: true, bounds: [2700, 5500], kelvin: 4000,
    } },
  });
  const devices = [device("one", true), device("two", false)];
  const render = () => ctx.renderDevices(devices, new Set(["lighting"]));
  const buttons = () => nodes.devices.children[0].children.slice(1);
  render();
  return { ctx, devices, render, panel, buttons, requests, timer: () => timer };
}

test("passive lights stay text-only and stale lights cannot open", () => {
  const { devices, render, buttons } = lights();
  delete devices[0].control;
  devices[1].status = "stale";
  render();
  assert.deepEqual(buttons().map(b => b.tag), ["span", "span"]);
});

test("one inline switch, keyboard dismissal, focus return and inactivity", () => {
  const { ctx, panel, buttons, timer, requests } = lights();
  buttons()[0].onclick();
  assert.equal(ctx.document.activeElement.role, "switch");
  assert.equal(panel.children[1]["aria-checked"], "true");
  buttons()[1].onclick();
  assert.equal(panel.children[0].textContent, "two");
  assert.equal(panel.children[4].children[1].disabled, true);
  panel.onkeydown({ key: "Escape" });
  assert.equal(panel.hidden, true);
  assert.equal(ctx.document.activeElement, buttons()[1]);
  buttons()[0].onclick();
  assert.equal(timer().delay, 15000);
  timer().fn();
  assert.equal(panel.hidden, true);
  assert.equal(requests.length, 0);
});

test("capabilities and device bounds determine available ranges", () => {
  const { devices, render, buttons, panel } = lights();
  buttons()[0].onclick();
  const temp = panel.children[5].children[1];
  assert.deepEqual([temp.min, temp.max], [2700, 5500]);
  Object.assign(devices[0].reading.light, { bounds: null, dimmable: false });
  render();
  assert.ok(panel.children[4].hidden && panel.children[5].hidden);
});

test("dragging survives a poll, commits once and rolls back after failure", async () => {
  const { devices, render, buttons, panel, requests } = lights();
  buttons()[0].onclick();
  const [label, input] = panel.children[4].children;
  for (let value = 46; value <= 70; value++) {
    input.value = value;
    input.oninput();
  }
  devices[0].reading.light.percent = 50;
  render();
  assert.equal(input.value, 70);
  assert.equal(label.textContent, "Brightness 70%");
  assert.equal(requests.length, 0);
  input.onchange();
  assert.equal(requests.length, 1);
  assert.deepEqual(JSON.parse(requests[0].opts.body), { brightness_pct: 70 });
  assert.equal(panel.children[1].disabled, true);
  assert.match(panel.children[3].textContent, /Applying/);
  requests[0].resolve({ ok: false });
  await new Promise(setImmediate);
  assert.equal(input.value, 50);
  assert.match(panel.children[3].textContent, /Not confirmed/);
});

test("a late response cannot overwrite a different light's command", async () => {
  const { buttons, panel, requests } = lights();
  buttons()[0].onclick();
  const first = panel.children[1].onclick();
  buttons()[1].onclick();
  const second = panel.children[1].onclick();
  assert.deepEqual(requests.map(r => JSON.parse(r.opts.body)), [{ on: false }, { on: true }]);
  requests[1].resolve({ ok: true });
  await second;
  requests[0].resolve({ ok: false });
  await first;
  assert.equal(panel.children[0].textContent, "two");
  assert.equal(panel.children[3].textContent, "");
});

test("rapid keyboard changes queue only the last Kelvin target", async () => {
  const { buttons, panel, requests, timer } = lights();
  buttons()[0].onclick();
  const temp = panel.children[5].children[1];
  for (const value of [3200, 3300, 3400]) {
    panel.onkeydown({ key: "ArrowRight" });
    temp.value = value;
    temp.oninput();
    temp.onchange();
  }
  assert.equal(requests.length, 1);
  requests[0].resolve({ ok: true });
  await new Promise(setImmediate);
  if (timer().delay <= 250) timer().fn();
  await new Promise(setImmediate);
  assert.deepEqual(requests.map(r => JSON.parse(r.opts.body)), [
    { color_temp_kelvin: 3200 }, { color_temp_kelvin: 3400 },
  ]);
  requests[1].resolve({ ok: true });
  await new Promise(setImmediate);
  assert.equal(panel.children[3].textContent, "");
});

test("an older poll completing after command readback cannot restore stale data", async () => {
  const { ctx, nodes } = display();
  ctx.renderAll = ctx.renderClock = () => {};
  const requests = [];
  ctx.fetch = url => url.endsWith("calendars")
    ? Promise.resolve({ ok: false })
    : new Promise(resolve => requests.push(resolve));
  const result = percent => ({ ok: true, json: async () => ({
    enabled: [], pending: [], providers: {}, home_assistant: {
      devices: [{ reading: { light: { percent } } }],
    },
  }) });
  const slow = ctx.fetchDashboard();
  const readback = ctx.fetchDashboard();
  requests[1](result(80));
  await readback;
  requests[0](result(20));
  await slow;
  assert.equal(vm.runInContext("state.dashboard.home_assistant.devices[0].reading.light.percent", ctx), 80);
  assert.equal(nodes.connection.textContent, "");
});
