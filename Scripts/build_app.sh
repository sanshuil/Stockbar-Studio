#!/usr/bin/env bash
set -euo pipefail

# Stockbar Studio 本地打包脚本（参考 DeskVeil 的 Scripts/build_app.sh）
# 产物：Stockbar Studio.app + DMG + ZIP（当前架构，arm64 或 x86_64）

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
APP_NAME="Stockbar Studio"
SRC_DIR="$ROOT_DIR/src-tauri"
BUNDLE_DIR="$SRC_DIR/target/release/bundle"
DIST_DIR="$ROOT_DIR/dist"

cd "$ROOT_DIR"

# macOS 上若存在 CI 环境变量会导致 tauri-cli 参数解析报错（--ci 收到 1），本地构建时清掉
unset CI || true

echo "==> 检查 Tauri CLI"
if ! cargo tauri --version >/dev/null 2>&1; then
  echo "错误：未安装 Tauri CLI，请先运行：cargo install tauri-cli --version '^2'"
  exit 1
fi

echo "==> 读取版本号"
VERSION="$(python3 -c "import json; print(json.load(open('$SRC_DIR/tauri.conf.json'))['version'])")"
ARCH="$(uname -m)"
echo "版本: $VERSION · 架构: $ARCH"

echo "==> 构建 Tauri 应用（Release）"
(cd "$SRC_DIR" && cargo tauri build)

DMG_SRC="$(find "$BUNDLE_DIR/dmg" -name '*.dmg' | head -1)"
APP_SRC="$(find "$BUNDLE_DIR/macos" -name '*.app' -maxdepth 1 2>/dev/null | head -1 || true)"

mkdir -p "$DIST_DIR"
DMG_OUT="$DIST_DIR/${APP_NAME}-${VERSION}-${ARCH}.dmg"
ZIP_OUT="$DIST_DIR/${APP_NAME}-${VERSION}-${ARCH}.zip"

cp "$DMG_SRC" "$DMG_OUT"

# tauri build 结束后会清理 macos 目录里的 .app，需要重新从 DMG 里取 app 打 ZIP
echo "==> 生成 ZIP"
STAGING="$(mktemp -d)"
hdiutil attach "$DMG_OUT" -nobrowse -quiet
VOLUME="/Volumes/${APP_NAME}"
if [ -d "$VOLUME" ]; then
  cp -R "$VOLUME/${APP_NAME}.app" "$STAGING/"
  ditto -c -k --sequesterRsrc --keepParent "$STAGING/${APP_NAME}.app" "$ZIP_OUT"
  hdiutil detach "$VOLUME" -quiet
else
  echo "警告：未找到挂载卷 $VOLUME，跳过 ZIP"
fi
rm -rf "$STAGING"

echo "==> 完成"
ls -lh "$DMG_OUT" "$ZIP_OUT" 2>/dev/null || true
echo "DMG: $DMG_OUT"
echo "ZIP: $ZIP_OUT"
