# 跨平台适配说明

本项目基于 Tauri 2，后端逻辑本身不依赖具体操作系统，Windows 支持仅在配置层做了低风险适配。

## 适配点

1. **数据目录**：状态持久化使用 `dirs::data_dir()`，各系统自动落到不同位置：
   - macOS：`~/Library/Application Support/com.sanshuil.stockbar-studio/`
   - Windows：`%APPDATA%\com.sanshuil.stockbar-studio\`（通常是 `C:\Users\<用户>\AppData\Roaming\`）
   - 该逻辑无需改动，迁移系统时数据不会自动同步。
2. **透明无边框窗口**：配置为 `transparent: true`、`decorations: false`、`alwaysOnTop: true`、`skipTaskbar: true`。Tauri 2 在 Windows 10/11 上支持透明窗口；Windows 10 上透明效果与毛玻璃观感可能弱于 macOS / Windows 11，属正常现象。
3. **图标**：`bundle.icon` 同时包含 PNG 与 `icons/icon.ico`（16/32/48/64/128/256 多尺寸），供 Windows 安装包与任务栏/资源管理器使用。
4. **打包目标**：`bundle.targets` 为 `["dmg", "nsis", "msi"]`。macOS 构建只产出 dmg，Windows 构建只产出 nsis/msi，互不干扰。
5. **免费数据源**：新浪 / 腾讯 / Yahoo Finance 的公开接口与操作系统无关，Windows 上同样可用，依旧受各接口的网络环境与反爬策略影响。
6. **Windows 前置条件**：需要 WebView2（Windows 11 自带，Windows 10 可能需要单独安装）、Rust 工具链；构建命令仍为 `cargo tauri build`。

## 已知限制

- **没有真正的系统菜单栏集成**：macOS 上的「菜单栏常驻」体验在 Windows 上由无边框悬浮窗（置顶、不显示任务栏图标）替代——Windows 没有对应的系统菜单栏概念。
- Windows 10 的透明 / 背景模糊效果受系统版本与显卡影响，可能退化为半透明纯色。
- 本地 macOS 无法交叉编译 Windows 安装包，NSIS/MSI 由 GitHub Actions 的 `windows-latest` runner 产出（见 `.github/workflows/release-windows.yml`）。
