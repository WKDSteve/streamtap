#!/usr/bin/env node
// Writes baseline-newer.json: every web-features feature that a browser at the manifest minimums (Chrome 116,
// Firefox 128) does not have, that is support starts later than that or not at all. test-baseline.mjs checks its
// rules against this list. Run it by hand when the pinned version or a minimum changes:
//   npm pack web-features@<version>   (unpack it anywhere outside the repository)
//   node extension/scripts/gen-baseline-newer.mjs <unpacked>/package
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";

const MIN = { chrome: 116, firefox: 128 };

const dir = process.argv[2];
if (!dir) {
  console.error("usage: node gen-baseline-newer.mjs <folder of the unpacked web-features package>");
  process.exit(2);
}
const data = JSON.parse(readFileSync(join(dir, "data.json"), "utf8"));
const { version } = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));

/** "≤79" counts as 79; no entry means the browser does not have it. */
const since = (v) => (v === undefined ? null : Number.parseFloat(String(v).replace("≤", "")));
const newer = (have, min) => have === null || have > min;

const lines = Object.entries(data.features)
  .filter(([, f]) => f.kind === "feature")
  .map(([id, f]) => [id, since(f.status.support.chrome), since(f.status.support.firefox)])
  .filter(([, chrome, firefox]) => newer(chrome, MIN.chrome) || newer(firefox, MIN.firefox))
  .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
  .map(([id, chrome, firefox]) => `    ${JSON.stringify(id)}: [${JSON.stringify(chrome)}, ${JSON.stringify(firefox)}]`);

const out = `{
  "source": ${JSON.stringify(`web-features ${version}`)},
  "minimum": { "chrome": ${MIN.chrome}, "firefox": ${MIN.firefox} },
  "features": {
${lines.join(",\n")}
  }
}
`;
writeFileSync(fileURLToPath(new URL("baseline-newer.json", import.meta.url)), out);
console.log(`${lines.length} features newer than Chrome ${MIN.chrome} / Firefox ${MIN.firefox} (web-features ${version})`);
