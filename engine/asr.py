"""Local, sequential MLX inference. Only prepare() may fetch model files."""

from __future__ import annotations

import gc
import json
import os
import re
import wave
from dataclasses import dataclass
from pathlib import Path

_RATE = 16_000
_BLOCK = 320  # 20 ms
_DEFAULT = Path.home() / "Library" / "Application Support" / "Dueting" / "Models"


class AsrError(ValueError):
    """A message safe to display without paths, audio content or credentials."""


@dataclass(frozen=True)
class _Model:
    name: str
    revision: str
    weight_bytes: int
    label: str
    kind: str


_COHERE = _Model("cohere-transcribe-2.0-8bit", "062c60e1cbad7fdb2591235b569fb8ba6b709f8b",
                 2_567_665_059, "Cohere Transcribe 2.0", "cohere_asr_v2")
_COHERE_LIGHT = _Model("cohere-transcribe-2.0-nano-8bit", "a672c2ff33b580749bd81473b4526a1a0b021e9f",
                       564_756_357, "Cohere Transcribe 2.0 Nano", "cohere_asr_v2")
_QWEN = _Model("Qwen3-ASR-0.6B-8bit", "89e96d92ba34aca20b3e29fb10cc284097d1219f",
               1_006_229_426, "Qwen3-ASR 0.6B", "qwen3_asr")
_QWEN_HIGH = _Model("Qwen3-ASR-1.7B-8bit", "a8379a2e2f9e313c9292cdf1af4055ab56d50d55",
                    2_463_307_541, "Qwen3-ASR 1.7B", "qwen3_asr")


def _models(opts):
    quality = opts.get("quality")
    return {"a": _COHERE_LIGHT if quality == "light" else _COHERE,
            "b": _QWEN_HIGH if quality == "high" else _QWEN}


def _folder(opts, model):
    return Path(opts.get("models") or _DEFAULT).expanduser().absolute() / model.name


def _ready(folder, model):
    """Cheap structural check. Hugging Face finalizes downloads by renaming partials."""
    try:
        if (folder / "model.safetensors").stat().st_size != model.weight_bytes:
            return False
        if len(list(folder.glob("*.safetensors"))) != 1:
            return False
        if model.kind == "cohere_asr_v2":
            processor, required = "processor_config.json", ["tokenizer.json"]
        else:
            processor, required = "preprocessor_config.json", ["merges.txt", "vocab.json"]
        if not all((folder / name).stat().st_size > 0 for name in required):
            return False
        # Only built-in tokenizer classes. Qwen's MLX hook requests trust_remote_code.
        for name in ("config.json", "tokenizer_config.json", processor):
            obj = json.loads((folder / name).read_text(encoding="utf-8"))
            if not isinstance(obj, dict) or "auto_map" in obj:
                return False
            if name == "config.json" and obj.get("model_type") != model.kind:
                return False
        return True
    except (OSError, ValueError, RecursionError):
        return False


def status(opts: dict) -> dict:
    return {k: _ready(_folder(opts, m), m) for k, m in _models(opts).items()}


def _progress(emit, stage, fraction):
    emit({"type": "progress", "stage": stage, "progress": fraction})


def _warning(emit, message):
    emit({"type": "warning", "message": message})


def _download(folder, model, slot, emit):
    os.environ["HF_HUB_DISABLE_TELEMETRY"] = "1"
    # Prefer the Hub's resumable HTTPS path for systems behind corporate proxies.
    os.environ.setdefault("HF_HUB_DISABLE_XET", "1")
    from huggingface_hub import snapshot_download
    from tqdm.auto import tqdm

    class Download(tqdm):
        last_percent = 0

        def update(self, n=1):
            result = super().update(n)
            # Use bytes written, not a sum of both transfer and reconstruction bars.
            if self.unit == "B" and self.desc.startswith("Reconstruct"):
                percent = min(99, int(self.n * 100 / model.weight_bytes))
                if percent > self.last_percent:
                    self.last_percent = percent
                    _progress(emit, f"{model.label} 다운로드 중 · {percent}%", (slot + percent / 100) / 2)
            return result

    snapshot_download(
        repo_id="mlx-community/" + model.name, revision=model.revision,
        local_dir=folder, token=False, max_workers=3, tqdm_class=Download,
        allow_patterns=["*.json", "merges.txt", "model.safetensors"],
    )


