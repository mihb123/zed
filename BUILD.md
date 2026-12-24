# Build và cài đặt bản Zed custom

Hướng dẫn cho repo https://github.com/mihb123/zed (dựa trên Zed 1.25.2, kênh `stable`).

| OS | Build ở đâu | Lệnh chính | Kết quả | Tình trạng |
| --- | --- | --- | --- | --- |
| Linux, qua VPS | VPS, trong container | `script/vps/run install` | `~/.local/zed-custom/` | Đã chạy thật |
| Linux, tại máy | Máy Linux | `script/install-linux` | `~/.local/zed.app/` | Chưa chạy thử với bản custom |
| macOS | Máy Mac | `script/bundle-mac` | file `.dmg` | Chưa chạy thử với bản custom |
| Windows | Máy Windows | `script/bundle-windows.ps1` | file cài `.exe` | Chưa chạy thử với bản custom |

Mỗi OS phải build trên chính OS đó; các script ở đây không build chéo.

## Đọc trước khi build

**Luôn đặt `ZED_UPDATE_EXPLANATION` khi build trên macOS và Windows.** Bản này dùng kênh `stable`, nên thiếu biến đó thì app sẽ tự cập nhật và **thay bản custom bằng bản Zed chính thức**. Hai script Linux đã đặt sẵn. Biến này được nhúng lúc biên dịch, đặt sau khi build không có tác dụng.

**Bản custom dùng chung định danh với Zed chính thức.** Hai bản không cài song song được, và dùng chung cấu hình lẫn dữ liệu.

**Chuẩn bị chung cho mọi OS:**

