// The CSS of streamtap against its browser targets: Biome's useBaseline (`biome.jsonc` in the root) checks every
// feature of the app's page and of the extension's popup; these tests run it and hold what the rule cannot see itself.
// The targets are the ones of `.mwgrc` (root, the page: widely) and `extension/.mwgrc` (the popup: 2023), and the rule
// does find a feature outside them in a file of each (a lint that checks nothing would pass as well).
//
//   pnpm --dir tools/page-check lint:css

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const here = join(dirname(fileURLToPath(import.meta.url)), '..');
const root = join(here, '..', '..');
const config = readFileSync(join(root, 'biome.jsonc'), 'utf8');
const biome = createRequire(join(here, 'package.json')).resolve('@biomejs/biome/bin/biome');

function lint(cwd) {
  return spawnSync(process.execPath, [biome, 'lint', '--reporter=json'], { cwd, encoding: 'utf8' });
}

test('the CSS of the page and of the popup stays within its target', () => {
  const run = lint(root);
  assert.equal(run.status, 0, run.stdout + run.stderr);
  assert.deepEqual(JSON.parse(run.stdout).diagnostics, []);
});

test('biome.jsonc checks against the targets of .mwgrc and extension/.mwgrc', () => {
  const page = JSON.parse(readFileSync(join(root, '.mwgrc'), 'utf8')).baseline;
  const popup = JSON.parse(readFileSync(join(root, 'extension', '.mwgrc'), 'utf8')).baseline;
  assert.equal(page, 'widely');
  assert.equal(popup, '2023');
  assert.deepEqual(
    [...config.matchAll(/"available":\s*("[^"]+"|\d+)/g)].map((m) => JSON.parse(m[1])),
    [page, Number(popup)],
  );
});

test('useBaseline finds what is outside the target in the page and in the popup, not inside @supports', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'streamtap-baseline-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  mkdirSync(join(dir, 'desktop', 'crates', 'streamtap-app', 'ui'), { recursive: true });
  mkdirSync(join(dir, 'extension', 'popup'), { recursive: true });
  writeFileSync(join(dir, 'biome.jsonc'), config);
  const css = 'a { backdrop-filter: blur(4px); }\n@supports (resize: both) { a { resize: both; } }\n';
  writeFileSync(join(dir, 'desktop', 'crates', 'streamtap-app', 'ui', 'probe.css'), css);
  writeFileSync(join(dir, 'extension', 'popup', 'probe.css'), css);
  const run = lint(dir);
  assert.equal(run.status, 1, `errors found make the step red: ${run.stderr}`);
  const found = JSON.parse(run.stdout)
    .diagnostics.map((d) => `${d.location.path.replace(/\\/g, '/')} ${d.category} ${d.message}`)
    .sort();
  assert.deepEqual(found, [
    "desktop/crates/streamtap-app/ui/probe.css lint/suspicious/useBaseline CSS property backdrop-filter isn't part of the chosen Baseline.",
    "extension/popup/probe.css lint/suspicious/useBaseline CSS property backdrop-filter isn't part of the chosen Baseline.",
  ]);
});
