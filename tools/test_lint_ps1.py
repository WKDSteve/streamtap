"""scripts/lint-ps1.ps1: when it checks, when it says n/a, and that a finding is red."""

import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "scripts" / "lint-ps1.ps1"
PWSH = shutil.which("pwsh")
BAD = "function New-Thing { 1 }\nNew-Thing\n"  # New- without ShouldProcess: a warning


@unittest.skipUnless(PWSH, "needs pwsh")
class LintPs1(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="lint-ps1-", ignore_cleanup_errors=True)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "scripts").mkdir()
        shutil.copy(SCRIPT, self.root / "scripts")
        self.git("init", "-q", "-b", "main")
        self.commit("first")
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.write("notes.txt", "x")
        self.commit("no script")

    def git(self, *args):
        config = ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"]
        config += ["-c", "core.hooksPath=/dev/null"]
        subprocess.run(["git", "-C", str(self.root), *config, *args], check=True, capture_output=True)

    def write(self, name, text):
        (self.root / name).write_text(text, encoding="utf-8")

    def commit(self, message):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)

    def lint(self, *args):
        script = str(self.root / "scripts" / "lint-ps1.ps1")
        done = subprocess.run(
            [PWSH, "-NoProfile", "-File", script, *args], capture_output=True, text=True, encoding="utf-8"
        )
        return done.returncode, done.stdout + done.stderr

    def test_without_a_changed_script_nothing_is_checked(self):
        code, out = self.lint("-Changed", "-Version", "0.0.1")
        self.assertEqual((code, out.strip()), (0, "n/a  no PowerShell script was changed"))

    def test_a_missing_module_is_named_and_not_installed(self):
        code, out = self.lint("-Version", "0.0.1")
        self.assertEqual(code, 3, out)
        self.assertRegex(out, r"^n/a  PSScriptAnalyzer 0\.0\.1 cannot be loaded")

    def test_a_changed_script_is_checked(self):
        def checks(why):
            self.assertEqual(self.lint("-Changed", "-Version", "0.0.1")[0], 3, why)

        self.write("scripts/a.ps1", BAD)
        checks("a new file")
        self.commit("script")
        checks("the last commit")
        self.write("notes.txt", "y")
        self.commit("later")
        checks("a commit before the last one, not on origin/main")
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.assertEqual(self.lint("-Changed", "-Version", "0.0.1")[0], 0)
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        checks("git cannot say")

    def test_a_finding_is_red(self):
        code, out = self.lint()
        if code == 3:
            self.skipTest(out.strip())
        self.assertEqual(code, 0, out)
        self.write("scripts/a.ps1", BAD)
        code, out = self.lint("-Changed")
        self.assertEqual(code, 1, out)
        self.assertIn("PSUseShouldProcessForStateChangingFunctions", out)


if __name__ == "__main__":
    unittest.main()
