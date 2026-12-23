#!/bin/bash
# Build the rill-macos-base image once, from Apple's own restore file.
#
# This is the documented command behind the ci:macos-local fallback's base
# image (ri-qlh.170). It verifies every pinned artifact, checks the host
# limits, builds under tools/macos-image/watch-run.py and deletes the IPSW
# afterwards. Rebuild by deleting the VM first:
#
#   ~/.cache/rill-macos-vm-fallback/tart.app/Contents/MacOS/tart delete rill-macos-base
#   tools/macos-image/build-base-image.sh
#
# The image contains: macOS 15.6.1 from Apple's restore file, Command Line
# Tools 16.4 (the build hosted macOS carries), the Tart guest agent v0.16.0
# and the GitHub Actions runner v2.339.1. Nothing is registered at build
# time; each job gets a just-in-time runner from tools/macos_vm.py.
set -euo pipefail

CACHE="$HOME/.cache/rill-macos-vm-fallback"
ARTIFACTS="$CACHE/artifacts"
IPSW="$ARTIFACTS/UniversalMac_15.6.1_24G90_Restore.ipsw"
IPSW_URL="https://updates.cdn-apple.com/2025SummerFCS/fullrestores/093-10809/CFD6DD38-DAF0-40DA-854F-31AAD1294C6F/UniversalMac_15.6.1_24G90_Restore.ipsw"
IPSW_SHA256="3d87686b691ac765eb6a6b3082b2334e2af9710096a00432dd519af89ff2ea78"
AGENT_URL="https://github.com/openai/tart-guest-agent/releases/download/v0.16.0/tart-guest-agent-darwin-all.tar.gz"
AGENT_SHA256="eba1075696c9ef92fd9da6a7d66e2fcaf999f12ea313d83630dea994cfbc459d"
RUNNER_URL="https://github.com/actions/runner/releases/download/v2.339.1/actions-runner-osx-arm64-2.339.1.tar.gz"
RUNNER_SHA256="7858ee3f0b31047857e4d2a5ab1858ac57dc585152033cc3c806434376826962"
TART="$CACHE/tart.app/Contents/MacOS/tart"
PACKER="$CACHE/bin/packer"
BUILD_TIMEOUT="${BUILD_TIMEOUT:-14400}"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

say() { printf '%s %s\n' "$(date +%H:%M:%S)" "$*"; }

# Host limits, the same as the fallback script's start checks.
load=$(sysctl -n vm.loadavg | awk '{print $2}')
awk "BEGIN {exit !($load <= 6)}" || { echo "refusing: host load $load is above 6" >&2; exit 2; }
free_pct=$(memory_pressure | sed -n 's/.*free percentage: \([0-9]*\)%.*/\1/p')
awk "BEGIN {exit !(${free_pct:-0} >= 25)}" || { echo "refusing: host free memory ${free_pct:-0}% is under 25%" >&2; exit 2; }
free_gb=$(python3 -c "import os; s=os.statvfs('/System/Volumes/Data'); print(s.f_bavail*s.f_frsize/1e9)")
awk "BEGIN {exit !($free_gb >= 60)}" || { echo "refusing: $free_gb GB free is under the 60 GB the build needs" >&2; exit 2; }
pgrep -f com.apple.Virtualization.VirtualMachine >/dev/null && { echo "refusing: another macOS VM is running" >&2; exit 2; }

mkdir -p "$ARTIFACTS"

verify() { # path expected-sha
  echo "$2  $1" | shasum -a 256 -c - >/dev/null || { echo "checksum mismatch: $1" >&2; exit 3; }
}

fetch() { # url path sha
  if [ ! -f "$2" ]; then
    say "downloading $(basename "$2")"
    curl -sL --fail --retry 3 -o "$2.part" "$1" && mv "$2.part" "$2"
  fi
  if [ "$3" = "RECORD-ON-FIRST-DOWNLOAD" ]; then
    say "no checksum pinned yet for $(basename "$2"); run once, then record it: shasum -a 256 '$2'"
    exit 5
  fi
  verify "$2" "$3"
}

fetch "$IPSW_URL" "$IPSW" "$IPSW_SHA256"
fetch "$AGENT_URL" "$ARTIFACTS/tart-guest-agent-darwin-all.tar.gz" "$AGENT_SHA256"
fetch "$RUNNER_URL" "$ARTIFACTS/actions-runner-osx-arm64-2.339.1.tar.gz" "$RUNNER_SHA256"

[ -x "$PACKER" ] || { echo "Packer is absent: $PACKER" >&2; exit 4; }
[ -x "$TART" ] || { echo "Tart is absent: $TART" >&2; exit 4; }

# The Tart packer plugin, installed into Packer's own plugin directory by
# `packer init` when absent (the registry needs no GitHub token).
if ! compgen -G "$HOME/.config/packer/plugins/github.com/cirruslabs/tart/packer-plugin-tart*" >/dev/null; then
  "$PACKER" init "$here/base.pkr.hcl" || { echo "installing the Tart packer plugin failed" >&2; exit 4; }
fi

export PATH="$CACHE/tart.app/Contents/MacOS:$PATH"

say "building rill-macos-base (this installs macOS into a VM; it takes a while)"
status=0
# Packer resolves relative file sources against the working directory, and
# cleans the VM up on failure (its default), so a failed build leaves nothing.
cd "$here"
python3 "$here/watch-run.py" --timeout "$BUILD_TIMEOUT" --log "$CACHE/build.log" -- \
  "$PACKER" build -force -var "ipsw=$IPSW" \
  -var "guest_agent_tarball=$ARTIFACTS/tart-guest-agent-darwin-all.tar.gz" \
  -var "runner_tarball=$ARTIFACTS/actions-runner-osx-arm64-2.339.1.tar.gz" \
  "$here/base.pkr.hcl" || status=$?

if [ "$status" -ne 0 ]; then
  say "the build failed (status $status); the log is at $CACHE/build.log" >&2
  exit "$status"
fi

say "deleting the IPSW; a re-download is verified against the pinned sha256"
rm -f "$IPSW"
say "done: $("$TART" list | tail -1)"