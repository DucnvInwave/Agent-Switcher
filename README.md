# Agent Switcher

<img src="src-tauri/icons/128x128.png" width="72" alt="">

Chuyển tài khoản Claude, Codex và Antigravity bằng một cú bấm, từ cửa sổ ứng dụng hoặc khay hệ thống. Chạy trên macOS và Windows.

Mỗi agent lưu được nhiều tài khoản, thuộc ba loại:

| Loại | Ví dụ |
| --- | --- |
| Tài khoản cá nhân | Claude Pro/Max, ChatGPT, Google, đăng nhập qua trình duyệt |
| API chính chủ | Key của Anthropic, OpenAI, Gemini |
| Proxy công ty | URL LLM proxy và key công ty cấp |

## Cài đặt

**macOS** (Apple Silicon và Intel):

```bash
curl -fsSL https://raw.githubusercontent.com/DucnvInwave/Agent-Switcher/main/install.sh | bash
```

Hoặc dùng Homebrew:

```bash
brew tap DucnvInwave/agent-switcher https://github.com/DucnvInwave/Agent-Switcher
brew install --cask agent-switcher
```

**Windows**: tải `-setup.exe` hoặc `.msi` ở trang [Releases](https://github.com/DucnvInwave/Agent-Switcher/releases). Ứng dụng chưa ký số nên SmartScreen có thể cảnh báo; chọn **More info → Run anyway**.

## Sử dụng

1. Lần đầu mở, ứng dụng tự lấy các tài khoản đang dùng trên máy.
2. Bấm **Thêm tài khoản** để thêm tài khoản khác. Đăng nhập Claude và Codex không làm mất tài khoản đang dùng.
3. Bấm **Dùng**, hoặc chọn tài khoản từ biểu tượng trên khay.
4. Mở phiên agent mới. Phiên đang chạy có thể vẫn giữ tài khoản cũ.

Đóng cửa sổ thì ứng dụng vẫn chạy ở khay và giải phóng phần giao diện khỏi bộ nhớ.

## Ứng dụng thay đổi những gì

| Agent | Nơi được ghi |
| --- | --- |
| Claude | Mục `env` trong `~/.claude/settings.json`, `~/.claude.json`, Keychain (macOS) hoặc `~/.claude/.credentials.json` (Windows) |
| Codex | `~/.codex/auth.json`, `~/.codex/config.toml` |
| Antigravity | Keychain hoặc Credential Manager, `~/.gemini/antigravity-cli/settings.json`; với API key: `~/.agent-switcher/env.sh` và một dòng trong `~/.zshrc` (macOS), biến môi trường người dùng (Windows) |

Các thiết lập khác trong những file này được giữ nguyên.

Tài khoản đã lưu nằm trong một file mã hoá (XChaCha20-Poly1305), khoá giải mã nằm trong Keychain hoặc Credential Manager. Riêng key của tài khoản **đang dùng** phải ghi dạng thường vào cấu hình của agent, vì agent đọc nó từ đó.

## Phát triển

Cần Node 22+ và Rust stable.

```bash
npm install
npm run tauri dev
cd src-tauri && cargo test
```

## Phát hành

Chỉ khi push tag `v*`, GitHub Actions mới build và tạo release:

```bash
scripts/bump-version.sh 0.2.0
git commit -am "Release v0.2.0" && git tag v0.2.0 && git push origin HEAD v0.2.0
```
