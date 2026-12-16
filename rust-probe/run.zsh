#!/bin/zsh
emulate -L zsh
set -eu
if (( $# != 3 )); then
  print -u2 '사용법  ./run.zsh <Cohere 원본 폴더> <Qwen 원본 폴더> <녹음.wav>'
  exit 2
fi
bin="${0:A:h}/target/release/dueting-probe"
[[ -x "$bin" ]] || { print -u2 '이 폴더에서 cargo build --release를 먼저 실행하세요.'; exit 2; }
unset DUETING_API_KEY HF_TOKEN HUGGING_FACE_HUB_TOKEN
export HF_HUB_OFFLINE=1 CARGO_NET_OFFLINE=true
print -u2 '── Cohere Transcribe 2.0 · Q8 ──'
/usr/bin/time -l "$bin" cohere "$1" "$3"
print -u2 '── Qwen3-ASR 1.7B · Metal ──'
/usr/bin/time -l "$bin" qwen "$2" "$3"
