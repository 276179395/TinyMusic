# Linux 打包

Linux 发布产物是 `.deb` 和 AppImage，目标架构为 x86_64。正式包在 Ubuntu 22.04 上构建，通过 `tauri.linux.conf.json` 固定只生成这两种包。

## 构建依赖

Ubuntu / Debian：

```bash
sudo apt-get update
sudo apt-get install -y \
  build-essential curl file libayatana-appindicator3-dev libfuse2 \
  libgtk-3-dev librsvg2-dev libssl-dev libwebkit2gtk-4.1-dev \
  libxdo-dev patchelf wget xdg-utils \
  gstreamer1.0-libav gstreamer1.0-plugins-base \
  gstreamer1.0-plugins-good gstreamer1.0-plugins-ugly
```

还需要 Node.js 22、pnpm 11 和 Rust stable。

## 构建

```bash
cd desktop
pnpm install
pnpm tauri build
```

产物位于：

```text
desktop/src-tauri/target/release/bundle/deb/*.deb
desktop/src-tauri/target/release/bundle/appimage/*.AppImage
```

也可以显式指定：

```bash
pnpm tauri build --bundles deb,appimage
```

## 运行时依赖

`.deb` 声明了 WebKitGTK、GTK 3、AppIndicator、xdg-utils 和 GStreamer 播放组件。AppImage 通过 `bundleMediaFramework` 打包 GStreamer，避免目标机器缺少 MP3、FLAC、AAC / M4A 解码器。

AppImage 需要 FUSE 2；没有 FUSE 的环境可以使用：

```bash
./TinyMusic_<版本>_amd64.AppImage --appimage-extract-and-run
```

## 数据目录

- AppImage：优先在 `.AppImage` 文件旁创建 `Music/`、`input/` 和 `theme/`，目录不可写时回退到 `~/.config/com.tinymusic.app/`。
- `.deb`：程序安装在 `/usr/bin`，用户目录不可写，音乐库和主题使用 `~/.config/com.tinymusic.app/`。
- 开发版：使用配置目录下的 `dev/`。

Linux 默认在关闭窗口时退出应用；需要常驻托盘的用户可在设置里主动开启。部分桌面环境需要额外安装 AppIndicator / StatusNotifier 扩展。

## 发布

`.github/workflows/release.yml` 会为标签 `v*` 同时构建 Windows x64 与 Linux x64；手动运行工作流时可选择同时构建 macOS。Linux 任务上传 `.deb`、AppImage、Updater 签名和 `latest.json`。
