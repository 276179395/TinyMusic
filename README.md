# TinyMusic

适用于 Windows、macOS 和 Linux 的桌面音乐播放器，支持播放自建 WebDAV 和 S3 兼容存储中的音乐。

**[源码](https://github.com/276179395/TinyMusic)** · **[问题反馈](https://github.com/276179395/TinyMusic/issues)** · **[上游官网](https://redcarl.github.io/TinyMusic/)**

## 连接 WebDAV

1. 在 WebDAV 服务中准备音乐根目录，例如 `TinyMusic`，在里面按歌单建立子目录。
2. 打开「设置 → 网盘」，选择 **WebDAV**，填写服务地址（例如 `https://nas.example.com/dav/`）、音乐根目录（例如 `TinyMusic`）、WebDAV 用户名和密码。
3. 点击「测试连接」，然后在「网盘」页打开歌单。服务地址已指向音乐根目录时，可以把「音乐根目录」留空。

```text
TinyMusic/
  通勤/
    歌手 - 歌名.flac
    歌手 - 歌名.lrc
    歌手 - 歌名.jpg
  喜欢/
```

同名歌词和封面可选。「喜欢」目录中的音频就是网盘收藏。WebDAV 使用 HTTP Basic 认证，有凭据的服务地址请使用 HTTPS。浏览、播放需要读取权限，创建、改名或删除网盘歌单需要相应的写入权限。

使用 S3 时，在同一处选择 **S3**，填写端点、桶名、区域和访问密钥。音乐前缀下同样按歌单分目录。

### 凭据与自动登录

TinyMusic 将 WebDAV 密码、S3 Access Key 和 Secret Key 保存在系统凭据存储中，启动时自动读取。Linux 需要可用且已解锁的 Secret Service 服务（例如 GNOME 钥匙串）。换电脑时，仅复制 `settings.json` 无法带走凭据，需要重新输入。

首次启动新版时，TinyMusic 会把旧配置中的明文凭据写入系统凭据存储，读回核对成功后才替换配置文件。若迁移失败，应用会提示并保留含明文的原文件。请确认钥匙串可用并解锁，再重启应用重试。

### S3 连接与上传故障

S3 歌单刷新失败时，网盘页会显示错误和上次成功读取的歌单名称、曲目数。缓存按连接、桶和前缀隔离，只供浏览，刷新成功后更新。首次读取就失败时只显示错误。若提示 HTTP 401 或 403，请检查凭据和访问权限。

S3 上传遇到 HTTP 413 时，播放器会尝试更小的分片，按 16、8、5 MiB 逐档尝试，只使用小于被拒请求的分片。若 5 MiB 分片仍被拒绝，请调大反向代理的请求体上限。

## 本地红心与网盘「喜欢」

- 点红心会把本地、WebDAV 或 S3 歌曲的引用保存在当前音乐库的「喜欢」中。点亮和取消红心都不会写入网盘，也不会删除原曲。需要离线听时请另外下载。
- 在 TinyMusic 内为网盘歌单改名，当前音乐库中的红心和播放队列会跟随已移动的歌曲。S3 只移动了一部分时，未移动的歌曲保留原路径。在其他客户端改名后，旧引用可能需要重新收藏。
- 网盘「喜欢」单独管理。要让多台设备看到同一份网盘收藏，请用网盘客户端管理该目录中的音频，再在 TinyMusic 中刷新网盘。

## 下载与离线播放

- 在「网盘」歌单中点单曲右侧的下载按钮，或点「下载全部」。WebDAV 和 S3 会把原始音频写入音乐库的 `Local/歌曲名/` 子目录，同时保存可用的同名歌词和封面。
- 下载完成后，在「下载记录」双击曲目即可离线播放。仍保存在磁盘上的旧下载也能继续播放。
- 在「本地」可多选「添加音乐文件」，也可用「添加文件夹」一次导入该文件夹及其所有子文件夹中的 MP3、FLAC、M4A、AAC、OGG 和 WAV。两个选择窗口都从 `input` 打开。导入会把原始音频和已有的同名歌词、封面复制到音乐库的 `Local/`，源文件保留在原处。
- Windows 安装包会在程序旁创建 `input`；macOS 安装后首次启动时在 `TinyMusic.app` 旁创建；Linux AppImage 在 `.AppImage` 旁创建。程序旁不可写时使用应用配置目录下的 `input`，开发版使用配置目录下的 `dev/input`。
- 「本地」显示音乐库 `Local/` 下的歌曲，打开时每秒刷新一次。点「本地」右侧的加号可新建收藏夹。每个收藏夹在音乐库根目录下有同名文件夹，其中每首歌曲的 `track.json` 引用 `Local/` 下的相对路径。收藏夹共用入库的音频副本。
- 音乐库默认使用软件旁边的 `Music/`。AppImage 会使用 `.AppImage` 所在目录；Windows、macOS 和 `.deb` 安装版目录不可写时使用应用配置目录下的 `Music/`。在「设置 → 下载」可打开另一音乐库，或把当前音乐库复制到空目录后切换。两种操作都保留旧目录。升级后会复制仍可读取的旧歌曲，并迁移可解析的本地收藏关系。

## 播放缓存

- 在线曲目实际播放覆盖三分之一后，应用在后台取回原文件和已有的同名歌词、封面。拖动跳过的部分和暂停时间不计入。
- 后台一次取回一首，切歌后已触发的任务可以继续。缓存任务不出现在下载记录里。
- 后台取回保存在独立缓存中。要让曲目进入「本地」，可手动下载，应用会优先复用完整缓存。
- 播放依次查找本地下载、完整缓存和网盘。手动下载命中缓存时可直接复用本地文件。
- 在「设置 → 播放缓存」选择目录，或确认后清空当前目录的缓存。清空会取消正在运行和排队的缓存任务，保留手动下载和其他文件。缓存不会自动清理。

## 音频格式识别

从 0.8.0 起，本地歌曲、已下载文件、播放缓存和 WebDAV／S3 流都会在播放前检查音频文件头。播放器根据识别出的格式选择解码方式。比如，扩展名为 `.flac` 的 MP3 仍按 MP3 播放和显示。

播放标签会显示已识别的格式。FLAC 文件头还能提供采样率和位深。M4A 文件按 MP4 容器交给系统 WebView，由它读取音轨并选择 AAC 或 ALAC 等解码器。网盘列表中的「无损」提示来自文件名，播放页则取自实际文件内容。

## 仓库结构

    desktop/                 桌面端（Svelte 5 + Tauri 2）
    desktop/crates/core      平台无关底座（WebDAV / S3 / 下载 / 流代理 / SQLite / ID3）
    desktop/crates/app       桌面业务层：AppState + dispatch
    desktop/crates/server    本地 HTTP API（桌面调试 / S3 桩）
    desktop/packages/shared  前端公共库（类型 / API 契约 / 队列 / 格式化 / 歌词 / EQ 预设）
    desktop/packages/theme   设计令牌单源（desktop/src/app.css）
    desktop/site             官网与隐私政策（GitHub Pages）
    desktop/tools            开发脚本
    desktop/docs             项目文档

一个 bug 只修一处：业务规则在 desktop/crates/app 或 desktop/packages/shared，窗口与命令入口只做适配。

---

## 能做什么

### 播放

- 悬浮播放器栏：随机、循环、音量、播放队列
- 全屏歌词页：逐行高亮，点任意一句从那里开始播
- 歌词、队列、歌曲详情都在右键菜单里
- 重开应用会恢复上次的曲目和进度，但不会突然出声

### 均衡器

- 10 段图形均衡，32 Hz – 16 kHz，实时作用于当前播放
- 内置平直、流行、摇滚、爵士、古典、电子、嘻哈、人声、原声、低音增强、高音增强、响度 12 种预设
- 前级增益、双击滑块归零，手动调整后自动记为「自定义」并保存

### 网盘（可选）

- 支持 WebDAV 以及 AWS S3、MinIO、Cloudflare R2 等 S3 兼容服务
- 每个歌单对应音乐根目录下的一个目录，可新建、重命名、排序、删除、整张播放
- 红心保存在当前音乐库，网盘「喜欢」目录可由连接同一网盘的设备共享

### 其他

- Windows / macOS 关闭窗口默认收进系统托盘，播放不中断；Linux 默认直接退出，可在设置里改为收进托盘（需要桌面环境支持 AppIndicator / StatusNotifier）
- 双击托盘图标可恢复并聚焦主窗口，右键打开托盘菜单
- 跟随系统的浅色 / 深色主题，也可以手动指定
- 「设置 → 外观」提供跟随系统、深色、浅色和自定义四种主题。选择「自定义」后可导入本地 CSS 主题包，或为应用外观选择纯色或本地图片背景。格式与示例见 [主题包指南](<desktop/docs/CSS 主题包.md>)
- 主题包可指定浅色或深色底板，当前底板会显示在「主题包」旁。星夜、樱花和 35 套 MusicFree 静态主题可从 [主题包下载页](https://github.com/276179395/TinyMusic/releases/tag/v0.7.9) 下载。
- 安装版默认把导入的原始 ZIP 保存在软件旁边的 `theme/`。软件目录无法写入时，使用应用配置目录下的 `theme/`。应用会复制此前保存在配置目录里的 ZIP，原包继续保留。
- 启动后自动检查 GitHub Release；发现新版可一键下载安装，也可打开 Release 手动下载
- 常用操作都能右键找到，不用记路径

---

## 下载与安装

本仓库的发布见 [GitHub Releases](https://github.com/276179395/TinyMusic/releases)。上游历史安装包见 [上游官网](https://redcarl.github.io/TinyMusic/)。

| 平台 | 要求 |
|---|---|
| Windows | Windows 10 / 11，64 位 |
| macOS | macOS 11 及以上，Apple 芯片或 Intel |
| Linux | Ubuntu 22.04+、Debian 12+ 等 x64 发行版；提供 `.deb` 与 AppImage |

Linux 安装：

```bash
sudo apt install ./TinyMusic_<版本>_amd64.deb

chmod +x TinyMusic_<版本>_amd64.AppImage
./TinyMusic_<版本>_amd64.AppImage
```

- macOS 13 以下（11 / 12）会自动改用**边框材质**：去掉毛玻璃、卡片换成实色 + 1px 边框，
  界面结构与新版完全一致。也可以在「设置 → 外观 → 玻璃材质」手动切换
- macOS 首次打开若提示「已损坏」，在 Finder 里右键选择「打开」即可（安装包没有做 Apple 公证）
- Windows 安装包暂未做代码签名，SmartScreen 若提示「未知发布者」，选择「仍要运行」
- Linux AppImage 自带 GStreamer 媒体组件；`.deb` 会安装相同的播放依赖。AppImage 需要系统提供 FUSE 2，无法使用时可通过 `--appimage-extract-and-run` 启动
- Linux 的托盘图标依赖桌面环境支持 AppIndicator / StatusNotifier；没有托盘对象时关闭窗口会直接退出，不会把窗口留在后台
- Linux 安装包未做 GPG 签名，请从本仓库的 GitHub Releases 下载

---

## 本地数据

应用把网盘连接信息、下载记录和歌单摘要保存在本机。音乐、同名附属文件和本地收藏夹引用保存在设置选定的音乐库目录。网盘收藏存放在自己配置的存储服务上。

## 免责声明

- 音频、封面、歌词的版权归各权利人所有。本软件仅供学习、研究与个人使用，**不得用于商业用途**，也不得用于传播或再分发相关内容。
- 使用本软件产生的任何后果由使用者自行承担。

## 更多

- 源码与问题反馈：<https://github.com/276179395/TinyMusic>
- 如果它好用，欢迎点个 Star。
- 给开发者看的技术细节在 [`desktop/docs/`](desktop/docs/)。

<details>
<summary>开发与构建</summary>

```bash
cd desktop
pnpm install
pnpm tauri dev          # 开发
pnpm tauri build        # 打包（Linux 生成 deb 和 AppImage）

cargo test -p tinymusic-core   # 协议层测试，不需要 Tauri
```

需要 Node.js、pnpm 和 Rust 工具链。Linux 构建依赖与打包细节见 [`desktop/docs/Linux 打包.md`](<desktop/docs/Linux 打包.md>)。

</details>
