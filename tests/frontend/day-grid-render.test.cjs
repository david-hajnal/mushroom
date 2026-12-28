const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function element(tag) {
  return {
    tag,
    children: [],
    attributes: {},
    classList: { toggle() {} },
    style: {},
    appendChild(child) { this.children.push(child); return child; },
    setAttribute(key, value) { this.attributes[key] = value; },
    replaceChildren() { this.children.length = 0; },
  };
}

function frontend() {
  const hosts = { events: element('div') };
  const context = vm.createContext({
    URL,
    Date: class extends Date {
      constructor(...args) { super(...(args.length ? args : [Date.parse('2026-11-21T10:00:00Z')])); }
      static now() { return Date.parse('2026-11-21T10:00:00Z'); }
    },
    localStorage: { getItem: () => null },
    document: {
      createElement: (tag) => element(tag),
      getElementById: (id) => hosts[id] ?? null,
    },
  });
  const source = fs.readFileSync(path.join(__dirname, '../../static/assets/app.js'), 'utf8');
  vm.runInContext(source.replace(/init\(\);\s*$/, ''), context);
  return {
    // Round-trip non-undefined results through JSON so values created in the
    // vm context carry the outer realm's prototypes (deepStrictEqual-safe).
    run: (code) => {
      const result = vm.runInContext(code, context);
      return result === undefined ? undefined : JSON.parse(JSON.stringify(result));
    },
    hosts,
  };
}

// Collect every descendant (and self) node carrying the given class.
function byClass(node, cls) {
  const out = [];
  if (node.className === cls) out.push(node);
  for (const child of node.children ?? []) out.push(...byClass(child, cls));
  return out;
}

const EVENTS = [
  { id: 'cal:standup', title: 'Standup', start: '2026-11-21T08:00:00Z', end: '2026-11-21T08:30:00Z' },
  { id: 'cal:holiday', title: 'Holiday', all_day: true, start: '2026-11-21T00:00:00Z', end: '2026-11-22T00:00:00Z' },
  { id: 'cal:lunch', title: 'Lunch', start: '2026-11-21T12:00:00Z', end: '2026-11-21T13:00:00Z' },
  { id: 'cal:conf', title: 'Conference', all_day: true, start: '2026-11-21T00:00:00Z', end: '2026-11-23T00:00:00Z' },
];

test('renderDayGrid renders one full-width all-day bar per all-day event', () => {
  const { run, hosts } = frontend();
  run(`state.dashboard = {calendar: {events: ${JSON.stringify(EVENTS)}}}`);
  run('renderDayGrid(visibleCalendarSection(state.dashboard.calendar))');

  const bars = byClass(hosts.events, 'allday-bar');
  assert.equal(bars.length, 2);
  assert.deepEqual(bars.map((bar) => bar.children.find((c) => c.className === 'title').textContent),
    ['Holiday', 'Conference']);
  // Bars live in the all-day row, above the time grid.
  const row = byClass(hosts.events, 'allday-row');
  assert.equal(row.length, 1);
  assert.equal(row[0].children.length, 2);
});

test('renderDayGrid renders one positioned block per timed event matching eventGridGeometry', () => {
  const { run, hosts } = frontend();
  run(`state.dashboard = {calendar: {events: ${JSON.stringify(EVENTS)}}}`);
  run('renderDayGrid(visibleCalendarSection(state.dashboard.calendar))');

  const blocks = byClass(hosts.events, 'event-block');
  assert.equal(blocks.length, 2);
  assert.deepEqual(blocks.map((b) => b.children.find((c) => c.className === 'title').textContent),
    ['Standup', 'Lunch']);

  for (const [i, block] of blocks.entries()) {
    const expected = run(`eventGridGeometry(classifyCalendarEvents(state.dashboard.calendar.events).timed[${i}], dayWindow(state.tz, new Date()))`);
    assert.equal(block.style.top, `${expected.topPct}%`);
    assert.equal(block.style.height, `${expected.heightPct}%`);
    // Each block shows a start–end time range.
    const range = block.children.find((c) => c.className === 'time-range').textContent;
    assert.match(range, /^\d{2}:\d{2}–\d{2}:\d{2}$/);
  }
});

