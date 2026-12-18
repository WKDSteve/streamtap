"""The script of .github/actions/apt-install against stand-ins of sudo and apt-get.

The action decides when a mirror counts as stalled and where it goes next; a real stalled Ubuntu mirror cannot be made
on demand, so this test runs the action's own script with `sudo` and `apt-get` replaced by small scripts and every
`/etc/` path moved into a scratch folder. It needs bash and coreutils' `timeout` (the Linux CI); elsewhere it is
skipped with that reason (on Windows, `bash` from Python can be the one of WSL).
"""

import os
import re
import shutil
import stat
import subprocess
import tempfile
import textwrap
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
ACTION = os.path.join(HERE, "..", ".github", "actions", "apt-install", "action.yml")


def action_script():
    """The `run: |` block of the action's single step, dedented."""
    with open(ACTION, encoding="utf-8") as f:
        lines = f.read().splitlines()
    start = next(i for i, line in enumerate(lines) if line.strip() == "run: |") + 1
    indent = len(lines[start]) - len(lines[start].lstrip())
    block = []
    for line in lines[start:]:
        if line.strip() and len(line) - len(line.lstrip()) < indent:
            break
        block.append(line)
    return textwrap.dedent("\n".join(block)) + "\n"


# apt-get as the test wants it: `update` always works; `install` follows SCENARIO, judged by the mirror the action
# wrote into ubuntu.sources. Each install is counted in installs.log.
FAKE_APT = """#!/usr/bin/env bash
root=__ROOT__
src=$(cat "$root/etc/apt/sources.list.d/ubuntu.sources")
case " $* " in *" update "*) exit 0 ;; esac
echo "$src" | grep URIs >> "$root/installs.log"
case "$SCENARIO" in
  first-ok) exit 0 ;;
  first-fails) grep -q azure <<< "$src" && exit 0; exit 100 ;;
  first-hangs) grep -q azure <<< "$src" && exit 0; sleep 30; exit 0 ;;
  all-fail) exit 100 ;;
esac
exit 2
"""


@unittest.skipUnless(
    os.name == "posix" and shutil.which("bash") and shutil.which("timeout"),
    "needs bash and coreutils' timeout (runs on the Linux CI)",
)
class AptInstallAction(unittest.TestCase):
    def run_action(self, scenario, packages="libfoo-dev\nlibbar-dev pkg-config", install_limit=None):
        root = tempfile.mkdtemp(prefix="apt-install-")
        self.addCleanup(shutil.rmtree, root, True)
        os.makedirs(os.path.join(root, "etc", "apt", "sources.list.d"))
        os.makedirs(os.path.join(root, "bin"))
        self.write(root, "etc/os-release", "VERSION_CODENAME=noble\n")
        self.write(root, "etc/apt/sources.list", "deb http://stalled.example/ubuntu noble main\n")
        self.write(root, "etc/apt/sources.list.d/ubuntu.sources", "Types: deb\nURIs: mirror+file:/etc/apt/mirrors\n")
        self.write(root, "bin/sudo", '#!/usr/bin/env bash\nexec "$@"\n', executable=True)
        self.write(root, "bin/apt-get", FAKE_APT.replace("__ROOT__", root), executable=True)

        script = action_script().replace("/etc/", root + "/etc/")
        if install_limit is not None:
            script, n = re.subn(
                r"timeout \d+ sudo apt-get (\S+) install",
                f"timeout {install_limit} sudo apt-get \\1 install",
                script,
            )
            self.assertEqual(n, 1, "the install of the action has its own time limit")
        path = os.path.join(root, "bin") + os.pathsep + os.environ["PATH"]
        env = dict(os.environ, PACKAGES=packages, SCENARIO=scenario, PATH=path)
        result = subprocess.run(
            ["bash", "--noprofile", "--norc", "-e", "-o", "pipefail", "-c", script],
            env=env, capture_output=True, text=True, timeout=120,
        )
        installs = self.read(root, "installs.log").splitlines()
        sources_list = self.read(root, "etc/apt/sources.list")
        return result, installs, sources_list, self.read(root, "etc/apt/sources.list.d/ubuntu.sources")

    @staticmethod
    def write(root, name, text, executable=False):
        path = os.path.join(root, name)
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        if executable:
            os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)

    @staticmethod
    def read(root, name):
        path = os.path.join(root, name)
        if not os.path.exists(path):
            return ""
        with open(path, encoding="utf-8") as f:
            return f.read()

    def test_the_runners_own_mirror_is_kept_when_it_works(self):
        result, installs, sources_list, ubuntu_sources = self.run_action("first-ok")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(len(installs), 1)
        self.assertIn("deb http://stalled.example", sources_list)
        self.assertIn("mirror+file:", ubuntu_sources)

    def test_a_failing_mirror_is_left_for_azures(self):
        result, installs, sources_list, ubuntu_sources = self.run_action("first-fails")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(len(installs), 2)
        self.assertIn("azure.archive.ubuntu.com", installs[1])
        self.assertIn("# deb http://stalled.example", sources_list, "the old mirror goes quiet")
        self.assertIn("Suites: noble noble-updates noble-security", ubuntu_sources)
        self.assertIn("Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg", ubuntu_sources)
        self.assertIn("::warning title=apt mirror::", result.stdout)

    def test_a_stalled_mirror_is_ended_by_the_time_limit_of_its_try(self):
        result, installs, _, _ = self.run_action("first-hangs", install_limit=2)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(len(installs), 2)
        self.assertIn("azure.archive.ubuntu.com", installs[1])

    def test_when_every_mirror_fails_the_step_fails_with_an_error(self):
        result, installs, _, ubuntu_sources = self.run_action("all-fail")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(len(installs), 3)
        self.assertIn("http://archive.ubuntu.com/ubuntu/", installs[2])
        self.assertIn("http://archive.ubuntu.com/ubuntu/", ubuntu_sources)
        self.assertIn("::error title=apt mirror::", result.stdout)

    def test_no_packages_is_an_error_before_apt_runs(self):
        result, installs, _, _ = self.run_action("first-ok", packages=" \n ")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(installs, [])
        self.assertIn("no packages given", result.stdout)


if __name__ == "__main__":
    unittest.main()
