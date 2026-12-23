// The extension's popup for the test sheets (TESTS/sheets, .testing.lua): a copy of extension/popup/popup.html in <dir>
// whose scripts find the stand-in for `chrome.*` (tools/chrome-stub.mjs, the one tools/page-check.mjs uses) first, and
// whose other files come from the real folder. Prints the copy's file: link and stays until its stdin closes, as an app
// of a sheet does; the sheet's run removes <dir>. No dependency beyond node.
//
// usage: node tools/sheet-popup.mjs <dir> [<target>]     (the stored target: "" the sink on the PC, "tailnet", "video")
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { chromeStub } from "./chrome-stub.mjs";

const [dir, target = ""] = process.argv.slice(2);
if (!dir) {
  console.error("usage: node tools/sheet-popup.mjs <dir> [<target>]");
  process.exit(2);
}
const here = dirname(fileURLToPath(import.meta.url));
const folder = join(here, "..", "extension", "popup");
const page = readFileSync(join(folder, "popup.html"), "utf8");
const first = page.indexOf("<script");
const head = page.indexOf("<head>");
if (first < 0 || head < 0) {
  console.error("sheet-popup: popup.html has no <head> or no <script>");
  process.exit(1);
}
const stub = join(resolve(dir), "chrome-stub.js");
writeFileSync(stub, `(${chromeStub.toString()})(${JSON.stringify({ target })});\n`);
const base = `<base href="${pathToFileURL(folder).href}/">`;
const copy =
  page.slice(0, head + "<head>".length) +
  base +
  page.slice(head + "<head>".length, first) +
  `<script src="${pathToFileURL(stub).href}"></script>\n` +
  page.slice(first);
const out = join(resolve(dir), "popup.html");
writeFileSync(out, copy);
console.log(pathToFileURL(out).href);
process.stdin.resume();
