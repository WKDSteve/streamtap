"""Tests that a hygiene check says what it found when its standard output cannot carry every character: redirected on
Windows it has the code page (cp1252), and a file name or a line of source may hold a character outside it. Each check
runs in a process of its own whose output is cp1252 on every system.

    python -m unittest discover tools
"""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
# U+276F, built from its number: cp1252 has no such character. ESCAPED is what a check prints for it.
ARROW = chr(0x276F)
ESCAPED = ascii(ARROW).strip("'")


class OutsideTheCodePage(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.git("init", "-q")

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.root, check=True, capture_output=True)

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="")
        self.git("add", "-A")

    def finds(self, expected, name, *args):
        env = {k: v for k, v in os.environ.items() if k != "PYTHONUTF8"}  # the machine does not decide what is tested
        env["PYTHONIOENCODING"] = "cp1252"
        done = subprocess.run([sys.executable, str(TOOLS / name), *args], cwd=self.root, env=env, capture_output=True)
        out, err = done.stdout.decode("cp1252"), done.stderr.decode("cp1252")
        self.assertNotIn("Traceback", err)
        self.assertEqual(done.returncode, 1, out + err)
        self.assertIn(expected, out)

    def test_a_line_that_starts_a_process(self):
        self.write("tools/process-starts.allow", "")
        self.write("src/a.rs", f'fn f() {{ Command::new("{ARROW}"); }}\n')
        self.finds(f'src/a.rs:1: starts a process itself: fn f() {{ Command::new("{ESCAPED}"); }}',
                   "check-process-starts.py")

    def test_the_name_of_a_file_with_a_control_character(self):
        self.write(f"{ARROW}.md", "a" + chr(8) + "b\n")
        self.finds(f"{ESCAPED}.md:1: U+0008", "check-control-chars.py")

    def test_the_name_of_a_file_with_a_colour(self):
        self.write(f"ui/src/{ARROW}.css", "a { color: #fff; }\n")
        self.finds(f"ui/src/{ESCAPED}.css:1: #fff", "check-color-literals.py", "--root", "ui/src")


if __name__ == "__main__":
    unittest.main()
