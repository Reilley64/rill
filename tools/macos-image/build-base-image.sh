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
PACKER_URL="https://releases.hashicorp.com/packer/1.16.3/packer_1.16.3_darwin_arm64.zip"
PACKER_SHA256="ff6184d8c9c633c177d6b6e96965cf735fdfb797d9401d14ab0d7644850a2e08"
TART_URL="https://github.com/openai/tart/releases/download/2.43.0/tart.tar.gz"
TART_SHA256="5816bc7d7c292bea1255a0f6a394d3765b07fe776ed899cf8e8de4459a2c1411"
TART="$CACHE/tart.app/Contents/MacOS/tart"
PACKER="$CACHE/bin/packer"
BUILD_TIMEOUT="${BUILD_TIMEOUT:-14400}"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

say() { printf '%s %s\n' "$(date +%H:%M:%S)" "$*"; }

# Host limits, the same as the fallback script's start checks. The free-disk
# floor covers what this build adds: the IPSW when it must be downloaded and
# the image when it does not exist yet (an existing image is replaced first,
# so its space comes back).
load=$(sysctl -n vm.loadavg | awk '{print $2}')
awk "BEGIN {exit !($load <= 6)}" || { echo "refusing: host load $load is above 6" >&2; exit 2; }
free_pct=$(memory_pressure | sed -n 's/.*free percentage: \([0-9]*\)%.*/\1/p')
awk "BEGIN {exit !(${free_pct:-0} >= 25)}" || { echo "refusing: host free memory ${free_pct:-0}% is under 25%" >&2; exit 2; }
min_free_gb=37
[ -f "$IPSW" ] || min_free_gb=$((min_free_gb + 17))
"$TART" list 2>/dev/null | grep -q rill-macos-base || min_free_gb=$((min_free_gb + 25))
free_gb=$(python3 -c "import os; s=os.statvfs('/System/Volumes/Data'); print(s.f_bavail*s.f_frsize/1e9)")
awk "BEGIN {exit !($free_gb >= $min_free_gb)}" || { echo "refusing: $free_gb GB free is under the ${min_free_gb} GB this build needs" >&2; exit 2; }
pgrep -f com.apple.Virtualization.VirtualMachine >/dev/null && { echo "refusing: another macOS VM is running" >&2; exit 2; }

mkdir -p "$ARTIFACTS" "$CACHE/bin"

verify() { # path expected-sha
  echo "$2  $1" | shasum -a 256 -c - >/dev/null || { echo "checksum mismatch: $1" >&2; exit 3; }
}

fetch() { # url path sha
  if [ ! -f "$2" ]; then
    say "downloading $(basename "$2")"
    curl -sL --fail --retry 3 -o "$2.part" "$1" && mv "$2.part" "$2"
  fi
  verify "$2" "$3"
}

# The tools, fetched once into the user cache and verified against pinned
# checksums; neither needs a GitHub token or a Homebrew install.
if [ ! -x "$PACKER" ]; then
  say "fetching Packer 1.16.3"
  curl -sL --fail --retry 3 -o "$CACHE/bin/packer.zip" "$PACKER_URL"
  verify "$CACHE/bin/packer.zip" "$PACKER_SHA256"
  unzip -o -q "$CACHE/bin/packer.zip" -d "$CACHE/bin"
  rm -f "$CACHE/bin/packer.zip"
fi
if [ ! -x "$TART" ]; then
  say "fetching Tart 2.43.0"
  curl -sL --fail --retry 3 -o "$CACHE/tart.tar.gz" "$TART_URL"
  verify "$CACHE/tart.tar.gz" "$TART_SHA256"
  tar xzf "$CACHE/tart.tar.gz" -C "$CACHE"
  rm -f "$CACHE/tart.tar.gz"
fi

fetch "$IPSW_URL" "$IPSW" "$IPSW_SHA256"
fetch "$AGENT_URL" "$ARTIFACTS/tart-guest-agent-darwin-all.tar.gz" "$AGENT_SHA256"
fetch "$RUNNER_URL" "$ARTIFACTS/actions-runner-osx-arm64-2.339.1.tar.gz" "$RUNNER_SHA256"

# The Tart packer plugin, installed into Packer's own plugin directory by
# `packer init` when absent (the registry needs no GitHub token).
if ! compgen -G "$HOME/.config/packer/plugins/github.com/cirruslabs/tart/packer-plugin-tart*" >/dev/null; then
  "$PACKER" init "$here/base.pkr.hcl" || { echo "installing the Tart packer plugin failed" >&2; exit 4; }
fi

export PATH="$CACHE/tart.app/Contents/MacOS:$PATH"

# A rebuild replaces the existing image; the Tart plugin does not overwrite.
if "$TART" list 2>/dev/null | grep -q rill-macos-base; then
  say "replacing the existing rill-macos-base image"
  "$TART" delete rill-macos-base || { echo "deleting the old image failed" >&2; exit 4; }
fi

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