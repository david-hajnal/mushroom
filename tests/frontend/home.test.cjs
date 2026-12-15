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
