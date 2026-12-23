# The rill-macos-base image: one documented build of the macOS VM the
# ci:macos-local fallback clones per job (ri-qlh.170). Adapted from
# cirruslabs/macos-image-templates vanilla-sequoia.pkr.hcl at commit
# e3586db155306e699191a96a3bf367df38e6b010, minus Homebrew, Node, Ruby,
# Safari, Gatekeeper disabling and the Ansible updater; SIP stays on.
# Run it with build-base-image.sh, which fetches and verifies the pinned
# artifacts, checks the host limits and watches the build.

packer {
  required_plugins {
    tart = {
      version = "= 1.21.0"
      source  = "github.com/cirruslabs/tart"
    }
  }
}

variable "ipsw" {
  description = "local path to the verified macOS Sequoia restore IPSW"
  type        = string
}

variable "guest_agent_tarball" {
  description = "local path to the verified tart-guest-agent darwin tarball"
  type        = string
}

variable "runner_tarball" {
  description = "local path to the verified actions/runner osx-arm64 tarball"
  type        = string
}

source "tart-cli" "base" {
  from_ipsw    = var.ipsw
  vm_name      = "rill-macos-base"
  cpu_count    = 4
  memory_gb    = 8
  disk_size_gb = 50
  ssh_password = "admin"
  ssh_username = "admin"
  ssh_timeout  = "300s"

  # Copied verbatim from vanilla-sequoia.pkr.hcl at the pinned commit,
  # through the Sharing section's "Quit System Settings"; the upstream
  # Gatekeeper steps after it are omitted and SIP stays on.
  boot_command = [
    "<wait60s><spacebar>",
    "<wait30s>italiano<esc>english<enter>",
    "<wait30s><click 'Select Your Country or Region'><wait5s>united states<leftShiftOn><tab><leftShiftOff><spacebar>",
    "<wait10s><tab><tab><tab><spacebar><tab><tab><spacebar>",
    "<wait10s><leftShiftOn><tab><leftShiftOff><spacebar>",
    "<wait10s><leftShiftOn><tab><leftShiftOff><spacebar>",
    "<wait10s><leftShiftOn><tab><leftShiftOff><spacebar>",
    "<wait10s>Managed via Tart<tab>admin<tab>admin<tab>admin<tab><tab><spacebar><tab><tab><spacebar>",
    "<wait120s><leftAltOn><f5><leftAltOff>",
    "<wait10s><leftShiftOn><tab><leftShiftOff><spacebar>",
    "<wait10s><tab><spacebar>",
    "<wait10s><leftShiftOn><tab><leftShiftOff><spacebar>",
    "<wait10s><tab><spacebar>",
    "<wait10s><leftShiftOn><tab><leftShiftOff><spacebar>",
    "<wait10s><tab><spacebar>",
    "<wait10s><tab><tab>UTC<enter><leftShiftOn><tab><tab><leftShiftOff><spacebar>",
    "<wait10s><leftShiftOn><tab><leftShiftOff><spacebar>",
    "<wait10s><tab><spacebar>",
    "<wait10s><tab><spacebar><leftShiftOn><tab><leftShiftOff><spacebar>",
    "<wait10s><leftShiftOn><tab><leftShiftOff><spacebar>",
    "<wait10s><tab><spacebar>",
    "<wait10s><spacebar>",
    "<leftAltOn><f5><leftAltOff>",
    "<wait10s><leftAltOn><spacebar><leftAltOff>Terminal<enter>",
    "<wait10s>defaults write NSGlobalDomain AppleKeyboardUIMode -int 3<enter>",
    "<wait10s><leftAltOn>q<leftAltOff>",
    "<wait10s><leftAltOn><spacebar><leftAltOff>System Settings<enter>",
    "<wait10s><leftCtrlOn><f2><leftCtrlOff><right><right><right><down>Sharing<enter>",
    "<wait10s><tab><tab><tab><tab><tab><tab><tab><spacebar>",
    "<wait10s><tab><tab><tab><tab><tab><tab><tab><tab><tab><tab><tab><tab><spacebar>",
    "<wait10s><leftAltOn>q<leftAltOff>",
  ]

  # Upstream workaround: the Virtualization.Framework installation process
  # does not fully finish in time without it.
  create_grace_time = "30s"

  # Keep the recovery partition; softwareupdate needs it.
  recovery_partition = "keep"
}

