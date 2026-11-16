const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

function element(tag) {
  return { tag, children: [], attributes: {}, appendChild(child) { this.children.push(child); },
    setAttribute(key, value) { this.attributes[key] = value; } };
}
function frontend() {
  const context = vm.createContext({ URL, localStorage: { getItem: () => null },
    document: { createElement: element } });
  vm.runInContext(fs.readFileSync('static/assets/app.js', 'utf8').replace(/init\(\);\s*$/, ''), context);
  return code => vm.runInContext(code, context);
}
test('all modes have labels and icons in both badge sizes', () => {
  const run = frontend();
  for (const mode of ['tram', 'bus', 'trolleybus', 'metro', 'hev', 'night', 'unknown']) {
    for (const compact of [false, true]) {
      const badge = run(`departureBadge({mode: '${mode}', route: '980'}, ${compact})`);
      assert.ok(badge.className.includes(`mode-${mode}`));
      assert.ok(badge.attributes['aria-label'].endsWith(', route 980'));
      assert.equal(badge.children[0].attributes['aria-hidden'], 'true');
      assert.equal(badge.children[1].textContent, '980');
    }
  }
});
test('legacy and unexpected modes render neutrally without route-number guessing', () => {
  const run = frontend();
  for (const mode of ['undefined', 'null', '"future"', '"__proto__"']) {
    const badge = run(`departureBadge({mode: ${mode}, route: 'M3'})`);
    assert.ok(badge.className.includes('mode-unknown'));
    assert.equal(badge.attributes['aria-label'], 'Unknown mode, route M3');
  }
});