def prepare(opts: dict, emit):
    """Provision public, pinned snapshots. Existing complete folders require no network."""
    failed = []
    for i, model in enumerate(_models(opts).values()):
        folder = _folder(opts, model)
        if _ready(folder, model):
            continue
        _progress(emit, f"{model.label} 다운로드 중 ({model.weight_bytes / 1e9:.2f} GB)", i / 2)
        try:
            _download(folder, model, i, emit)
        except Exception:
            # HTTP exceptions can contain temporary signed URLs.
            pass
        if not _ready(folder, model):
            failed.append(model.label)
    if failed:
        raise AsrError(f"{', '.join(failed)} 준비 실패. Hugging Face 접속, 저장 공간, 모델 폴더를 확인하세요.")
    _progress(emit, "두 모델 준비 완료", 1.0)


def _intervals(source):
    """Compute shared, non-overlapping sample offsets using a 20 ms RMS envelope."""
    import numpy as np

    if (source.getnchannels(), source.getsampwidth(), source.getframerate()) != (1, 2, _RATE):
        raise AsrError("16 kHz 모노 PCM 16비트 WAV 파일이 필요합니다.")
    # Only the envelope, not the entire recording, stays in memory.
    pieces, count = [], 0
    while data := source.readframes(30 * _RATE):
        samples = np.frombuffer(data, dtype="<i2").astype(np.float32)
        count += len(samples)
        if len(samples) % _BLOCK:
            samples = np.pad(samples, (0, -len(samples) % _BLOCK))
        pieces.append(np.sqrt(np.mean(samples.reshape(-1, _BLOCK) ** 2, axis=1)))
    if not count or count != source.getnframes():
        raise AsrError("녹음 파일이 비어 있거나 일부가 손상되었습니다.")
    rms = np.concatenate(pieces)
    # This is silence trimming, not a voice classifier. Prefer keeping quiet words.
    active = np.flatnonzero(rms >= 6)
    if not active.size:
        raise AsrError("소리가 너무 작거나 무음입니다. 입력 장치와 녹음 레벨을 확인하세요.")
    # Preserve 240 ms of context either side of long (> 1.5 s) near-silent gaps.
    groups = np.split(active, np.flatnonzero(np.diff(active) > 75) + 1)
    energy = np.convolve(rms**2, np.ones(8) / 8, mode="same")
    spans = []
    for group in groups:
        # A one/two-frame impulse isolated by long silence is commonly a mic click.
        if group[-1] - group[0] < 2:
            continue
        left, right = max(0, int(group[0]) - 12), min(len(rms), int(group[-1]) + 13)
        while right - left > 27 * 50:
            # Favor a 160 ms pause near 19 s. Leave >= 5 s in the following chunk.
            candidates = np.arange(left + 12 * 50, min(left + 26 * 50, right - 5 * 50) + 1)
            score = 10 * np.log10(1 + energy[candidates]) + 0.01 * abs(candidates - left - 19 * 50)
            cut = int(candidates[score.argmin()])
            spans.append((left * _BLOCK, cut * _BLOCK))
            left = cut
        spans.append((left * _BLOCK, min(count, right * _BLOCK)))
    if not spans:
        raise AsrError("지속되는 소리를 찾지 못했습니다. 입력 장치를 확인하세요.")
    return spans


def _terms(glossary):
    # Leave sufficient decoder context for the actual speech. Whole terms only.
    if isinstance(glossary, str):
        glossary = re.split(r"[,\n]", glossary)
    terms = []
    for item in glossary or []:
        term = str(item).strip()
        if not term or term in terms or "<|" in term or "|>" in term:
            continue
        if len(", ".join(terms + [term]).encode()) <= 120:
            terms.append(term)
    return terms


