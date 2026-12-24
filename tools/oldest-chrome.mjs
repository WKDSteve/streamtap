#!/usr/bin/env node
// tools/oldest-chrome.mjs -- the extension in the oldest Chrome its manifest allows: the popup opens without an error,
// and an append of the MSE fixture (tools/sheet-mse.mjs) reaches a real sink. extension/scripts/test-baseline.mjs reads
// the sources for what that Chrome does not know; this runs them in it.
//
//   node tools/oldest-chrome.mjs <chrome executable> [--any-version]
//
// The browser must be the major version of `minimum_chrome_version`; --any-version lets another one run, to try the
// script itself. It needs streamtap-sink built (cargo build -p streamtap-sink in desktop/) and
// tools/page-check/node_modules. The profile, the captures and the sink are the run's own and go with it.
// Exit 0: all held. Exit 1: what did not. Exit 2: wrong usage.
import { spawn } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const ID = 'oggpddakdbffbjhkjmcakidgmhpgakia'; // from the manifest's `key`
const SINK = { sinkPort: 17651, sinkToken: 'sheet-mse-capture-token', sinkPaired: false, tapMode: 'all' };
const LIMIT = 30000;

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const anyVersion = args.includes('--any-version');
const [exe, ...rest] = args.filter((a) => a !== '--any-version');
if (!exe || rest.length) {
  console.error('usage: node tools/oldest-chrome.mjs <chrome executable> [--any-version]');
  process.exit(2);
}

const extension = join(root, 'extension');
const minimum = JSON.parse(readFileSync(join(extension, 'manifest.json'), 'utf8')).minimum_chrome_version;
const { chromium } = createRequire(join(root, 'tools', 'page-check', 'package.json'))('playwright-core');

const temp = mkdtempSync(join(tmpdir(), 'streamtap-oldest-chrome-'));
let failed = 0;
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'}  ${what}`);
  if (!ok) failed += 1;
};

let mse;
let context;
try {
  mse = spawn(process.execPath, [join(root, 'tools', 'sheet-mse.mjs'), join(temp, 'run')], {
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  const link = await new Promise((done, fail) => {
    mse.once('error', fail);
    mse.once('exit', (code) => fail(new Error(`tools/sheet-mse.mjs ended with ${code}`)));
    createInterface({ input: mse.stdout }).on('line', (l) => l.startsWith('http://127.0.0.1:') && done(l));
    setTimeout(() => fail(new Error('the fixture did not come up')), LIMIT).unref();
  });

  context = await chromium.launchPersistentContext(join(temp, 'profile'), {
    executablePath: exe,
    // `headless: true` starts Chrome 116 in its old headless mode, which has no extensions
    headless: false,
    args: ['--headless=new', `--disable-extensions-except=${extension}`, `--load-extension=${extension}`],
    timeout: LIMIT,
  });
  context.setDefaultTimeout(LIMIT);
  const version = context.browser()?.version() ?? '';
  if (anyVersion) console.log(`      the browser is ${version}, not held to Chrome ${minimum}`);
  else check(version.split('.')[0] === minimum, `the browser is Chrome ${minimum} (it says ${version || 'nothing'})`);

  const errors = [];
  const popup = await context.newPage();
  popup.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
  popup.on('pageerror', (e) => errors.push(e.message));
  await popup.goto(`chrome-extension://${ID}/popup/popup.html`, { waitUntil: 'load' });
  // what the popup asks of the service worker is answered after `load`
  await popup.waitForTimeout(2000);
  check((await popup.title()) !== '' && (await popup.locator('body').innerText()).trim() !== '', 'the popup shows its page');
  check(errors.length === 0, `the popup logs no error${errors.map((e) => `\n        ${e}`).join('')}`);
  await popup.evaluate((values) => chrome.storage.local.set(values), SINK);

  const page = await context.newPage();
  await page.goto(link);
  await page.waitForFunction(() => document.getElementById('state').textContent !== 'loading');
  const state = await page.locator('#state').innerText();
  check(state === 'appended', `the player appended the fixture (${state})`);

  let rows = [];
  const media = () => rows.some((r) => !r.is_init && Number.isInteger(r.track));
  for (const end = Date.now() + LIMIT; !media() && Date.now() < end; ) {
    rows = (await (await fetch(`${link}index`)).text()).split('\n').filter(Boolean).map((l) => JSON.parse(l));
    if (!media()) await new Promise((done) => setTimeout(done, 250));
  }
  check(media(), 'the sink wrote a media row with its track id');
  check(rows.some((r) => r.is_init && r.kind === 'mp4'), 'and the init segment before it');
} catch (e) {
  check(false, String(e.message));
} finally {
  await context?.close().catch(() => {});
  if (mse && mse.exitCode === null) {
    const gone = new Promise((done) => mse.once('exit', done));
    mse.stdin.end(); // it takes the sink with it
    await gone;
  }
  rmSync(temp, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}
process.exit(failed ? 1 : 0);
