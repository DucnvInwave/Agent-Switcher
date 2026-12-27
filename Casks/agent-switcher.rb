# version/sha256 are updated by .github/workflows/release.yml.
cask "agent-switcher" do
  version "0.1.1"
  sha256 "9f78384a0e9500caa366574e4c9d1b9bc94abb21009d2570ae6944ebf895904a"

  url "https://github.com/DucnvInwave/Agent-Switcher/releases/download/v#{version}/Agent.Switcher_#{version}_universal.dmg"
  name "Agent Switcher"
  desc "Switches Claude, Codex and Antigravity accounts from the menu bar"
  homepage "https://github.com/DucnvInwave/Agent-Switcher"

  auto_updates true
  depends_on :macos

  app "Agent Switcher.app"

  postflight_steps do
    run "/usr/bin/xattr", args: ["-dr", "com.apple.quarantine", "{{appdir}}/Agent Switcher.app"], must_succeed: false
  end

  zap trash: [
    "~/Library/Application Support/dev.agentswitcher.app",
    "~/Library/Caches/dev.agentswitcher.app",
    "~/Library/WebKit/dev.agentswitcher.app",
  ]
end
