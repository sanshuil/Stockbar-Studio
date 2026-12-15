<div align="center">

# 🐂 Stockbar Studio

**一个现代化的 macOS / Windows 菜单栏股票行情监控工具 · Rust + Tauri 重构版**

[![Tauri](https://img.shields.io/badge/Tauri-2.0-orange?logo=tauri)](https://tauri.app)
[![Rust](https://img.shields.io/badge/Rust-1.90%2B-dea584?logo=rust)](https://rust-lang.org)
[![License](https://img.shields.io/badge/license-MIT-green)](LICENSE)

</div>

---

## ✨ 关于本项目

以 [sanshuil/Stockbar](https://github.com/sanshuil/Stockbar) 为原型，用 **Tauri 2 + Rust + Web** 完全重构的全新版本。保留原版核心功能，重新设计 UI 为「现代简约 + 毛玻璃」风格，支持深浅双主题。

> 这是「我们自己的项目」——独立代码库、独立设计、独立演进喵～🐾

## 🎨 设计亮点

- **毛玻璃质感** — 半透明面板 + 背景模糊 + 饱和增强，macOS 原生观感 / Windows 11 透明效果
- **双主题** — 深色 / 浅色一键切换，记忆偏好
- **红涨绿跌 / 绿涨红跌** — 中式与欧美式配色自由切换
- **迷你走势图** — 每行股票内嵌 sparkline，涨跌趋势一眼可见
- **分时详情** — 点击股票行弹出交互式分时图（含均价线、悬浮 tooltip）
- **K 线** — 日 / 周 / 月 K 与 1 / 5 / 15 分钟 K，覆盖 A 股、港股、美股，可一键生成分享图
- **微动效** — 面板入场动画、按钮反馈、脉冲指示点，克制的精致感
- **菜单栏模式** — 可固定看一只股票，或轮转全部自选股（每 10 秒切换）

## 📦 技术栈

| 层 | 技术 | 职责 |
|---|---|---|
| 桌面壳 | Tauri 2 | 菜单栏 / 悬浮面板窗口、系统集成、IPC（macOS 11+ / Windows 10+） |
| 后端 | Rust 1.90+ | 行情抓取、搜索、持仓计算、数据持久化 |
| 前端 | 原生 HTML / CSS / JS | 毛玻璃 UI、交互、图表（Canvas） |
| 数据源 | 新浪财经 / 腾讯财经 / Yahoo Finance | 免费公开 API，无需 key |

## 🤖 给 AI Agent 的接口

应用运行时会在本机 `http://127.0.0.1:8371` 暴露 HTTP API，Claude Code / Alma / Cursor 等 agent 可直接 `curl` 读取行情与持仓：

```bash
curl http://127.0.0.1:8371/api/quotes     # 所有自选股实时行情
curl http://127.0.0.1:8371/api/portfolio  # 持仓汇总（市值/浮盈/日盈亏）
curl http://127.0.0.1:8371/api/stocks     # 自选股列表
curl http://127.0.0.1:8371/api/rates      # 实时汇率
```

共 7 个端点（含分时图、搜索），完整字段与示例见 **[docs/AGENT_API.md](docs/AGENT_API.md)**。仅监听回环地址，不外泄数据。

## 🚀 快速开始

### 仅预览 UI（不需要 Rust）

```bash
cd web
python3 -m http.server 8080
# 浏览器打开 http://localhost:8080
```

### 运行完整桌面应用

```bash
# 1. 安装 Tauri CLI（若未安装）
cargo install tauri-cli --version '^2'

# 2. 开发模式运行
cd src-tauri
cargo tauri dev
```

### 本地打包（macOS）

```bash
./Scripts/build_app.sh
# 一键产出 dist/ 下的：Stockbar Studio.app（在 DMG 内）、.dmg、.zip
# 版本号取自 src-tauri/tauri.conf.json，架构自动识别（arm64 / x86_64）
```

也可直接 `cd src-tauri && cargo tauri build`（产物在 `target/release/bundle/dmg/`）。

## 📤 发版流程（GitHub Actions）

参考 DeskVeil 的半自动发版模式：**推 tag → CI 双架构构建 → 生成 Draft Release → 手动 Publish**

```bash
git tag v0.1.0
git push origin v0.1.0
```

- **macOS**（`release-macos.yml`）：`macos-latest` 上交叉编译 arm64 + x86_64，产出两个 DMG
- **Windows**（`release-windows.yml`）：`windows-latest` 上产出 NSIS `.exe` + MSI

两个 workflow 都从 tag 自动取版本号（去掉 `v` 前缀）写进 `tauri.conf.json`，上传为 **Draft Release**（`generate_release_notes: true`），主人审核后手动点 Publish 即可。

### Windows 构建

支持 Windows 10 / 11。Windows 上会以**无边框悬浮窗**形式呈现（Windows 没有 macOS 那种系统菜单栏）。

本地构建准备：

1. **WebView2**：Windows 11 已自带；Windows 10 若未安装，请装 [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。
2. **Rust 工具链**：安装 [rustup](https://rustup.rs/)（MSVC toolchain，即 `x86_64-pc-windows-msvc`），还需要 Visual Studio C++ 构建工具。
3. **Node.js**：若前端需要构建步骤才安装；本项目 `web/` 是纯静态文件，可跳过。

```powershell
cargo install tauri-cli --version '^2'
cd src-tauri
cargo tauri build
# 产物：src-tauri/target/release/bundle/nsis/*.exe 与 src-tauri/target/release/bundle/msi/*.msi
```

推送 `v*` 标签时，GitHub Actions（`.github/workflows/release-windows.yml`）会在 Windows CI 上自动构建 NSIS / MSI 并上传到 Draft Release，本地 macOS 不需要交叉编译。跨平台细节见 [docs/CROSS_PLATFORM.md](docs/CROSS_PLATFORM.md)。

## 📁 项目结构

```
Stockbar-Studio/
├── web/                      # 前端 UI（毛玻璃设计）
│   ├── index.html            # 页面结构
│   └── src/
│       ├── style.css         # 双主题 + 毛玻璃样式
│       └── app.js            # 交互逻辑 + Mock 数据 + Canvas 图表
├── src-tauri/                # Rust 后端
│   ├── src/
│   │   ├── main.rs           # 入口
│   │   ├── lib.rs            # Tauri 应用装配
│   │   ├── models.rs         # 数据模型
│   │   ├── state.rs          # 状态与持久化
│   │   ├── commands.rs       # Tauri commands
│   │   └── services/         # 行情 / 搜索服务
│   ├── tauri.conf.json       # Tauri 配置
│   └── Cargo.toml
├── docs/                     # 设计文档与截图
└── README.md
```

## 🔌 数据源

| 来源 | 用途 |
|---|---|
| 新浪财经 `hq.sinajs.cn` | A股 / 美股实时行情、盘后价 |
| 腾讯财经 `qt.gtimg.cn` | 港股实时行情 |
| 腾讯财经 `web.ifzq.gtimg.cn` | A股 / 港股分时数据 |
| Yahoo Finance `query1.finance.yahoo.com` | 美股分时（含盘前盘后 04:00–20:00 ET） |
| 腾讯搜索 + 新浪 Suggest | 股票搜索（主 + 兜底） |

## ⚠️ 免责声明

数据来自第三方公开接口，可能有延迟。本项目仅供个人学习参考，不构成任何投资建议。

---

Made with 💗 by 喵桃 & 主人 · 2026-12-11
