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
app="$stage/Dueting.app"
bin="$app/Contents/MacOS"
mkdir -p "$bin" "$app/Contents/Resources" out
xcrun swiftc -parse-as-library -swift-version 5 -O -target arm64-apple-macosx15.0 \
  -framework ScreenCaptureKit -framework AVFoundation -framework CoreMedia \
  native/ci/SystemAudio.swift -o "$bin/dueting-audio"
"$bin/dueting-audio" --self-test
cp native/Info.plist "$app/Contents"
cp mac/Dueting.icns "$app/Contents/Resources"
cp native/target/release/Dueting "$bin/Dueting"
cp native/.cached-asr/dueting-asr "$bin/dueting-asr"
test "$("$bin/dueting-asr" --koasr-modes </dev/null)" = "clean verbatim"
plutil -lint "$app/Contents/Info.plist"
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$app/Contents/Info.plist")" = "$(cat native/ci/build.txt)"
for exe in "$bin/Dueting" "$bin/dueting-asr" "$bin/dueting-audio"; do
  lipo "$exe" -verify_arch arm64
  otool -L "$exe"
  if otool -L "$exe" | tail -n +2 | grep -Ev '^[[:space:]]+(/usr/lib/|/System/Library/)'; then
    echo 'Unexpected external dependency'
    exit 1
  fi
done
sign=(--force --sign "${DUETING_SIGN_IDENTITY:--}")
if [[ -n "${DUETING_SIGN_IDENTITY:-}" ]]; then
  sign+=(--timestamp --options runtime)
else
  sign+=(--timestamp=none)
fi
codesign "${sign[@]}" "$bin/dueting-asr"
codesign "${sign[@]}" --entitlements native/Entitlements.plist "$bin/dueting-audio"
codesign "${sign[@]}" --entitlements native/Entitlements.plist "$app"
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
dmg="Dueting-2.0.0-arm64.dmg"
hdiutil create -ov -format UDZO -volname "Dueting" -fs HFS+ -srcfolder "$stage" "out/$dmg"
if [[ -n "${DUETING_NOTARY_PROFILE:-}" ]]; then
  : "${DUETING_SIGN_IDENTITY:?A Developer ID identity is required for notarization}"
  codesign "${sign[@]}" "out/$dmg"
  xcrun notarytool submit "out/$dmg" --keychain-profile "$DUETING_NOTARY_PROFILE" --wait
  xcrun stapler staple "out/$dmg"
  xcrun stapler validate "out/$dmg"
fi
hdiutil verify "out/$dmg"
(cd out && shasum -a 256 "$dmg" | tee SHA256SUMS.txt)
