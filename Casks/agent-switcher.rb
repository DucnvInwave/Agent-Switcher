# version/sha256 are updated by .github/workflows/release.yml.
cask "agent-switcher" do
  version "0.1.0"
  sha256 "609c4bb631cc47996740c6275433f86da82d5b469cbed66b78d2f06003df5e99"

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
