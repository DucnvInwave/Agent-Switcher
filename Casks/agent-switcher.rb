# version/sha256 are updated by .github/workflows/release.yml.
cask "agent-switcher" do
  version "0.1.2"
  sha256 "2e165c37d1035b29a0dcc09d66a4a9fed07d251244d80df7059357795165a399"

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
