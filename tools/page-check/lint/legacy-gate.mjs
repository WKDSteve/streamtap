// The legacy scan of modern-web-guidance as a gate on NEW findings. It scans the folders legacy-scan.baseline.json names
// and compares every finding (rule, file and the text of the line, not its number) with the ones kept there. A scan it
// cannot read is a failure, never "nothing found".
//
//   node lint/legacy-gate.mjs          from the folder of the package.json that pins the scanner
//
// A finding that is right as it is (the guide's keepWhen, `modern-web-guidance retrieve <guide>`) goes into `kept` with
// its reason: { "rule", "file", "line", "reason" }, as the failure prints it. A new version of the scanner has other
// rules: scan again, then renew `scanner` and `kept` in the same commit.

import { spawnSync } from 'node:child_process';
import { readFileSync, realpathSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');

const key = (f) => JSON.stringify([f.rule, f.file, f.line]);

/** The findings of one report, `file` relative to the package folder. Throws on a report that proves nothing. */
export function findings(text, dir) {
  let report;
  try {
    report = JSON.parse(text);
  } catch {
    throw new Error(`${dir}: the report of the scan is not JSON`);
  }
  if (!Number.isInteger(report?.totalFindings) || !Array.isArray(report.guides) || !(report.activeRuleCount > 0))
    throw new Error(`${dir}: the report of the scan has no count, or no rule was active`);
  // named since scanner 1.0.5
  if (report.scannedFileCount === 0) throw new Error(`${dir}: the scan read no file`);
  const list = report.guides.flatMap((guide) =>
    guide.rules.flatMap((rule) =>
      rule.findings.map((f) => ({
        rule: rule.ruleId,
        file: `${dir}/${f.file.replaceAll('\\', '/')}`,
        line: f.lineContent.trim(),
      })),
    ),
  );
  if (list.length !== report.totalFindings)
    throw new Error(`${dir}: ${report.totalFindings} findings counted, ${list.length} listed: the format changed`);
  return list;
}

/** What is wrong with the baseline itself. */
export function baselineProblems(baseline, scanner) {
  if (baseline.scanner !== scanner)
    return [`the baseline is for scanner ${baseline.scanner}, installed is ${scanner}: scan again and renew it`];
  if (!Array.isArray(baseline.scan) || baseline.scan.length === 0) return ['the baseline names no folder in "scan"'];
  if (!Array.isArray(baseline.kept) || baseline.kept.some((k) => !k.rule || !k.file || !k.line || !k.reason))
    return ['every entry in "kept" needs rule, file, line and reason'];
  return [];
}

/** `fresh`: found and not kept; `gone`: kept and no longer found. The same line twice needs two entries. */
export function compare(found, kept) {
  const left = new Map();
  for (const k of kept) left.set(key(k), [...(left.get(key(k)) ?? []), k]);
  const fresh = found.filter((f) => !left.get(key(f))?.pop());
  return { fresh, gone: [...left.values()].flat() };
}

/** Scan one folder with the pinned scanner; the text of its report. */
export function scan(dir, cwd = root) {
  const entry = createRequire(join(root, 'package.json')).resolve('modern-web-guidance/package.json');
  const { bin } = JSON.parse(readFileSync(entry, 'utf8'));
  const script = join(dirname(entry), typeof bin === 'string' ? bin : bin['modern-web-guidance']);
  const run = spawnSync(process.execPath, [script, 'legacy-scan', dir, '--json'], {
    cwd,
    encoding: 'utf8',
    env: { ...process.env, DISABLE_TELEMETRY: '1' },
    maxBuffer: 64 * 1024 * 1024,
  });
  if (run.status !== 0) throw new Error(`${dir}: the scan ended with ${run.status}: ${run.error ?? run.stderr}`);
  return run.stdout;
}

// the real path: behind a link or a junction the two would differ, and the gate would pass without having run
if (process.argv[1] && import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href) {
  const read = (path) => JSON.parse(readFileSync(join(root, path), 'utf8'));
  const baseline = read('lint/legacy-scan.baseline.json');
  let problems = baselineProblems(baseline, read('package.json').devDependencies['modern-web-guidance']);
  if (problems.length === 0) {
    try {
      const { fresh, gone } = compare(baseline.scan.flatMap((dir) => findings(scan(dir), dir)), baseline.kept);
      for (const k of gone) console.log(`legacy-gate: no longer found, remove it from the baseline: ${key(k)}`);
      problems = fresh.map((f) => `new finding: ${JSON.stringify(f)}`);
      if (problems.length === 0) console.log(`legacy-gate: nothing new in ${baseline.scan.join(', ')}`);
    } catch (error) {
      problems = [error.message];
    }
  }
  for (const problem of problems) console.error(`legacy-gate: ${problem}`);
  process.exitCode = problems.length ? 1 : 0;
}