build {
  sources = ["source.tart-cli.base"]

  # Base setup: passwordless sudo, auto-login, no screensaver, no sleep, no
  # screen lock: the guest agent runs in the user session, and a locked or
  # sleeping screen suspends it (the upstream template carries the same lines).
  provisioner "shell" {
    inline = [
      "echo admin | sudo -S sh -c \"mkdir -p /etc/sudoers.d/; echo 'admin ALL=(ALL) NOPASSWD: ALL' | EDITOR=tee visudo /etc/sudoers.d/admin-nopasswd\"",
      "echo '00000000: 1ced 3f4a bcbc ba2c caca 4e82' | sudo xxd -r - /etc/kcpassword",
      "sudo defaults write /Library/Preferences/com.apple.loginwindow autoLoginUser admin",
      "sudo defaults write /Library/Preferences/com.apple.screensaver loginWindowIdleTime 0",
      "defaults -currentHost write com.apple.screensaver idleTime 0",
      "sysadminctl -screenLock off -password admin",
      "sudo systemsetup -setsleep Off 2>/dev/null",
      "sudo systemsetup -setdisplaysleep Off 2>/dev/null",
    ]
  }

  # Command Line Tools 16.4, the build hosted macOS carries: pick that one
  # label out of the update list rather than installing every version listed.
  provisioner "shell" {
    inline = [
      "touch /tmp/.com.apple.dt.CommandLineTools.installondemand.in-progress",
      "label=$(softwareupdate --list 2>&1 | awk -F'Label: ' '/Command Line Tools for Xcode-16\\.4/ {print $2}' | grep -E '^Command Line Tools for Xcode-16\\.4([^0-9]|$)' | head -1)",
      "test -n \"$label\"",
      "softwareupdate --install \"$label\"",
      "rm /tmp/.com.apple.dt.CommandLineTools.installondemand.in-progress",
      "clang --version | head -1",
      "pkgutil --pkg-info com.apple.pkg.CLTools_Executables",
      "pkgutil --pkg-info com.apple.pkg.CLTools_Executables | grep -q 'version: 16.4'",
    ]
  }

  # The Tart guest agent, v0.16.0 (FSL-1.1-ALv2, like Tart itself), from the
  # verified tarball; the plists are committed under data/ with the binary
  # path adjusted away from Homebrew's.
  provisioner "file" {
    source      = var.guest_agent_tarball
    destination = "~/tart-guest-agent.tar.gz"
  }

  provisioner "file" {
    source      = "${path.root}/data/tart-guest-daemon.plist"
    destination = "~/tart-guest-daemon.plist"
  }

  provisioner "file" {
    source      = "${path.root}/data/tart-guest-agent.plist"
    destination = "~/tart-guest-agent.plist"
  }

  provisioner "shell" {
    inline = [
      "tar xzf ~/tart-guest-agent.tar.gz -C /tmp tart-guest-agent",
      # A fresh macOS guest has no /usr/local/bin; install fails in it.
      "sudo mkdir -p /usr/local/bin",
      "sudo install -m 0755 /tmp/tart-guest-agent /usr/local/bin/tart-guest-agent",
      "rm ~/tart-guest-agent.tar.gz /tmp/tart-guest-agent",
      "sudo mv ~/tart-guest-daemon.plist /Library/LaunchDaemons/org.cirruslabs.tart-guest-daemon.plist",
      "sudo chown root:wheel /Library/LaunchDaemons/org.cirruslabs.tart-guest-daemon.plist",
      "sudo chmod 0644 /Library/LaunchDaemons/org.cirruslabs.tart-guest-daemon.plist",
      "sudo mv ~/tart-guest-agent.plist /Library/LaunchAgents/org.cirruslabs.tart-guest-agent.plist",
      "sudo chown root:wheel /Library/LaunchAgents/org.cirruslabs.tart-guest-agent.plist",
      "sudo chmod 0644 /Library/LaunchAgents/org.cirruslabs.tart-guest-agent.plist",
    ]
  }

  # The GitHub Actions runner, v2.339.1 osx-arm64, from the verified
  # tarball: tools/macos_vm.py runs its run.sh with a just-in-time config
  # per job, so nothing is registered at build time.
  provisioner "file" {
    source      = var.runner_tarball
    destination = "~/actions-runner.tar.gz"
  }

  provisioner "shell" {
    inline = [
      "mkdir -p /Users/admin/actions-runner",
      "tar xzf ~/actions-runner.tar.gz -C /Users/admin/actions-runner",
      "rm ~/actions-runner.tar.gz",
      "sudo ln -s /Users/admin /Users/runner",
    ]
  }

  provisioner "shell" {
    inline = [
      "test -x /usr/local/bin/tart-guest-agent",
      "test -f /Users/admin/actions-runner/run.sh",
      "test -d /Users/runner",
      "ls /Library/LaunchDaemons/org.cirruslabs.tart-guest-daemon.plist",
    ]
  }
}