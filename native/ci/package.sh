#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
(
  cd native/web
  node --version
  npm ci --no-audit --no-fund
  npm test
  npm run build
)
cargo build --manifest-path native/Cargo.toml --locked --release --features custom-protocol
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
app="$stage/Dueting Rust.app"
bin="$app/Contents/MacOS"
mkdir -p "$bin" "$app/Contents/Resources" out
cp native/Info.plist "$app/Contents"
cp mac/Dueting.icns "$app/Contents/Resources"
cp native/target/release/Dueting "$bin/Dueting"
cp native/.cached-asr/dueting-asr "$bin/dueting-asr"
plutil -lint "$app/Contents/Info.plist"
for exe in "$bin/Dueting" "$bin/dueting-asr"; do
  lipo "$exe" -verify_arch arm64
  otool -L "$exe"
  if otool -L "$exe" | tail -n +2 | grep -Ev '^[[:space:]]+(/usr/lib/|/System/Library/)'; then
    echo 'Unexpected external dependency'
    exit 1
  fi
done
codesign --force --timestamp=none --sign - "$bin/dueting-asr"
codesign --force --timestamp=none --sign - --entitlements native/Entitlements.plist "$app"
codesign --verify --deep --strict --verbose=2 "$app"
"$bin/Dueting" --self-test
if "$bin/dueting-asr" </dev/null > "$stage/invalid.json"; then exit 1; fi
grep -q '"error":' "$stage/invalid.json"
rm "$stage/invalid.json"
# Test the real WKWebView, embedded assets and the event/command bridge on a temporary profile.
python3 - "$bin/Dueting" <<'PY'
import sys,subprocess
p=subprocess.run([sys.argv[1],"--ui-test"],stdout=subprocess.PIPE,text=True,timeout=60,check=True)
print(p.stdout)
if "PASS: Tauri webview" not in p.stdout:
    raise SystemExit("The packaged UI did not dispatch boot")
PY
ln -s /Applications "$stage/Applications"
dmg="Dueting-Rust-2.0.0-arm64.dmg"
hdiutil create -ov -format UDZO -volname "Dueting Rust" -fs HFS+ -srcfolder "$stage" "out/$dmg"
hdiutil verify "out/$dmg"
(cd out && shasum -a 256 "$dmg" | tee SHA256SUMS.txt)
