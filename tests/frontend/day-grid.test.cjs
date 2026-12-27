const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function frontend() {
  const context = vm.createContext({
    URL,
    localStorage: { getItem: () => null },
  });
  const source = fs.readFileSync(path.join(__dirname, '../../static/assets/app.js'), 'utf8');
  vm.runInContext(source.replace(/init\(\);\s*$/, ''), context);
  return (code) => JSON.parse(JSON.stringify(vm.runInContext(code, context)));
}

test('classifyCalendarEvents splits on all_day preserving input order', () => {
  const run = frontend();
  run(`state.dashboard = {calendar: {events: [
    {id: 'a', title: 'Morning', all_day: false, start: '2026-11-21T08:00:00Z', end: '2026-11-21T09:00:00Z'},
    {id: 'b', title: 'Holiday', all_day: true, start: '2026-11-21T00:00:00Z', end: '2026-11-22T00:00:00Z'},
    {id: 'c', title: 'Lunch', start: '2026-11-21T12:00:00Z', end: '2026-11-21T13:00:00Z'},
    {id: 'd', title: 'Conference', all_day: true, start: '2026-11-21T00:00:00Z', end: '2026-11-23T00:00:00Z'},
    {id: 'e', title: 'Dinner', all_day: false, start: '2026-11-21T18:00:00Z', end: '2026-11-21T19:30:00Z'}
  ]}}`);
  const { allDay, timed } = run('classifyCalendarEvents(state.dashboard.calendar.events)');
  assert.deepEqual(allDay.map((ev) => ev.id), ['b', 'd']);
  assert.deepEqual(timed.map((ev) => ev.id), ['a', 'c', 'e']);
  // Events without an explicit all_day flag are timed.
  assert.equal(timed[1].id, 'c');
});

test('classifyCalendarEvents tolerates missing input', () => {
  const run = frontend();
  assert.deepEqual(run('classifyCalendarEvents(null)'), { allDay: [], timed: [] });
  assert.deepEqual(run('classifyCalendarEvents([])'), { allDay: [], timed: [] });
});

test('eventGridGeometry clamps to the day window', () => {
  const run = frontend();
  const window = run(`window = dayWindow(state.tz, new Date("2026-11-21T12:00:00Z"))`);
  assert.equal(window.end - window.start, 15 * 3_600_000); // 07:00-22:00 wall clock

  // Event fully inside the window.
  const inside = run(`eventGridGeometry({
    start: new Date(window.start + 1 * 3600_000).toISOString(),
    end: new Date(window.start + 2 * 3600_000).toISOString()
  }, window)`);
  assert.equal(inside.topPct, (1 / 15) * 100);
  assert.equal(inside.heightPct, (1 / 15) * 100);

  // Event starting before the window start pins to the top.
  const early = run(`eventGridGeometry({
    start: new Date(window.start - 2 * 3600_000).toISOString(),
    end: new Date(window.start + 1 * 3600_000).toISOString()
  }, window)`);
  assert.equal(early.topPct, 0);
  assert.equal(early.heightPct, (1 / 15) * 100);

  // Event ending after the window end pins to the bottom.
  const late = run(`eventGridGeometry({
    start: new Date(window.end - 1 * 3600_000).toISOString(),
    end: new Date(window.end + 3 * 3600_000).toISOString()
  }, window)`);
  assert.equal(late.topPct, (14 / 15) * 100);
  assert.equal(late.heightPct, 100 - (14 / 15) * 100);

  // Event spanning the whole window fills it.
  const whole = run(`eventGridGeometry({
    start: new Date(window.start - 3600_000).toISOString(),
    end: new Date(window.end + 3600_000).toISOString()
  }, window)`);
  assert.equal(whole.topPct, 0);
  assert.equal(whole.heightPct, 100);

  // Degenerate events collapse to zero height instead of going negative.
  const zero = run(`eventGridGeometry({
    start: new Date(window.start + 3600_000).toISOString(),
    end: new Date(window.start + 3600_000).toISOString()
  }, window)`);
  assert.equal(zero.heightPct, 0);
  const invalid = run(`eventGridGeometry({start: 'not-a-date', end: 'also-not'}, window)`);
  assert.deepEqual(invalid, { topPct: 0, heightPct: 0 });
});

test('hourGridLines covers every hour of the day window in order', () => {
  const run = frontend();
  run(`window = dayWindow(state.tz, new Date("2026-11-21T12:00:00Z"))`);
  const lines = run('hourGridLines(window)');
  assert.equal(lines.length, 16); // 07:00 through 22:00 inclusive
  assert.deepEqual(lines.map((l) => l.hour), [7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22]);
  assert.deepEqual(lines.map((l) => l.label), [
    '07:00', '08:00', '09:00', '10:00', '11:00', '12:00',
    '13:00', '14:00', '15:00', '16:00', '17:00', '18:00',
    '19:00', '20:00', '21:00', '22:00',
  ]);
  for (const line of lines) {
    assert.ok(line.topPct >= 0 && line.topPct <= 100, `topPct out of range: ${line.topPct}`);
    assert.ok(line.label.length > 0);
  }
  // Ascending positions, anchored at the window edges.
  assert.equal(lines[0].topPct, 0);
  assert.equal(lines[lines.length - 1].topPct, 100);
  for (let i = 1; i < lines.length; i++) {
    assert.ok(lines[i].topPct > lines[i - 1].topPct);
  }
});
