# Changelog

## 0.1.3 (28/12/2026)

### Tính năng mới

- Thêm nút **Changelog** ở góc dưới cửa sổ, mở trang này trên GitHub.

## 0.1.2 (28/12/2026)

### Thay đổi

- Đăng nhập Claude cá nhân nay do Claude Code tự quản lý. Ứng dụng không còn đọc, lưu hay ghi token Claude.ai, theo [quy định của Anthropic](https://code.claude.com/docs/en/legal-and-compliance).
- Danh sách Claude có một mục cố định là **Đăng nhập của Claude Code**. Bấm **Dùng** để tắt API key hoặc proxy và quay về tài khoản cá nhân.

### Đã gỡ

- Đăng nhập Claude từ trong ứng dụng. Hãy chạy `claude` rồi gõ `/login`.
- Lưu và chuyển giữa nhiều tài khoản Claude cá nhân. Nếu cần, hãy dùng [`CLAUDE_CONFIG_DIR`](https://code.claude.com/docs/en/authentication) của Claude Code.

### Sửa lỗi

- Chuyển tài khoản không còn xoá `CLAUDE_CODE_OAUTH_TOKEN` mà bạn tự đặt trong `settings.json`.

### Khi nâng cấp

- Lần đầu mở, ứng dụng tự xoá các token Claude mà bản cũ đã lưu. Đăng nhập hiện tại của Claude Code, API key, proxy và tài khoản Codex, Antigravity được giữ nguyên.
- Tài khoản Claude nào không phải tài khoản Claude Code đang đăng nhập sẽ cần đăng nhập lại.
- Không nên mở lại bản 0.1.1 trở về trước, vì các bản đó sẽ lưu token trở lại.

## 0.1.1 (27/12/2026)

### Sửa lỗi

- Nhận được tài khoản Google của các bản Antigravity CLI mới, vốn lưu đăng nhập ở một vị trí khác. Kiểu lưu cũ vẫn được hỗ trợ.

## 0.1.0 (26/12/2026)

Bản phát hành đầu tiên, cho macOS (Apple Silicon, Intel) và Windows.

- Chuyển tài khoản Claude, Codex và Antigravity CLI bằng một cú bấm, từ cửa sổ hoặc biểu tượng trên khay.
- Hỗ trợ tài khoản cá nhân, API key chính chủ và proxy công ty.
- Tự lấy các tài khoản đang dùng trên máy trong lần mở đầu tiên.
- Kiểm tra kết nối cho API key và proxy.
- Mã hoá thông tin tài khoản đã lưu.
- Giao diện kính trong suốt, chọn theme Tự động, Sáng hoặc Tối.
- Chạy ở khay hệ thống, có tuỳ chọn mở cùng máy tính.
- Tự kiểm tra và cài bản mới trong ứng dụng, có xác minh chữ ký.
