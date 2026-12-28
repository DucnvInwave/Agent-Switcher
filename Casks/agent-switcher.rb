# version/sha256 are updated by .github/workflows/release.yml.
cask "agent-switcher" do
  version "0.1.3"
  sha256 "18f1fcd73a341a3e7648dc6895e061d1e0bed73d509b137f45cdee6ffc38cdad"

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
