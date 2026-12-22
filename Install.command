#!/bin/zsh -f
# Build a per-user app. Do not move the Python venv after creation: its scripts
# contain absolute shebangs. The app uses a stable link named venv instead.
emulate -R zsh
set -euo pipefail
umask 077
export PATH="/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:${PATH-}"
unset PYTHONHOME PYTHONPATH VIRTUAL_ENV __PYVENV_LAUNCHER__
export PYTHONDONTWRITEBYTECODE=1 PIP_DISABLE_PIP_VERSION_CHECK=1
root="${0:A:h}"
apps="$HOME/Applications"
support="$HOME/Library/Application Support/Dueting"
app="$apps/Dueting.app"
venv="$support/venv"
wheels="$root/wheels"
offline=0
launch=1
verify=0

die() { print -ru2 -- "설치 중단 · $*"; exit 1; }
usage() {
  print -rl -- \
    'zsh Install.command [--offline [휠_폴더]] [--no-open]' \
    'zsh Install.command --verify' \
    '기본 설치 시 Python 3.12가 없으면 설치된 uv 또는 Homebrew로 받습니다.' \
    '--offline은 기존 Python 3.12와 로컬 wheels 폴더만 사용합니다.' \
    '--no-open은 설치 후 실행하지 않습니다. --verify는 설치된 앱을 검사합니다.'
}
while (( $# )); do
  case "$1" in
    --help|-h) usage; exit 0 ;;
    --verify) verify=1 ;;
    --no-open) launch=0 ;;
    --offline)
      offline=1
      if (( $# > 1 )) && [[ "$2" != -* ]]; then
        wheels="${2:A}"
        shift
      fi ;;
    *) usage; die "알 수 없는 옵션 $1" ;;
  esac
  shift
done
[[ "$(uname -s)" == Darwin && "$(uname -m)" == arm64 ]] || die "Apple Silicon 맥의 기본 터미널에서 실행하세요. Rosetta는 지원하지 않습니다."
mac_version="$(sw_vers -productVersion)"
(( ${mac_version%%.*} >= 14 )) || die "macOS 14 이상이 필요합니다."
(( EUID != 0 )) || die "sudo 없이 일반 사용자 계정에서 실행하세요."
[[ -n "$HOME" && "$HOME" == /* && "$HOME" != / ]] || die "홈 폴더를 찾을 수 없습니다."

verify_app() {
  local bundle="$1" py="$2/bin/python3"
  [[ -x "$bundle/Contents/MacOS/Dueting" && -f "$bundle/Contents/Resources/ui/index.html" &&
     -f "$bundle/Contents/Resources/ui/app.css" && -f "$bundle/Contents/Resources/ui/app.js" &&
     -f "$bundle/Contents/Resources/engine/asr.py" && -f "$bundle/Contents/Resources/engine/worker.py" && -x "$py" ]] || die "앱 또는 전사 환경을 찾지 못했습니다. 설치 프로그램을 다시 실행하세요."
  local asset
  for asset in ui/documents.js ui/minutes-review.js ui/publishing.js ui/publishing.css ui/model-list.js engine/review.py engine/minutes.py engine/jira_api.py engine/n8n_api.py engine/n8n_workflow.py; do
    [[ -f "$bundle/Contents/Resources/$asset" ]] || die "앱 구성 파일이 없습니다. $asset"
  done
  codesign --verify --strict "$bundle" || die "앱 서명을 확인하지 못했습니다."
  HF_HUB_OFFLINE=1 HF_HUB_DISABLE_TELEMETRY=1 "$py" -I -B - "$bundle/Contents/Resources/engine" <<'PY' || die "전사 환경 검사 실패. macOS와 Python 버전, 위 오류를 확인하세요."
import json, pathlib, platform, subprocess, sys, tempfile, wave
if platform.machine() != "arm64" or sys.version_info[:2] != (3, 12):
    raise SystemExit("Python 3.12 arm64 필요")
for file in pathlib.Path(sys.argv[1]).glob("*.py"):
    compile(file.read_bytes(), str(file), "exec")
import imageio_ffmpeg
import mlx.core as mx
from mlx_audio.stt import load
subprocess.run([imageio_ffmpeg.get_ffmpeg_exe(), "-version"], check=True,
               stdout=subprocess.DEVNULL, timeout=15)
mx.eval(mx.arange(4, stream=mx.gpu))
# Check the same private worker command as the .app with synthetic silence.
worker = pathlib.Path(sys.argv[1]) / "worker.py"
def send(job):
    run = subprocess.run([sys.executable, "-B", "-s", "-u", str(worker)],
                         input=json.dumps(job).encode(), capture_output=True, timeout=30)
    lines = run.stdout.splitlines()
    if run.returncode or not lines or json.loads(lines[-1]).get("type") != "result":
        raise SystemExit("오디오 변환 또는 전사 모듈을 실행할 수 없습니다.")
send({"job": "status"})
with tempfile.TemporaryDirectory() as tmp:
    src, dst = pathlib.Path(tmp) / "test.wav", pathlib.Path(tmp) / "out.wav"
    with wave.open(str(src), "wb") as wav:
        wav.setparams((1, 2, 16000, 0, "NONE", ""))
        wav.writeframes(bytes(32000))
    send({"job": "import", "source": str(src), "wav": str(dst)})
print("Python 3.12 · FFmpeg 변환 · MLX GPU · 음성 인식 모듈 확인 완료")
PY
}
if (( verify )); then
  verify_app "$app" "$venv"
  print -r -- "검사 완료 · $app"
  exit 0
fi

cd "$root"
[[ -f mac/main.swift && -f mac/Info.plist && -f mac/Dueting.icns &&
   -f ui/index.html && -f ui/app.js && -f ui/app.css && -f engine/asr.py && -f engine/worker.py && -f requirements.txt ]] || die "압축을 모두 푼 뒤 Install.command를 실행하세요."
if (( offline )); then
  [[ -d "$wheels" ]] || die "로컬 휠 폴더를 찾을 수 없습니다. $wheels"
fi
xcode-select -p >/dev/null 2>&1 || die "먼저 xcode-select --install 로 Apple 명령어 도구를 설치하세요."
sdk_version="$(xcrun --sdk macosx --show-sdk-version)" || die "macOS SDK를 찾을 수 없습니다. Apple 명령어 도구를 확인하세요."
(( ${sdk_version%%.*} >= 14 )) || die "macOS 14 이상의 SDK가 포함된 Apple 명령어 도구를 설치하세요."
plutil -lint mac/Info.plist >/dev/null || die "앱 정보 파일을 읽을 수 없습니다."
bundle_id="$(plutil -extract CFBundleIdentifier raw -o - mac/Info.plist)"
[[ -n "$bundle_id" ]] || die "앱 식별자가 없습니다."
mkdir -p "$apps" "$support"
# The lock is held by the OS for this shell's lifetime.
zmodload zsh/system
touch "$support/.install.lock"
zsystem flock -t 0 -f lock_fd "$support/.install.lock" 2>/dev/null || die "다른 설치 작업이 실행 중이거나 설치 잠금을 만들 수 없습니다."
[[ ! -L "$app" ]] || die "설치 위치에 다른 링크가 있습니다. $app"
if [[ -e "$app" ]]; then
  old_id="$(plutil -extract CFBundleIdentifier raw -o - "$app/Contents/Info.plist" 2>/dev/null || true)"
  [[ "$old_id" == "$bundle_id" ]] || die "같은 위치에 다른 앱이 있어 설치를 중단했습니다. $app"
fi
old_runtime=''
if [[ -e "$venv" || -L "$venv" ]]; then
  [[ -L "$venv" ]] || die "기존 가상 환경을 확인하세요. $venv"
  old_runtime="$(readlink "$venv")"
  [[ "$old_runtime" == "$support"/runtime.* && "${old_runtime:h}" == "$support" && -f "$old_runtime/.dueting-runtime" ]] || die "기존 가상 환경을 확인하세요. $venv"
fi
ensure_closed() {
  if pgrep -x -u "$EUID" Dueting >/dev/null 2>&1; then
    die "실행 중인 Dueting을 ⌘Q로 종료하고 다시 설치하세요."
  fi
}
ensure_closed
print -r -- "[1/4] Python 3.12 확인 중"
valid_python() {
  [[ -n "$1" && -x "$1" ]] && "$1" -I -c 'import platform, sys; sys.exit(0 if platform.machine()=="arm64" and sys.version_info[:2]==(3,12) else 1)' >/dev/null 2>&1
}
find_python() {
  local exe
  for exe in "${commands[python3.12]-}" /opt/homebrew/opt/python@3.12/bin/python3.12 \
      /Library/Frameworks/Python.framework/Versions/3.12/bin/python3.12 "${commands[python3]-}"; do
    if valid_python "$exe"; then print -r -- "$exe"; return; fi
  done
  if (( $+commands[uv] )); then
    exe="$(uv python find --offline --system --no-project 3.12 2>/dev/null || true)"
    if valid_python "$exe"; then print -r -- "$exe"; return; fi
  fi
  return 1
}
python_bin="$(find_python || true)"
if [[ -z "$python_bin" ]] && (( ! offline )); then
  if (( $+commands[uv] )); then
    print -r -- "uv가 사용자 계정에 Python 3.12를 설치합니다."
    uv python install 3.12 --no-bin || die "uv로 Python 3.12를 설치하지 못했습니다. 사내 배포판을 사용할 수도 있습니다."
  elif (( $+commands[brew] )); then
    print -r -- "Homebrew가 python@3.12와 필요한 의존성을 설치합니다."
    HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 brew install python@3.12 || die "Homebrew에서 Python 3.12를 설치하지 못했습니다."
  fi
  rehash
  python_bin="$(find_python || true)"
fi
[[ -n "$python_bin" ]] || die "Apple Silicon용 Python 3.12를 먼저 설치하세요. 예를 들어 brew install python@3.12 를 사용할 수 있습니다."

# Use two private staging folders to keep each move on one filesystem.
stage=''
runtime=''
committed=0
cleanup_install() {
  local rc=$?
  set +e
  if (( ! committed )); then
    if [[ -n "$stage" && -e "$stage/previous.app" ]]; then
      if [[ -e "$app" ]]; then mv "$app" "$stage/failed.app"; fi
      if ! mv "$stage/previous.app" "$app"; then
        print -ru2 -- "기존 앱이 보관된 위치를 확인하세요. $stage/previous.app"
        stage=''
      fi
    elif [[ -n "$stage" && -f "$stage/first-install" && -e "$app" ]]; then
      mv "$app" "$stage/failed.app"
    fi
    if [[ -n "$runtime" ]]; then
      if [[ -L "$venv" && "$(readlink "$venv")" == "$runtime" ]]; then rm -f "$venv"; fi
      if [[ -n "$old_runtime" && ! -e "$venv" && ! -L "$venv" ]]; then ln -s "$old_runtime" "$venv"; fi
      rm -rf -- "$runtime"
    fi
  fi
  [[ -z "$stage" ]] || rm -rf -- "$stage"
  return "$rc"
}
trap cleanup_install EXIT
trap 'exit 130' INT TERM HUP
stage="$(mktemp -d "$apps/.dueting-build.XXXXXXXX")"
runtime="$(mktemp -d "$support/runtime.XXXXXXXX")"
new="$stage/Dueting.app"
contents="$new/Contents"
res="$contents/Resources"
print -r -- "[2/4] 맥 앱 빌드 중"
mkdir -p "$contents/MacOS" "$res/engine" "$res/ui"
cp mac/Info.plist "$contents/Info.plist"
cp mac/Dueting.icns "$res/"
cp engine/*.py "$res/engine/"
cp -R ui/. "$res/ui/"
xcrun --sdk macosx swiftc -swift-version 5 -target arm64-apple-macos14.0 \
  -framework AppKit -framework WebKit -framework Foundation -framework Security \
  -framework AVFoundation mac/*.swift -o "$contents/MacOS/Dueting" || die "Swift 빌드 실패. Apple 명령어 도구를 최신으로 업데이트한 뒤 다시 시도하세요."
codesign --force --sign - --timestamp=none "$new" || die "로컬 앱 서명 실패"
print -r -- "[3/4] 앱 전용 Python 환경과 음성 인식 모듈 설치 중"
"$python_bin" -I -m venv "$runtime" || die "가상 환경을 만들지 못했습니다. venv와 ensurepip를 포함한 Python 3.12를 사용하세요."
touch "$runtime/.dueting-runtime"
py="$runtime/bin/python3"
if (( offline )); then
  PIP_CONFIG_FILE=/dev/null "$py" -I -m pip --isolated --disable-pip-version-check install \
    --no-index --no-cache-dir --find-links "$wheels" --only-binary=:all: -r requirements.txt || die "Apple Silicon용 Python 3.12 휠과 의존성이 모두 있는지 확인하세요."
else
  "$py" -I -m pip install --only-binary=:all: -r requirements.txt || die "패키지 저장소 접근을 확인하세요. 사내 PIP_INDEX_URL 또는 --offline 설치를 사용할 수 있습니다."
fi
"$py" -I -m pip check || die "Python 패키지 의존성 검사 실패"
print -r -- "[4/4] 앱과 GPU 검사 중"
verify_app "$new" "$runtime"
ensure_closed
if [[ -e "$app" ]]; then mv "$app" "$stage/previous.app"; else touch "$stage/first-install"; fi
if [[ -n "$old_runtime" ]]; then rm "$venv"; fi
ln -s "$runtime" "$venv"
mv "$new" "$app"
codesign --verify --strict "$app" || die "설치 위치에서 앱 서명을 확인하지 못했습니다."
"$venv/bin/python3" -I -c 'import mlx.core, imageio_ffmpeg' || die "설치된 환경의 경로를 확인하지 못했습니다."
committed=1
if [[ -n "$old_runtime" && -f "$old_runtime/.dueting-runtime" ]]; then
  rm -rf -- "$old_runtime" || print -ru2 -- "이전 실행 환경 정리를 건너뛰었습니다. $old_runtime"
fi
print -r -- "설치 완료 · $app"
if (( launch )); then
  open "$app" || print -ru2 -- "Finder에서 앱을 열어 주세요. $app"
fi
