#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_PATH="$ROOT/src-tauri/target/release/bundle/macos/KnowTrace.app"
OUTPUT_DMG=""
KEEP_BUILD_APP=0

for argument in "$@"; do
  if [[ "$argument" == "--keep-build-app" ]]; then
    KEEP_BUILD_APP=1
  elif [[ -z "$OUTPUT_DMG" ]]; then
    OUTPUT_DMG="$argument"
  else
    echo "用法：scripts/package-macos.sh [DMG 输出路径] [--keep-build-app]" >&2
    exit 2
  fi
done

for command_name in pnpm codesign ditto hdiutil plutil python3; do
  if ! command -v "$command_name" >/dev/null 2>&1; then
    echo "缺少打包命令：$command_name" >&2
    exit 1
  fi
done

VERSION="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["version"])' "$ROOT/src-tauri/tauri.conf.json")"
PACKAGE_VERSION="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["version"])' "$ROOT/package.json")"
CARGO_VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$ROOT/src-tauri/Cargo.toml" | head -n 1)"
if [[ "$VERSION" != "$PACKAGE_VERSION" || "$VERSION" != "$CARGO_VERSION" ]]; then
  echo "版本不一致，请核对 package.json、src-tauri/Cargo.toml 和 tauri.conf.json" >&2
  exit 1
fi

ARCHITECTURE="$(uname -m)"
if [[ -z "$OUTPUT_DMG" ]]; then
  OUTPUT_DIRECTORY="$ROOT/../安装包"
  mkdir -p "$OUTPUT_DIRECTORY"
  OUTPUT_DMG="$OUTPUT_DIRECTORY/KnowTrace-WeKnora_${VERSION}_local_$(date +%Y%m%d_%H%M%S)_${ARCHITECTURE}.dmg"
fi
if [[ "$OUTPUT_DMG" != /* ]]; then
  OUTPUT_DMG="$PWD/$OUTPUT_DMG"
fi
mkdir -p "$(dirname "$OUTPUT_DMG")"
OUTPUT_DMG="$(cd "$(dirname "$OUTPUT_DMG")" && pwd)/$(basename "$OUTPUT_DMG")"
if [[ -e "$OUTPUT_DMG" ]]; then
  echo "输出文件已存在，为避免覆盖请另选路径：$OUTPUT_DMG" >&2
  exit 1
fi

TEMP_DIRECTORY="$(mktemp -d "${TMPDIR:-/tmp}/knowtrace-package.XXXXXX")"
PACKAGE_DIRECTORY="$TEMP_DIRECTORY/package"
MOUNT_DIRECTORY="$TEMP_DIRECTORY/mount"
MOUNTED=0
mkdir -p "$PACKAGE_DIRECTORY" "$MOUNT_DIRECTORY"

cleanup() {
  if [[ "$MOUNTED" == 1 ]]; then
    hdiutil detach "$MOUNT_DIRECTORY" -quiet || true
  fi
  rm -rf "$TEMP_DIRECTORY"
}
trap cleanup EXIT

cd "$ROOT"
echo "开始构建 KnowTrace $VERSION ($ARCHITECTURE)"
pnpm desktop build --bundles app -- --locked

if [[ ! -d "$APP_PATH" ]]; then
  echo "未找到 Tauri 应用产物：$APP_PATH" >&2
  exit 1
fi

codesign --force --deep --sign - "$APP_PATH"
codesign --verify --deep --strict "$APP_PATH"
ditto "$APP_PATH" "$PACKAGE_DIRECTORY/KnowTrace.app"
ln -s /Applications "$PACKAGE_DIRECTORY/Applications"

echo "正在生成 DMG：$OUTPUT_DMG"
hdiutil create -quiet -srcfolder "$PACKAGE_DIRECTORY" -volname "KnowTrace $VERSION" -format UDZO "$OUTPUT_DMG"
hdiutil verify -quiet "$OUTPUT_DMG"
hdiutil attach -readonly -nobrowse -mountpoint "$MOUNT_DIRECTORY" "$OUTPUT_DMG" >/dev/null
MOUNTED=1

MOUNTED_APP="$MOUNT_DIRECTORY/KnowTrace.app"
codesign --verify --deep --strict "$MOUNTED_APP"
MOUNTED_VERSION="$(plutil -extract CFBundleShortVersionString raw "$MOUNTED_APP/Contents/Info.plist")"
if [[ "$MOUNTED_VERSION" != "$VERSION" ]]; then
  echo "DMG 中的版本不匹配，预期 $VERSION，实际 $MOUNTED_VERSION" >&2
  exit 1
fi

if [[ "$KEEP_BUILD_APP" == 0 && "$APP_PATH" == "$ROOT/src-tauri/target/release/bundle/macos/KnowTrace.app" ]]; then
  rm -rf "$APP_PATH"
  echo "已清理构建目录中的中间应用，避免 Spotlight 将它作为第二个应用显示。"
fi

echo "打包和校验完成，版本 $MOUNTED_VERSION"
echo "安装包：$OUTPUT_DMG"
echo "签名为本机临时签名，供本机安装验证使用。"