test('renderDayGrid renders one hour line per hour of the day window', () => {
  const { run, hosts } = frontend();
  run(`state.dashboard = {calendar: {events: ${JSON.stringify(EVENTS)}}}`);
  run('renderDayGrid(visibleCalendarSection(state.dashboard.calendar))');

  const lines = byClass(hosts.events, 'hour-line');
  assert.equal(lines.length, 16); // 07:00 through 22:00 inclusive
  const expected = run('hourGridLines(dayWindow(state.tz, new Date()))');
  assert.deepEqual(
    lines.map((line) => line.children.find((c) => c.className === 'hour-label').textContent),
    expected.map((l) => l.label),
  );
  for (const [i, line] of lines.entries()) {
    assert.equal(line.style.top, `${expected[i].topPct}%`);
  }
});

test('renderDayGrid renders a now-indicator line positioned within the window', () => {
  const { run, hosts } = frontend();
  run(`state.dashboard = {calendar: {events: ${JSON.stringify(EVENTS)}}}`);
  run('renderDayGrid(visibleCalendarSection(state.dashboard.calendar))');

  const nowLines = byClass(hosts.events, 'now-line');
  assert.equal(nowLines.length, 1);
  const match = nowLines[0].style.top.match(/^(\d+(?:\.\d+)?)%$/);
  assert.ok(match, `now-line style.top is a percentage: ${nowLines[0].style.top}`);
  const top = Number(match[1]);
  assert.ok(top >= 0 && top <= 100, `now-line top within window: ${top}`);
});

test('renderCalendar renders the day grid, keeps filtering, and shows the empty state', () => {
  const { run, hosts } = frontend();
  run(`state.dashboard = {pending: [], providers: {calendar: "fresh"}, calendar: {events: ${JSON.stringify(EVENTS)}}}`);
  run('renderCalendar()');
  assert.equal(byClass(hosts.events, 'day-grid').length, 1);
  assert.equal(byClass(hosts.events, 'allday-bar').length, 2);
  assert.equal(byClass(hosts.events, 'calendar-empty').length, 0);

  for (const id of ['day-header', 'allday-row', 'day-grid', 'now-line']) {
    assert.equal(byClass(hosts.events, id)[0].id, id);
  }

  // Hidden calendars are filtered out of the grid.
  run(`hiddenCalendars = new Set(['cal'])`);
  run('renderCalendar()');
  assert.equal(byClass(hosts.events, 'allday-bar').length, 0);
  assert.equal(byClass(hosts.events, 'event-block').length, 0);
  assert.equal(byClass(hosts.events, 'calendar-empty').length, 1);
  assert.equal(
    byClass(hosts.events, 'calendar-empty')[0].textContent,
    'No events in visible calendars.',
  );
});

test('later dates remain visible below the grid', () => {
  const { run, hosts } = frontend();
  run(`renderDayGrid({events: [{title: 'Tomorrow', start: '2026-11-22T09:00:00Z', end: '2026-11-22T10:00:00Z'}]})`);
  assert.equal(byClass(hosts.events, 'event-block').length, 0);
  assert.equal(byClass(hosts.events, 'agenda-entry').length, 1);
  assert.match(byClass(hosts.events, 'agenda-date')[0].textContent, /22/);
});

test('simultaneous events share the grid without covering each other', () => {
  const { run, hosts } = frontend();
  run(`renderDayGrid({events: ${JSON.stringify([EVENTS[0], EVENTS[0], EVENTS[2]])}})`);
  const blocks = byClass(hosts.events, 'event-block');
  assert.deepEqual(blocks.map(b => b.style.left), ['0%', '50%', undefined]);
  assert.deepEqual(blocks.map(b => b.style.width), ['50%', '50%', undefined]);
});
