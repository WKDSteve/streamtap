"""The pages a person installs from name one way: download in the browser, check, start the program itself.

A line that turns off the execution policy, takes the Mark-of-the-Web off a download or runs a download is what an
endpoint protection reads as an attack, and what Windows checks the mark for. (The README has one such line for the
scripts of a checkout, which came with git and are not a download: its section is not read here.)
"""

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PAGES = ["README.md", ".github/release-notes.md", ".github/rolling-notes.md", "scripts/release-readme.md"]
CHECKOUT = "## Install (Windows, from the checkout)"
FORBIDDEN = [
    re.compile(pattern, re.IGNORECASE)
    for pattern in (
        r"-(ExecutionPolicy|ep|ex)\s+Bypass",
        r"\bUnblock-File\b",
        r"\binstall\.ps1\b(?<!build-install\.ps1)(?<!uninstall\.ps1)",
        r"(^|[^\w-])(irm|iwr|Invoke-RestMethod|Invoke-WebRequest)\s[^\n]*\|\s*(iex|Invoke-Expression)(?![\w-])",
        r"\[scriptblock\]::Create\(\s*\(\s*(irm|iwr|Invoke-RestMethod|Invoke-WebRequest)(?![\w-])",
    )
]


def findings(text):
    return [line for line in text.splitlines() if any(p.search(line) for p in FORBIDDEN)]


def page(name):
    text = (ROOT / name).read_text(encoding="utf-8")
    if name == "README.md":
        before, rest = text.split(CHECKOUT)
        return before + rest[rest.index("\n## ") :]
    return text


class InstallPages(unittest.TestCase):
    def test_no_page_names_a_forbidden_line(self):
        for name in PAGES:
            self.assertEqual(findings(page(name)), [], name)

    def test_every_page_names_the_check_and_the_start(self):
        for name in PAGES:
            self.assertIn("Get-FileHash", page(name), name)
            self.assertIn("streamtap-app.exe install", page(name), name)

    def test_the_lines_the_pages_had_are_found(self):
        for line in (
            r"powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1",
            r"run the new zip's `install.ps1`",
            r"Unblock-File .\streamtap-*.zip",
            "irm https://example.com/install.ps1 | iex",
            "& ([scriptblock]::Create((irm https://example.com/x)))",
        ):
            self.assertEqual(findings(line), [line])
        self.assertEqual(findings("scripts/build-install.ps1 and the old uninstall.ps1"), [])


if __name__ == "__main__":
    unittest.main()
