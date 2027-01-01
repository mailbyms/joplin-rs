#!/usr/bin/env bash
# 将 cargo build --release -p joplin-gpui 的二进制打包为 macOS .app 与 .dmg
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/target/release/joplin-rs"
APP_NAME="Joplin RS"
BUNDLE_ID="app.joplinrs.desktop"
VERSION="$(grep -m1 '^version = "' "$ROOT/Cargo.toml" | cut -d'"' -f2)"
OUT_DIR="$ROOT/target/release"
APP="$OUT_DIR/bundle/macos/$APP_NAME.app"
DMG="$OUT_DIR/Joplin-RS-$VERSION.dmg"

# 签名身份：默认 ad-hoc（"-"，无需证书）；CI 通过 workflow 的 CODESIGN_IDENTITY 传入，
# 需要正式分发时可在本地/CI 改为 Developer ID 身份再加公证
SIGN_IDENTITY="${CODESIGN_IDENTITY:--}"

TMP_ICONS=""
STAGING=""
trap '[[ -n "$TMP_ICONS" ]] && rm -rf "$TMP_ICONS"; [[ -n "$STAGING" ]] && rm -rf "$STAGING"' EXIT

if [[ ! -x "$BIN" ]]; then
  echo "未找到 $BIN，请先运行: cargo build --release -p joplin-gpui" >&2
  exit 1
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/joplin-rs"
chmod +x "$APP/Contents/MacOS/joplin-rs"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# 图标：优先项目内的 icns，其次旧 Tauri 版遗留的 icns，最后从 icon.png 生成
ICON_DEST="$APP/Contents/Resources/$APP_NAME.icns"
LEGACY_ICNS="$ROOT/src-tauri/target/release/bundle/macos/$APP_NAME.app/Contents/Resources/$APP_NAME.icns"
ICON_PNG="$ROOT/crates/joplin-gpui/assets/icon.png"
if [[ -f "$ROOT/crates/joplin-gpui/assets/icon.icns" ]]; then
  cp "$ROOT/crates/joplin-gpui/assets/icon.icns" "$ICON_DEST"
elif [[ -f "$LEGACY_ICNS" ]]; then
  cp "$LEGACY_ICNS" "$ICON_DEST"
else
  TMP_ICONS="$(mktemp -d)"
  ICONSET="$TMP_ICONS/AppIcon.iconset"
  mkdir -p "$ICONSET"
  for s in 16 32 128 256 512; do
    d=$((s * 2))
    sips -z "$s" "$s" "$ICON_PNG" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
    sips -z "$d" "$d" "$ICON_PNG" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
  done
  if ! iconutil -c icns "$ICONSET" -o "$ICON_DEST"; then
    echo "iconutil 生成 icns 失败，iconset 内容：" >&2
    ls -la "$ICONSET" >&2
    for f in "$ICONSET"/*.png; do
      sips -g pixelWidth -g pixelHeight "$f" >&2 || true
    done
    exit 1
  fi
fi

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>zh_CN</string>
	<key>CFBundleDisplayName</key>
	<string>$APP_NAME</string>
	<key>CFBundleExecutable</key>
	<string>joplin-rs</string>
	<key>CFBundleIconFile</key>
	<string>$APP_NAME.icns</string>
	<key>CFBundleIdentifier</key>
	<string>$BUNDLE_ID</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>$APP_NAME</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$VERSION</string>
	<key>CFBundleVersion</key>
	<string>$VERSION</string>
	<key>LSMinimumSystemVersion</key>
	<string>11.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSPrincipalClass</key>
	<string>NSApplication</string>
</dict>
</plist>
EOF

# 签名前清掉可能从构建/下载带入的扩展属性，避免签名后属性变化导致校验失败
xattr -cr "$APP" 2>/dev/null || true

# ad-hoc 签名（默认 "-"）：--deep 覆盖 bundle 内所有可执行代码，--identifier 固定 bundle id；
# 正式分发需换 Developer ID 并用 notarytool 公证，否则首次打开仍会被 Gatekeeper 拦截
codesign --force --deep --sign "$SIGN_IDENTITY" --identifier "$BUNDLE_ID" "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"

# 在 dmg 中提供 Applications 快捷方式，便于拖拽安装
# 用 ditto 而不是 cp -R 复制，保留权限、符号链接与扩展属性，避免复制时破坏已签名 bundle
STAGING="$(mktemp -d)"
ditto "$APP" "$STAGING/$APP_NAME.app"
ln -s /Applications "$STAGING/Applications"

# GitHub macOS runner 上 hdiutil create 偶发 "Resource busy"（actions/runner-images#7522），失败后重试
for attempt in 1 2 3 4 5; do
  if hdiutil create -volname "$APP_NAME" -srcfolder "$STAGING" -ov -format UDZO "$DMG"; then
    break
  fi
  rm -f "$DMG"
  if [[ "$attempt" -eq 5 ]]; then
    echo "hdiutil create 连续 5 次失败" >&2
    exit 1
  fi
  echo "hdiutil create 第 $attempt 次失败，2 秒后重试…" >&2
  sleep 2
done

# 对 dmg 本身也做 ad-hoc 签名，避免分发后磁盘映像校验失败
codesign --force --sign "$SIGN_IDENTITY" "$DMG"
codesign --verify --verbose=2 "$DMG"

echo "已生成: $DMG"