- Git và [rustup](https://rustup.rs). Đúng phiên bản Rust sẽ tự tải theo `rust-toolchain.toml`.
- Có mạng: lần đầu cần tải thư viện và công cụ tạo giấy phép (`cargo-about`).
- Ổ đĩa trống khoảng 50 GB. Thư mục `target` trên VPS hiện chiếm 48 GB, gồm cả bản debug lẫn release.
- Không đặt biến `RUSTFLAGS`: nó ghi đè cấu hình trong `.cargo/config.toml` và làm hỏng build.

Lấy mã nguồn:

```sh
git clone https://github.com/mihb123/zed.git
cd zed
```

Các thay đổi custom phải được commit và push thì máy khác clone về mới có.

## Linux

### Cách 1: build trên VPS, cài về máy (khuyên dùng)

Cần: `rsync`, `ssh`; host `vps` trong `~/.ssh/config` đăng nhập được bằng khoá; VPS có `podman`. Không cần cài thư viện build vào máy.

```sh
script/vps/run install          # build, tải về, cài và kích hoạt; số phiên bản tự tăng
script/vps/run install 1.2.0    # tự chọn số phiên bản
```

Đóng hẳn Zed đang chạy rồi mở lại để dùng bản mới.

```sh
script/vps/run list             # các bản đã cài
script/vps/run use 1.0.0        # quay về bản cũ
script/vps/run uninstall        # gỡ khỏi menu và PATH, vẫn giữ các bản đã build
```

Lệnh mở app: `zeditor` hoặc `zed-custom`. Mặc định script dùng 40 nhân và 80 GB RAM; VPS khác thì chỉnh:

```sh
ZED_BUILD_HOST=may-khac JOBS=8 MEMORY=24g script/vps/run install
```

### Cách 2: build ngay trên máy

```sh
script/linux            # cài thư viện hệ thống, cần sudo
script/install-linux    # build release và cài vào ~/.local
```

- **Arch/Omarchy:** `script/linux` chạy `pacman -Syu`, tức là **nâng cấp cả hệ thống**. Không muốn vậy thì tự cài các gói liệt kê trong file đó.
- App nằm ở `~/.local/zed.app`, lệnh mở là `~/.local/bin/zed`. Nếu gõ `zed` không thấy, thêm `~/.local/bin` vào `PATH`.
- Cách này ghi đè mục Zed trong menu do cách 1 tạo. Lấy lại bằng `script/vps/run use <phiên bản>`.

### Cài sang máy Linux khác

Cách 2 còn tạo gói `target/release/zed-linux-x86_64.tar.gz` (máy ARM: `aarch64`). Chép gói đó và `script/install.sh` sang máy kia rồi chạy:

```sh
ZED_BUNDLE_PATH="$PWD/zed-linux-x86_64.tar.gz" sh install.sh
```

Máy đích cần glibc bằng hoặc mới hơn máy build. Muốn chạy trên nhiều distro thì build trên bản cũ nhất cần hỗ trợ.

### Gỡ bản cài bằng cách 2

```sh
rm -rf ~/.local/zed.app ~/.local/bin/zed ~/.local/share/applications/dev.zed.Zed.desktop
```

Đừng dùng `script/uninstall.sh` nếu vẫn còn bản cài bằng cách 1: script đó không nhận ra `~/.local/zed-custom` nên xoá luôn dữ liệu trong `~/.local/share/zed`.

## macOS

### Chuẩn bị

1. Cài Xcode từ App Store, mở một lần để nó cài thành phần cho macOS.
2. Cài [Homebrew](https://brew.sh) rồi chạy:

```sh
sudo xcode-select --switch /Applications/Xcode.app/Contents/Developer
sudo xcodebuild -license accept
brew install cmake node
```

Node cần cho bước đóng gói `.dmg`.

### Build

```sh
export ZED_UPDATE_EXPLANATION="Bản custom, cập nhật bằng cách build lại từ repo."
export ZED_CUSTOM_VERSION="1.0.0"
script/bundle-mac
```

`ZED_CUSTOM_VERSION` là số hiện trong hộp thoại About, có thể bỏ. Script tự nhận chip của máy; muốn chỉ định thì thêm `aarch64-apple-darwin` (Apple Silicon) hoặc `x86_64-apple-darwin` (Intel).

Kết quả: `target/aarch64-apple-darwin/release/Zed-aarch64.dmg`, máy Intel là `target/x86_64-apple-darwin/release/Zed-x86_64.dmg`.

Đừng thêm cờ `-i`: ở chế độ release, script cài xong app rồi báo lỗi ở bước tạo `.dmg`, vì app đã bị chuyển đi.

### Cài đặt

1. Thoát Zed nếu đang mở.
2. Mở file `.dmg`, kéo **Zed** vào **Applications**, chọn Replace nếu được hỏi.
3. Muốn có lệnh `zed` trong terminal:

```sh
mkdir -p ~/.local/bin
ln -sf /Applications/Zed.app/Contents/MacOS/cli ~/.local/bin/zed
```

App không có chữ ký của Apple. Nếu chép `.dmg` sang Mac khác và bị chặn mở, chạy:

```sh
xattr -dr com.apple.quarantine /Applications/Zed.app
```

Chỉ làm vậy với file do chính bạn build.

**Gỡ:** xoá `/Applications/Zed.app` và `~/.local/bin/zed`.

## Windows

### Chuẩn bị

Script đóng gói ghi cứng đường dẫn, nên cần đúng các bản sau và cài ở vị trí mặc định:

| Công cụ | Ghi chú |
| --- | --- |
| Visual Studio **2022 Community** | Chọn "Desktop development with C++", thêm `MSVC v143 C++ x64/x86 build tools` và `MSVC v143 Spectre-mitigated libs` |
| Windows 11 SDK **10.0.26100** | Chọn trong Visual Studio Installer |
| [Inno Setup **6**](https://jrsoftware.org/isdl.php) | Tạo file cài `.exe` |
| [PowerShell 7](https://aka.ms/powershell) (`pwsh`) | PowerShell 5 có sẵn trong Windows không chạy được script |
| [CMake](https://cmake.org/download) | Phải có trong `PATH` |

Bật đường dẫn dài, chạy một lần bằng PowerShell quyền Administrator rồi khởi động lại máy:

```powershell
git config --system core.longpaths true
New-ItemProperty -Path "HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem" -Name "LongPathsEnabled" -Value 1 -PropertyType DWORD -Force
```

Nên clone vào đường dẫn ngắn, ví dụ `C:\src\zed`.

### Build

Mở **PowerShell 7** trong thư mục repo:

```powershell
$env:ZED_UPDATE_EXPLANATION = "Bản custom, cập nhật bằng cách build lại từ repo."
$env:ZED_CUSTOM_VERSION = "1.0.0"
pwsh -ExecutionPolicy Bypass -File script/bundle-windows.ps1
```

Kết quả: `target\Zed-x86_64.exe`. Máy ARM là `target\Zed-aarch64.exe`.

Đừng thêm cờ `-Install`: script tìm sai tên file cài nên bước đó báo lỗi. Hãy tự mở file `.exe`.

### Cài đặt

1. Đóng Zed nếu đang mở.
2. Chạy `target\Zed-x86_64.exe`. Bộ cài chỉ cài cho user hiện tại, không cần quyền Administrator.
3. Giữ tuỳ chọn thêm vào `PATH` nếu muốn gõ `zed` trong terminal.

File chưa ký số nên SmartScreen có thể cảnh báo: chọn **More info**, rồi **Run anyway**. Trên Windows 11, mục "Open with Zed" ở menu chuột phải có thể không xuất hiện, vì phần đó cũng cần chữ ký.

**Gỡ:** Settings, Apps, Installed apps, Zed, Uninstall.

### Chỉ muốn chạy thử, không tạo bộ cài

Không cần Inno Setup:

```powershell
cargo run --release -p zed
```

## Bật giao diện giống Antigravity

Theme `Antigravity Dark`, bộ icon `Symbols`, icon và trạng thái git trên tab, layout Source Control đều đi kèm app nhưng không bật sẵn. Trên máy mới, mở Settings (JSON) và thêm:

```json
{
  "theme": {
    "mode": "system",
    "light": "One Light",
    "dark": "Antigravity Dark"
  },
  "icon_theme": "Symbols",
  "tabs": {
    "file_icons": true,
    "git_status": true
  },
  "colorize_brackets": true,
  "git_panel": {
    "layout": "source_control",
    "dock": "left"
  }
}
```

File cấu hình: `~/.config/zed/settings.json` trên Linux và macOS, `%APPDATA%\Zed\settings.json` trên Windows.

## Lỗi thường gặp

| Lỗi | Cách xử lý |
| --- | --- |
| `Unset RUSTFLAGS and CARGO_ENCODED_RUSTFLAGS` | `unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS` rồi chạy lại |
| Linux: `requires LLD 12 or newer` | Cài `lld` mới hơn, hoặc trỏ tới nó: `LLD=/usr/bin/ld.lld-18 script/install-linux` |
| macOS: `unable to find utility "metal"` | Chạy lại lệnh `xcode-select --switch` ở trên. Với macOS 26: `xcodebuild -downloadComponent MetalToolchain` |
| Windows: `path too long` | Bật đường dẫn dài như trên, khởi động lại máy |
| Windows: `Selected RC path` rồi `cannot find the path` | Đặt `ZED_RC_TOOLKIT_PATH` thành `C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64` |
| Báo thư viện dùng `unstable features` | `cargo clean` rồi build lại |

Tài liệu gốc của Zed: [Linux](docs/src/development/linux.md), [macOS](docs/src/development/macos.md), [Windows](docs/src/development/windows.md).
