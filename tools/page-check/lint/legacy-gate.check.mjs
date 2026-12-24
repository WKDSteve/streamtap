// The gate of legacy-gate.mjs: what it lets through and what it does not, and that the pinned scanner still finds a
// known pattern (a scan that finds nothing anywhere would pass as well).

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { baselineProblems, compare, findings, scan } from './legacy-gate.mjs';

const read = (path) => JSON.parse(readFileSync(new URL(path, import.meta.url), 'utf8'));
const kept = { rule: 'g/r', file: 'src/a.js', line: 'x();', reason: 'keepWhen' };
const report = (lines, more) =>
  JSON.stringify({
    totalFindings: lines.length,
    guides: [
      { guideId: 'g', rules: [{ ruleId: 'g/r', findings: lines.map((lineContent, i) => ({ file: 'a.js', line: i + 1, lineContent })) }] },
    ],
    activeRuleCount: 35,
    ...more,
  });

test('only a finding that is not kept is new', () => {
  const found = (...lines) => findings(report(lines), 'src');
  assert.deepEqual(compare(found(), []), { fresh: [], gone: [] });
  assert.deepEqual(compare(found('  x();'), [kept]), { fresh: [], gone: [] });
  // one finding replaced by another: the same count, still new
  assert.deepEqual(compare(found('y();'), [kept]), { fresh: [{ rule: 'g/r', file: 'src/a.js', line: 'y();' }], gone: [kept] });
  // the kept line a second time
  assert.equal(compare(found('x();', 'x();'), [kept]).fresh.length, 1);
  assert.deepEqual(compare(found(), [kept]), { fresh: [], gone: [kept] });
});

test('a report that proves nothing is a failure', () => {
  for (const text of ['', '{}', 'null', report([], { activeRuleCount: 0 }), report([], { scannedFileCount: 0 }), report([], { totalFindings: 1 })])
    assert.throws(() => findings(text, 'src'), /^Error: src: /, text);
});

test('a baseline for another scanner, without folders or without reasons is a failure', () => {
  const good = { scanner: '1', scan: ['src'], kept: [kept] };
  assert.deepEqual(baselineProblems(good, '1'), []);
  for (const bad of [{ scanner: '2' }, { scan: [] }, { kept: undefined }, { kept: [{ ...kept, reason: '' }] }])
    assert.equal(baselineProblems({ ...good, ...bad }, '1').length, 1, JSON.stringify(bad));
});

test('the gate runs behind a link too, instead of passing without a word', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'legacy-gate-link-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  symlinkSync(fileURLToPath(new URL('..', import.meta.url)), join(dir, 'link'), 'junction');
  const run = spawnSync(process.execPath, [join(dir, 'link', 'lint', 'legacy-gate.mjs')], { encoding: 'utf8' });
  assert.match(run.stdout + run.stderr, /^legacy-gate: /m);
});

test('the pinned scanner finds a known pattern', (t) => {
  assert.equal(read('../package.json').devDependencies['modern-web-guidance'], read('./legacy-scan.baseline.json').scanner);
  const dir = mkdtempSync(join(tmpdir(), 'legacy-gate-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  mkdirSync(join(dir, 'src'));
  writeFileSync(
    join(dir, 'src', 'probe.js'),
    "const dialog = document.querySelector('dialog');\nno.addEventListener('click', () => dialog.close());\n",
  );
  const found = findings(scan('src', dir), 'src');
  assert.deepEqual(
    found.map((f) => `${f.rule} ${f.file}`),
    ['declarative-dialog-popover-control/click-listener src/probe.js'],
  );
});
