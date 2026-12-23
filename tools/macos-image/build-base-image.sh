#!/bin/bash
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
PACKER_PLUGIN_URL="https://github.com/cirruslabs/packer-plugin-tart/releases/download/v1.21.0/packer-plugin-tart_v1.21.0_x5.0_darwin_arm64.zip"
PACKER_PLUGIN_SHA256="4a34ca87b5403629da5ca4938e94eea5bf32805faf034a211835625b637d4e76"
TART_URL="https://github.com/openai/tart/releases/download/2.43.0/tart.tar.gz"
TART_SHA256="5816bc7d7c292bea1255a0f6a394d3765b07fe776ed899cf8e8de4459a2c1411"
TART="$CACHE/tart.app/Contents/MacOS/tart"
PACKER="$CACHE/bin/packer"
PACKER_PLUGINS="$CACHE/packer-plugins"
BUILD_TIMEOUT="${BUILD_TIMEOUT:-14400}"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

say() { printf '%s %s\n' "$(date +%H:%M:%S)" "$*"; }

mkdir -p "$ARTIFACTS" "$CACHE/bin" "$PACKER_PLUGINS"

verify() {
  echo "$2  $1" | shasum -a 256 -c - >/dev/null
}

fetch() {
  if [ ! -f "$2" ] || ! verify "$2" "$3"; then
    rm -f "$2"
    say "downloading $(basename "$2")"
    curl -sL --fail --retry 3 --speed-limit 1024 --speed-time 60 -o "$2.part" "$1" && mv "$2.part" "$2"
  fi
  verify "$2" "$3" || { echo "checksum mismatch: $2" >&2; exit 3; }
}

fetch "$PACKER_URL" "$CACHE/bin/packer.zip" "$PACKER_SHA256"
unzip -o -q "$CACHE/bin/packer.zip" -d "$CACHE/bin"
fetch "$TART_URL" "$CACHE/tart.tar.gz" "$TART_SHA256"
tar xzf "$CACHE/tart.tar.gz" -C "$CACHE"
fetch "$PACKER_PLUGIN_URL" "$CACHE/bin/packer-plugin.zip" "$PACKER_PLUGIN_SHA256"
unzip -o -q "$CACHE/bin/packer-plugin.zip" -d "$PACKER_PLUGINS"
"$PACKER" plugins install --path \
  "$PACKER_PLUGINS/packer-plugin-tart_v1.21.0_x5.0_darwin_arm64" github.com/cirruslabs/tart \
  || { echo "installing the verified Tart packer plugin failed" >&2; exit 4; }

BASE_FREE_GB=37
IPSW_FREE_GB=17
IMAGE_FREE_GB=25
load=$(sysctl -n vm.loadavg | awk '{print $2}')
awk "BEGIN {exit !($load <= 6)}" || { echo "refusing: host load $load is above 6" >&2; exit 2; }
free_pct=$(memory_pressure | sed -n 's/.*free percentage: \([0-9]*\)%.*/\1/p')
awk "BEGIN {exit !(${free_pct:-0} >= 25)}" || { echo "refusing: host free memory ${free_pct:-0}% is under 25%" >&2; exit 2; }
min_free_gb=$BASE_FREE_GB
[ -f "$IPSW" ] || min_free_gb=$((min_free_gb + IPSW_FREE_GB))
tart_vms=$("$TART" list --quiet 2>/dev/null || true)
awk '$0 == "rill-macos-base" {found=1} END {exit !found}' <<< "$tart_vms" || min_free_gb=$((min_free_gb + IMAGE_FREE_GB))
free_gb=$(python3 -c "import os; s=os.statvfs('/System/Volumes/Data'); print(s.f_bavail*s.f_frsize/1e9)")
awk "BEGIN {exit !($free_gb >= $min_free_gb)}" || { echo "refusing: $free_gb GB free is under the ${min_free_gb} GB this build needs" >&2; exit 2; }
pgrep -f com.apple.Virtualization.VirtualMachine >/dev/null && { echo "refusing: another macOS VM is running" >&2; exit 2; }

fetch "$IPSW_URL" "$IPSW" "$IPSW_SHA256"
fetch "$AGENT_URL" "$ARTIFACTS/tart-guest-agent-darwin-all.tar.gz" "$AGENT_SHA256"
fetch "$RUNNER_URL" "$ARTIFACTS/actions-runner-osx-arm64-2.339.1.tar.gz" "$RUNNER_SHA256"

export PATH="$CACHE/tart.app/Contents/MacOS:$PATH"

if awk '$0 == "rill-macos-base" {found=1} END {exit !found}' <<< "$("$TART" list --quiet 2>/dev/null || true)"; then
  say "replacing the existing rill-macos-base image"
  "$TART" delete rill-macos-base || { echo "deleting the old image failed" >&2; exit 4; }
fi

say "building rill-macos-base (this installs macOS into a VM; it takes a while)"
status=0
watch_pid=""
stopping=0
forward_signal() {
  # Bash defers traps while a foreground child runs, so the watcher is a
  # background job: wait returns when a signal arrives and the trap forwards
  # it, so a kill of this shell alone still stops the watcher and Packer. A
  # signal landing before the watcher is started is recorded here and
  # forwarded once watch_pid exists.
  stopping=1
  if [ -n "$watch_pid" ]; then
    kill -TERM "$watch_pid" 2>/dev/null || true
  fi
}
trap forward_signal INT TERM HUP

python3 "$here/watch-run.py" --timeout "$BUILD_TIMEOUT" --log "$CACHE/build.log" -- \
  "$PACKER" build -force -var "ipsw=$IPSW" \
  -var "guest_agent_tarball=$ARTIFACTS/tart-guest-agent-darwin-all.tar.gz" \
  -var "runner_tarball=$ARTIFACTS/actions-runner-osx-arm64-2.339.1.tar.gz" \
  "$here/base.pkr.hcl" &
watch_pid=$!
if [ "$stopping" = 1 ]; then
  kill -TERM "$watch_pid" 2>/dev/null || true
fi
while :; do
  status=0
  wait "$watch_pid" || status=$?
  # wait returns when the trap fires even though the watcher still runs;
  # keep waiting until it has really exited.
  if ! kill -0 "$watch_pid" 2>/dev/null; then
    break
  fi
done
# From here the half-built VM must be removed whatever else arrives.
trap '' INT TERM HUP

if [ "$status" -ne 0 ]; then
  # A failed or stopped build can leave a half-built VM behind; it is never a
  # usable image, and the next run rebuilds from scratch. The delete comes
  # before the report: a dead stderr must not skip it.
  "$TART" stop rill-macos-base >/dev/null 2>&1 || true
  "$TART" delete rill-macos-base >/dev/null 2>&1 || true
  say "the build failed (status $status); the log is at $CACHE/build.log" >&2
  exit "$status"
fi

say "deleting the IPSW; a re-download is verified against the pinned sha256"
rm -f "$IPSW"
say "done: $("$TART" list | tail -1)"