def _load(folder):
    from mlx_audio.stt import load

    # A Path instance bypasses repo-ID resolution in mlx_audio.stt.utils.load_model.
    return load(folder)


def _release():
    gc.collect()
    try:
        import mlx.core as mx

        mx.clear_cache()
    except (ImportError, RuntimeError):
        pass


def _recognize(model, key, audio, language, terms):
    if key == "a":
        out = model.generate(
            audio, language=language, transcript_mode="clean", sample_rate=_RATE,
            max_tokens=512, word_timestamps=False, verbose=False,
        )
    else:
        out = model.generate(
            audio, language={"ko": "Korean", "en": "English", "auto": None}[language],
            temperature=0.0, max_tokens=512, hotwords=terms, verbose=False,
        )
    return out.text.strip()


def transcribe(wav: str, opts: dict, emit) -> list[dict]:
    """Run in a dedicated worker process. Its offline settings last until worker exit."""
    os.environ.update(HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1",
                      HF_HUB_DISABLE_TELEMETRY="1", TOKENIZERS_PARALLELISM="false")
    import numpy as np

    ready = status(opts)
    if not any(ready.values()):
        raise AsrError("설정에서 모델을 준비하거나 오프라인 모델 폴더를 선택하세요.")
    language = opts.get("language", "ko")
    if language not in ("ko", "en", "auto"):
        raise AsrError("전사 언어를 확인하세요.")
    terms = _terms(opts.get("glossary"))
    _progress(emit, "오디오의 무음 구간 분석 중", 0.0)
    try:
        with wave.open(str(wav), "rb") as source:
            spans = _intervals(source)
    except (OSError, EOFError, wave.Error):
        raise AsrError("오디오를 분석할 수 없습니다. 파일을 다시 확인하세요.") from None
    rows = [dict(id=i, start=lo / _RATE, end=hi / _RATE, a="", b="")
            for i, (lo, hi) in enumerate(spans)]
    n, completed = len(rows), 0
    for k, (key, spec) in enumerate(_models(opts).items()):
        if not ready[key]:
            _warning(emit, f"{spec.label} 모델이 준비되지 않아 전사 한 건만 제공합니다.")
            continue
        _progress(emit, spec.label + " 불러오는 중", k / 2)
        model = None
        try:
            try:
                model = _load(_folder(opts, spec))
            except Exception as exc:
                _warning(emit, f"{spec.label} 로드 실패 ({type(exc).__name__}). 설치와 모델 폴더를 확인하세요.")
                continue
            errors = 0
            with wave.open(str(wav), "rb") as source:
                for i, (lo, hi) in enumerate(spans):
                    source.setpos(lo)
                    audio = np.frombuffer(source.readframes(hi - lo), dtype="<i2").astype(np.float32)
                    audio /= 32768.0
                    if len(audio) < _RATE:
                        audio = np.pad(audio, (0, _RATE - len(audio)))
                    try:
                        rows[i][key] = _recognize(model, key, audio, language, terms)
                        errors = 0
                    except Exception as exc:
                        errors += 1
                        _warning(emit, f"{spec.label} {i + 1}번 구간 인식 실패 ({type(exc).__name__}).")
                        if errors >= 3:
                            _warning(emit, f"{spec.label} 연속 오류로 나머지 구간을 건너뜁니다.")
                            break
                    completed = max(completed, i + 1)
                    _progress(emit, f"{spec.label} 전사 중 · {i + 1}/{n}", (k + (i + 1) / n) / 2)
                    if i == 0 or (i + 1) % 5 == 0 or i + 1 == n:
                        emit({"type": "partial", "rows": [r.copy() for r in rows[:completed]]})
        finally:
            del model
            _release()
    if not any(r["a"] or r["b"] for r in rows):
        raise AsrError("전사된 내용이 없습니다. 모델 설치 상태와 원본 소리를 확인하세요.")
    _progress(emit, "로컬 전사 완료", 1.0)
    return rows
