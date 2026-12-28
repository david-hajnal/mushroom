const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

// Minimal structural HTML reader: enough to verify element nesting,
// classes, and IDs in static/index.html without a DOM dependency.
const VOID_ELEMENTS = new Set([
  'area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input',
  'link', 'meta', 'source', 'track', 'wbr',
]);

function parseElements(source) {
  const elements = [];
  const stack = [];
  const tagRe = /<(\/?)([a-zA-Z][a-zA-Z0-9-]*)((?:\s+[^<>]*?)?)\s*(\/?)>/g;
  let match;
  while ((match = tagRe.exec(source)) !== null) {
    const [, closing, rawName, rawAttrs, selfClosing] = match;
    const name = rawName.toLowerCase();
    if (closing) {
      // Pop back to the matching open tag (tolerant of stray closes).
      for (let i = stack.length - 1; i >= 0; i--) {
        if (stack[i].name === name) {
          stack.length = i;
          break;
        }
      }
      continue;
    }
    const attrs = {};
    const attrRe = /([a-zA-Z_:][a-zA-Z0-9_.:-]*)(?:\s*=\s*("([^"]*)"|'([^']*)'|[^\s>]+))?/g;
    let attr;
    while ((attr = attrRe.exec(rawAttrs)) !== null) {
      attrs[attr[1].toLowerCase()] = attr[3] ?? attr[4] ?? (attr[2] != null ? attr[2].trim() : '');
    }
    const element = { name, attrs, parent: stack[stack.length - 1] ?? null, children: [] };
    if (element.parent) element.parent.children.push(element);
    elements.push(element);
    if (!VOID_ELEMENTS.has(name) && !selfClosing) stack.push(element);
  }
  return elements;
}

const html = fs.readFileSync(path.join(__dirname, '../../static/index.html'), 'utf8');
const elements = parseElements(html);

function byClass(cls) {
  return elements.filter((el) => (el.attrs.class ?? '').split(/\s+/).includes(cls));
}

function byId(id) {
  return elements.filter((el) => el.attrs.id === id);
}

function isDescendant(el, ancestor) {
  let parent = el.parent;
  while (parent) {
    if (parent === ancestor) return true;
    parent = parent.parent;
  }
  return false;
}

const calendarSection = byClass('calendar')[0];
assert.ok(calendarSection, 'static/index.html has a <section class="calendar">');

test('calendar section keeps aria-label and the visibility controls', () => {
  assert.equal(calendarSection.attrs['aria-label'], 'Calendar');
  for (const id of ['calendar-menu', 'calendar-panel', 'calendar-options', 'calendar-save-status']) {
    const el = byId(id)[0];
    assert.ok(el, `static/index.html keeps the ${id} control`);
  }
  const panel = byId('calendar-panel')[0];
  assert.ok(isDescendant(byId('calendar-options')[0], panel), 'calendar-options lives in the calendar panel');
  assert.ok(isDescendant(byId('calendar-save-status')[0], panel), 'calendar-save-status lives in the calendar panel');
});

test('calendar section provides the day-grid containers with stable IDs and classes', () => {
  // Classes match what renderDayGrid builds: day-header, allday-row,
  // day-grid (host for hour lines and event blocks), now-line.
  for (const cls of ['day-header', 'allday-row', 'day-grid', 'now-line']) {
    const el = byClass(cls)[0];
    assert.ok(el, `calendar section has a .${cls} container`);
    assert.equal(el.attrs.id, cls, `.${cls} container has the stable id "${cls}"`);
    assert.ok(isDescendant(el, calendarSection), `.${cls} container is inside the calendar section`);
  }
});

test('now indicator is hosted by the time-grid container', () => {
  const grid = byClass('day-grid')[0];
  const nowLine = byClass('now-line')[0];
  assert.ok(isDescendant(nowLine, grid), 'now-line lives inside the day-grid time container');
});

test('old .ruler-track / .events card hosts are no longer the primary calendar host', () => {
  // The horizontal ruler structure is gone entirely.
  for (const cls of ['timeline', 'ruler-labels', 'ruler-track', 'ruler-now']) {
    assert.equal(byClass(cls).length, 0, `no .${cls} element remains in static/index.html`);
  }
  for (const id of ['timeline', 'ruler-labels', 'ruler-track', 'ruler-now']) {
    assert.equal(byId(id).length, 0, `no #${id} element remains in static/index.html`);
  }
  // The calendar section's primary structure is the day grid: every
  // required container is a direct structural child of the section's
  // content, not a leftover card/ruler host.
  for (const cls of ['day-header', 'allday-row', 'day-grid']) {
    const el = byClass(cls)[0];
    assert.ok(isDescendant(el, calendarSection), `.${cls} is part of the calendar section structure`);
  }
});
