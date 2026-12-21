#!/usr/bin/env python3
"""동일한 로컬 WAV의 KoASR 정리형과 발화 보존형 전사문을 비교합니다."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import wave

ASR = Path("/Applications/Dueting.app/Contents/MacOS/dueting-asr")
MODEL = Path.home() / "Library/Application Support/Dueting Rust/Models/koasr-nano-450m"
RATE = 16000
# The app normally validates this before invoking the sidecar.
WEIGHTS = "68f5f7a89aa8fb9c9075014e2d27032c2c989abaafe801183f0fc771eeee7379"


def plan(path):
    with wave.open(str(path), "rb") as wav:
        frames = wav.getnframes()
        if wav.getparams()[:3] != (1, 2, RATE) or not frames:
            raise ValueError("16 kHz 모노 16비트 PCM WAV를 선택하세요.")
        wav.setpos(frames - 1)
        if len(wav.readframes(1)) != 2:
            raise ValueError("WAV 파일이 끝까지 저장되지 않았습니다.")
    # Prefer the app's exact sample boundaries for a completed recording.
    session = path.with_name("session.json")
    if path.name == "audio.wav" and session.is_file():
        doc = json.loads(session.read_text(encoding="utf-8"))
        if isinstance(doc, dict) and doc.get("state") == "done" and doc.get("rows"):
            spans = [[round(r[k] * RATE) for k in ("start", "end")] for r in doc["rows"]]
            if not all(0 <= a < b <= frames and b - a <= 30 * RATE for a, b in spans):
                raise ValueError("기록의 구간과 WAV 길이를 확인하세요.")
            return frames, "session", spans
    step = 20 * RATE
    return frames, "fixed-20s", [[i, min(i + step, frames)] for i in range(0, frames, step)]


def compare(wav, engine, model, first):
    initial = wav.stat()
    frames, source, spans = plan(wav)
    with tempfile.TemporaryDirectory() as temp:
        env = dict(HOME=str(Path.home()), TMPDIR=temp, HF_HUB_OFFLINE="1", TOKENIZERS_PARALLELISM="false")
        caps = subprocess.run([engine, "--koasr-modes"], stdin=subprocess.DEVNULL,
                              capture_output=True, timeout=15, env=env)
        if caps.returncode or caps.stdout.strip() != b"clean verbatim":
            raise ValueError("두 모드를 지원하는 빌드 11 통합 전사 엔진이 필요합니다.")
        digest = hashlib.sha256()
        with (model / "model.safetensors").open("rb") as weights:
            for chunk in iter(lambda: weights.read(1024 * 1024), b""):
                digest.update(chunk)
        if digest.hexdigest() != WEIGHTS:
            raise ValueError("KoASR Nano 원본 가중치를 확인하세요.")
        rows = [{"start": a / RATE, "end": b / RATE} for a, b in spans]
        runs = []
        for mode in (first, "clean" if first == "verbatim" else "verbatim"):
            request = dict(engine="a", root=str(model), wav=str(wav), language="ko",
                           transcriptMode=mode, segments=spans)
            start = time.monotonic()
            result = subprocess.run([engine], input=json.dumps(request) + "\n", encoding="utf-8",
                                    capture_output=True, timeout=900 + frames / RATE * 10, env=env)
            elapsed = round((time.monotonic() - start) * 1000)
            lines = result.stdout.splitlines()
            after = wav.stat()
            if (initial.st_ino, initial.st_size, initial.st_mtime_ns) != (after.st_ino, after.st_size, after.st_mtime_ns):
                raise ValueError("비교 중 WAV가 변경됐습니다. 녹음 종료 후 다시 실행하세요.")
            if result.returncode or len(lines) != len(rows):
                raise ValueError(f"{mode} 전사를 끝내지 못했습니다. 모델과 메모리를 확인하세요.")
            for i, line in enumerate(lines):
                item = json.loads(line)
                if (not isinstance(item, dict) or item.get("index") != i
                        or not isinstance(item.get("text"), str)):
                    raise ValueError(f"{mode} 전사 결과의 순서와 형식을 확인하세요.")
                rows[i][mode] = item["text"]
            runs.append(dict(mode=mode, elapsedMs=elapsed, empty=sum(not r[mode].strip() for r in rows)))
    return dict(language="ko", duration=frames / RATE, segmentSource=source, runs=runs,
                different=sum(r["clean"] != r["verbatim"] for r in rows), rows=rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=(
        "완료한 Dueting 기록의 audio.wav는 저장된 구간을 사용합니다. 그 외 파일은 20초씩 나눕니다. "
        "시간에는 각 엔진의 모델 로드와 추론이 포함됩니다. 문장 차이 수는 정확도가 아닙니다. "
        "현재 폴더의 results에 JSON 파일을 만듭니다."))
    parser.add_argument("wav", type=Path, help="16 kHz 모노 16비트 PCM WAV")
    parser.add_argument("--engine", type=Path, default=ASR, help="빌드 11 dueting-asr 실행 파일")
    parser.add_argument("--model", type=Path, default=MODEL, help="koasr-nano-450m 폴더")
    parser.add_argument("--first", choices=("clean", "verbatim"), default="clean", help="먼저 실행할 모드")
    args = parser.parse_args()
    try:
        report = compare(args.wav.expanduser().resolve(), args.engine.expanduser().resolve(),
                         args.model.expanduser().resolve(), args.first)
        folder = Path.cwd() / "results"
        folder.mkdir(mode=0o700, exist_ok=True)
        with tempfile.NamedTemporaryFile("w", encoding="utf-8", dir=folder, prefix="koasr-",
                                         suffix=".json", delete=False) as out:
            json.dump(report, out, ensure_ascii=False, indent=2)
            out.write("\n")
    except (OSError, ValueError, KeyError, TypeError, wave.Error, EOFError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"비교 실패 · {error}\n")
    for run in report["runs"]:
        print(f"{run['mode']} · {run['elapsedMs']} ms · 빈 구간 {run['empty']}개")
    print(f"다른 문장 {report['different']}/{len(report['rows'])}구간 · {out.name}")


if __name__ == "__main__":
    main()
