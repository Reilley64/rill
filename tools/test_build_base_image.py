"""Tests for tools/macos-image/build-base-image.sh: the script runs under a
temp HOME with stubbed host commands, so no real archive, tool or VM is
touched. They cover the verified-archive flow and the image detection that
reads tart's own output format."""
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parent / "macos-image" / "build-base-image.sh"

# tart's own output format: the first column is the source, the name second.
TART_LIST_FULL = ("Source Name            Disk  Size  Accessed   State  \n"
                  "local  rill-macos-base 50 GB 25 GB 1 hour ago stopped\n")


def make_stub(directory, name, body):
    path = directory / name
    path.write_text(f"#!/bin/sh\n{body}")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return path


class BuildScriptTests(unittest.TestCase):
    def run_script(self, sha_fails=False, image_present=True, plant=None, packer_fails=False,
                   sha_fails_plugin=False):
        root = Path(tempfile.mkdtemp(prefix="rill-build-"))
        self.addCleanup(shutil.rmtree, root, ignore_errors=True)
        home = root / "home"
        stubs = root / "stubs"
        home.mkdir()
        stubs.mkdir()
        calls = root / "calls.log"
        for relative, content in (plant or {}).items():
            planted = home / ".cache" / "rill-macos-vm-fallback" / relative
            planted.parent.mkdir(parents=True, exist_ok=True)
            planted.write_text(content)

        make_stub(stubs, "sysctl", "echo '6.0 3.0 2.0'")
        make_stub(stubs, "memory_pressure", "echo 'System-wide memory free percentage: 90%'")
        make_stub(stubs, "pgrep", "exit 1")
        # The archives are stub files, so the extractors plant recording stubs.
        make_stub(stubs, "unzip", f'''# unzip -o -q SRC -d DEST
src="$3"
dest="$5"
case "$src" in
  *packer-plugin*) cp "{stubs / 'stub-packer'}" "$dest/packer-plugin-tart_v1.21.0_x5.0_darwin_arm64" ;;
  *) cp "{stubs / 'stub-packer'}" "$dest/packer" ;;
esac
exit 0''')
        make_stub(stubs, "tar", f'''# tar xzf SRC -C DEST
dest="$4"
mkdir -p "$dest/tart.app/Contents/MacOS"
cp "{stubs / 'stub-tart'}" "$dest/tart.app/Contents/MacOS/tart"
exit 0''')
        make_stub(stubs, "curl", f'''# curl ... -o OUT URL
out=""
prev=""
for arg in "$@"; do
  [ "$prev" = "-o" ] && out="$arg"
  prev="$arg"
done
echo stub > "$out"
echo "curl -o $out" >> "{calls}"''')
        if sha_fails:
            make_stub(stubs, "shasum", "exit 1")
        elif sha_fails_plugin:
            # Verification fails for the plugin archive alone; everything
            # else passes, so a script that checks the plugin aborts here.
            make_stub(stubs, "shasum", '''read -r _hash _path
case "$_path" in *packer-plugin*) exit 1 ;; esac
[ -f "$_path" ] || exit 1
[ "$(cat "$_path")" = "corrupt" ] && exit 1
exit 0''')
        else:
            # Content-based verification: a planted corrupt archive fails,
            # anything else passes, so re-downloads succeed.
            make_stub(stubs, "shasum", '''# shasum -a 256 -c -: read "hash  path" from stdin
read -r _hash _path
[ -f "$_path" ] || exit 1
[ "$(cat "$_path")" = "corrupt" ] && exit 1
exit 0''')
        # The disk sample answers a fixed figure; the watcher still gets real python.
        make_stub(stubs, "python3", '''# python3 -c answers the disk sample; the watcher is skipped and the command
# after "--" runs directly, so the test needs neither tart nor host stats.
if [ "$1" = "-c" ]; then echo "500.0"; exit 0; fi
while [ $# -gt 0 ] && [ "$1" != "--" ]; do shift; done
[ $# -gt 0 ] && shift
exec "$@"''')

        make_stub(stubs, "stub-packer", f'''echo "packer $*" >> "{calls}"
case "$1" in
  build) {"exit 1" if packer_fails else "exit 0"} ;;
  *) exit 0 ;;
esac''')
        quiet = "echo rill-macos-base" if image_present else "true"
        make_stub(stubs, "stub-tart", f'''echo "tart $*" >> "{calls}"
if [ "$1" = "list" ]; then
  if [ "$2" = "--quiet" ]; then
    {quiet}
  else
    printf '%s\\n' '{TART_LIST_FULL}'
  fi
fi
exit 0''')

        env = {**os.environ, "HOME": str(home), "PATH": f"{stubs}:{os.environ['PATH']}"}
        result = subprocess.run(["/bin/bash", str(SCRIPT)], env=env, capture_output=True,
                                text=True, timeout=120)
        return result, calls.read_text() if calls.exists() else ""

    def test_a_corrupt_archive_aborts_before_anything_is_installed(self):
        result, recorded = self.run_script(sha_fails=True)
        self.assertEqual(result.returncode, 3)
        self.assertIn("checksum mismatch", result.stderr)
        self.assertNotIn("plugins install", recorded)

    def test_an_existing_image_is_detected_from_tarts_own_output(self):
        result, recorded = self.run_script(image_present=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("tart list --quiet", recorded)
        self.assertIn("tart delete rill-macos-base", recorded)
        self.assertIn("packer build", recorded)

    def test_no_image_skips_the_delete(self):
        result, recorded = self.run_script(image_present=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("tart delete", recorded)

    def test_the_plugin_archive_is_verified_and_a_corrupt_one_is_re_downloaded(self):
        result, recorded = self.run_script(plant={"bin/packer-plugin.zip": "corrupt"})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("packer-plugin.zip", recorded)
        self.assertIn("plugins install", recorded)

    def test_a_plugin_archive_that_fails_verification_aborts_before_install(self):
        # A download without the checksum check sails past this: the archive
        # is installed unverified and the run succeeds.
        result, recorded = self.run_script(sha_fails_plugin=True)
        self.assertEqual(result.returncode, 3)
        self.assertIn("checksum mismatch", result.stderr)
        self.assertIn("packer-plugin.zip", result.stderr)
        self.assertNotIn("plugins install", recorded)

    def test_a_corrupt_cached_archive_is_re_downloaded(self):
        result, recorded = self.run_script(plant={"tart.tar.gz": "corrupt"})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("tart.tar.gz", recorded)

    def test_a_failed_build_removes_the_half_built_vm(self):
        result, recorded = self.run_script(image_present=False, packer_fails=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn("tart stop rill-macos-base", recorded)
        self.assertIn("tart delete rill-macos-base", recorded)

    def test_a_kill_of_the_shell_alone_stops_the_watcher_and_the_packer(self):
        # The watcher runs for real here, with non-binding limits on a temp
        # disk path: SIGTERM to the build script's bash alone must still end
        # the watcher, the Packer and the half-built VM.
        import signal as sig_module
        import time
        root = Path(tempfile.mkdtemp(prefix="rill-build-"))
        self.addCleanup(shutil.rmtree, root, ignore_errors=True)
        home = root / "home"
        stubs = root / "stubs"
        home.mkdir()
        stubs.mkdir()
        calls = root / "calls.log"
        pidfile = root / "packer.pid"

        def kill_packer():
            try:
                os.killpg(int(pidfile.read_text()), sig_module.SIGKILL)
            except (ProcessLookupError, ValueError, FileNotFoundError):
                pass

        self.addCleanup(kill_packer)
        make_stub(stubs, "sysctl", "echo '6.0 3.0 2.0'")
        make_stub(stubs, "memory_pressure", "echo 'System-wide memory free percentage: 90%'")
        make_stub(stubs, "pgrep", "exit 1")
        make_stub(stubs, "unzip", f'''src="$3"
dest="$5"
case "$src" in
  *packer-plugin*) cp "{stubs / 'stub-packer'}" "$dest/packer-plugin-tart_v1.21.0_x5.0_darwin_arm64" ;;
  *) cp "{stubs / 'stub-packer'}" "$dest/packer" ;;
esac
exit 0''')
        make_stub(stubs, "tar", f'''dest="$4"
mkdir -p "$dest/tart.app/Contents/MacOS"
cp "{stubs / 'stub-tart'}" "$dest/tart.app/Contents/MacOS/tart"
exit 0''')
        make_stub(stubs, "curl", 'out=""; prev=""\nfor arg in "$@"; do [ "$prev" = "-o" ] && out="$arg"; prev="$arg"; done\necho stub > "$out"')
        make_stub(stubs, "shasum", "exit 0")
        make_stub(stubs, "python3", f'''if [ "$1" = "-c" ]; then echo "500.0"; exit 0; fi
script="$1"; shift
exec /usr/bin/python3 "$script" --disk-path "{root}" --max-load 100 --min-disk-gb 0 "$@"''')
        make_stub(stubs, "stub-packer", f'''echo "packer $*" >> "{calls}"
case "$1" in
  build) echo "$$" > "{pidfile}"; exec sleep 300 ;;
esac
exit 0''')
        make_stub(stubs, "stub-tart", f'''echo "tart $*" >> "{calls}"
exit 0''')

        env = {**os.environ, "HOME": str(home), "PATH": f"{stubs}:{os.environ['PATH']}",
               "BUILD_TIMEOUT": "120"}
        script = subprocess.Popen(["/bin/bash", str(SCRIPT)], env=env, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        try:
            deadline = time.monotonic() + 30
            while not pidfile.exists() and time.monotonic() < deadline:
                time.sleep(0.1)
            self.assertTrue(pidfile.exists(), "the fake Packer never started")
            os.kill(script.pid, sig_module.SIGTERM)
            script.communicate(timeout=90)
        finally:
            if script.poll() is None:
                script.kill()
                script.wait(timeout=10)
        self.assertNotEqual(script.returncode, 0)
        recorded = calls.read_text() if calls.exists() else ""
        self.assertIn("tart stop rill-macos-base", recorded)
        self.assertIn("tart delete rill-macos-base", recorded)

        def packer_gone():
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                try:
                    os.kill(int(pidfile.read_text()), 0)
                except (ProcessLookupError, ValueError):
                    return True
                time.sleep(0.1)
            return False

        self.assertTrue(packer_gone(), "the watched Packer survived the kill of the shell")


if __name__ == "__main__":
    unittest.main()
