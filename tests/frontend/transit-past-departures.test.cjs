const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function element(tag) {
  return { tag, children: [], attributes: {},
    appendChild(child) { this.children.push(child); },
    replaceChildren() { this.children.length = 0; },
    setAttribute(key, value) { this.attributes[key] = value; } };
}

function texts(node) {
  const out = [];
  (function walk(n) {
    if (n.textContent != null) out.push(n.textContent);
    for (const child of n.children ?? []) walk(child);
  })(node);
  return out;
}

function frontend() {
  const hero = element('div');
  const secondary = element('div');
  const context = vm.createContext({
    URL,
    localStorage: { getItem: () => null },
    document: {
      createElement: element,
      getElementById: (id) =>
        id === 'transit-hero' ? hero : id === 'transit-secondary' ? secondary : null,
    },
  });
  const source = fs.readFileSync(path.join(__dirname, '../../static/assets/app.js'), 'utf8');
  vm.runInContext(source.replace(/init\(\);\s*$/, ''), context);
  return {
    hero,
    secondary,
    run: (code) => vm.runInContext(code, context),
  };
}

const NOW = 1_760_000_000_000; // fixed instant: 2025-10-08T16:13:20Z

test('past departures are dropped while the future one renders as hero', () => {
  const { run, hero, secondary } = frontend();
  run(`Date.now = () => ${NOW};`);
  run(`state.dashboard = { transit: { departures: [
    { route: '980', destination: 'Past stop', mode: 'tram',
      scheduled_time: new Date(${NOW} - 3_600_000).toISOString() },
    { route: 'M3', destination: 'Future stop', mode: 'metro',
      scheduled_time: new Date(${NOW} + 1_200_000).toISOString() }
  ]}}`);
  run('renderTransit(state.dashboard.transit)');

  assert.ok(!texts(hero).includes('Past stop'), 'past departure must not be in hero');
  assert.ok(!texts(secondary).includes('Past stop'), 'past departure must not be in secondary');
  assert.ok(texts(hero).includes('Future stop'), 'future departure must be the hero');
  assert.ok(!texts(secondary).includes('Future stop'), 'future departure must not be in secondary');

  const minutes = hero.children
    .flatMap((c) => c.children)
    .find((c) => c.className === 'minutes');
  assert.ok(minutes, 'hero must show a minutes element');
  assert.equal(minutes.textContent, '20');
});

test('a past predicted_time also drops the entry even with a future scheduled_time', () => {
  const { run, hero, secondary } = frontend();
  run(`Date.now = () => ${NOW};`);
  run(`state.dashboard = { transit: { departures: [
    { route: '980', destination: 'Left early', mode: 'bus',
      scheduled_time: new Date(${NOW} + 3_600_000).toISOString(),
      predicted_time: new Date(${NOW} - 60_000).toISOString() }
  ]}}`);
  run('renderTransit(state.dashboard.transit)');

  assert.equal(hero.children.length, 0);
  assert.equal(secondary.children.length, 0);
});

test('all-past departures leave both hosts empty', () => {
  const { run, hero, secondary } = frontend();
  run(`Date.now = () => ${NOW};`);
  run(`state.dashboard = { transit: { departures: [
    { route: '980', destination: 'Old stop', mode: 'tram',
      scheduled_time: new Date(${NOW} - 60_000).toISOString() },
    { route: 'M3', destination: 'Older stop', mode: 'metro',
      scheduled_time: new Date(${NOW} - 7_200_000).toISOString() }
  ]}}`);
  run('renderTransit(state.dashboard.transit)');

  assert.equal(hero.children.length, 0);
  assert.equal(secondary.children.length, 0);
});
