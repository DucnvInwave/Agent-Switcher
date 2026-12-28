# Agent Switcher

<img src="src-tauri/icons/128x128.png" width="72" alt="">

Chuyển tài khoản Claude, Codex và Antigravity bằng một cú bấm, từ cửa sổ ứng dụng hoặc khay hệ thống. Chạy trên macOS và Windows.

![Danh sách tài khoản Claude, tài khoản công ty đang được dùng](docs/dark.webp)

Chuyển nhanh ngay từ biểu tượng trên thanh menu:

![Menu trên thanh menu, đang mở danh sách tài khoản Claude](docs/menu.webp)

| Thêm proxy công ty | Giao diện sáng |
| --- | --- |
| ![Biểu mẫu thêm proxy công ty](docs/proxy.webp) | ![Danh sách tài khoản Codex ở giao diện sáng](docs/light.webp) |

<sub>Ảnh minh hoạ với dữ liệu mẫu. Nền thật là hiệu ứng kính của hệ thống, thay đổi theo hình nền máy bạn.</sub>

Mỗi agent có thể dùng ba loại tài khoản:

| Loại | Ví dụ |
| --- | --- |
| Tài khoản cá nhân | ChatGPT, Google (đăng nhập từ ứng dụng); Claude (đăng nhập trong Claude Code) |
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
2. Bấm **Thêm tài khoản** để thêm tài khoản khác. Đăng nhập Codex không làm mất tài khoản đang dùng.
3. Bấm **Dùng**, hoặc chọn tài khoản từ biểu tượng trên khay.
4. Mở phiên agent mới. Phiên đang chạy có thể vẫn giữ tài khoản cũ.

### Đăng nhập Claude cá nhân

Ứng dụng **không đọc, không lưu và không thực hiện** đăng nhập Claude.ai, theo [quy định của Anthropic](https://code.claude.com/docs/en/legal-and-compliance). Hãy chạy `claude` rồi gõ `/login`. Mục **Đăng nhập của Claude Code** chỉ tắt API key hoặc proxy, để Claude Code quay về đăng nhập đó.

Nếu cần nhiều tài khoản Claude, hãy dùng [`CLAUDE_CONFIG_DIR`](https://code.claude.com/docs/en/authentication) của Claude Code.

Đóng cửa sổ thì ứng dụng vẫn chạy ở khay và giải phóng phần giao diện khỏi bộ nhớ.

## Cập nhật

Ứng dụng tự kiểm tra bản mới khi mở và mỗi 6 giờ. Khi có, bấm **Cập nhật lên…** ở góc dưới cửa sổ hoặc trong menu khay: ứng dụng tự tải, kiểm tra chữ ký, thay bản cũ rồi mở lại. Tài khoản đã lưu được giữ nguyên.

## Ứng dụng thay đổi những gì

| Agent | Nơi được ghi |
| --- | --- |
| Claude | Mục `env` trong `~/.claude/settings.json`; khi dùng API key hoặc proxy: phần chấp nhận key trong `~/.claude.json` |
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

Bản cập nhật phải được ký. Thêm khoá riêng vào secret của repo một lần:

```bash
gh secret set TAURI_SIGNING_PRIVATE_KEY < ~/.tauri/agent-switcher.key
```

Hãy sao lưu khoá này và không commit nó: nếu mất, các bản đã cài sẽ không tự cập nhật được nữa.

Chỉ khi push tag `v*`, GitHub Actions mới build và tạo release:

```bash
scripts/bump-version.sh 0.2.0
git commit -am "Release v0.2.0" && git tag v0.2.0 && git push origin HEAD v0.2.0
```
