"""One job per process. The native app exchanges UTF-8 JSON over private pipes."""

import array
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import wave

if __package__:
    from . import review
else:
    import review


class JobError(ValueError):
    """Only app-authored messages may be displayed to the user."""


class Cancelled(BaseException):
    pass


# Allow only standalone media containers. FFmpeg receives a seekable descriptor
# for the selected file, without permission to open nested URLs or file paths.
_FORMATS = ("aac,ac3,aiff,amr,amrnb,amrwb,ape,asf,caf,flac,matroska,webm,"
            "mov,mp4,m4a,3gp,3g2,mj2,mp3,mpeg,mpegts,ogg,wav")
_BINS = 240
_IMPORT_ERROR = "오디오를 변환하지 못했습니다. 파일 형식과 오디오 트랙, 저장 공간을 확인하세요."


def _waveform(path):
    with wave.open(str(path), "rb") as wav:
        n = wav.getnframes()
        if not n or (wav.getnchannels(), wav.getsampwidth(), wav.getframerate()) != (1, 2, 16000):
            raise JobError(_IMPORT_ERROR)
        peaks = []
        for i in range(_BINS):
            count = (i + 1) * n // _BINS - i * n // _BINS
            samples = array.array("h", wav.readframes(count))
            if len(samples) != count:
                raise JobError(_IMPORT_ERROR)
            if sys.byteorder != "little":
                samples.byteswap()
            peaks.append(max(-min(samples), max(samples)) if samples else 0)
    scale = max(peaks) or 1
    return {"duration": n / 16000, "peaks": [round(p / scale, 4) for p in peaks]}


def normalize(source, target, emit):
    from imageio_ffmpeg import get_ffmpeg_exe

    src, dst = Path(source), Path(target)
    if (not src.is_absolute() or not dst.is_absolute() or not src.is_file()
            or src.resolve() == dst.resolve() or (dst.exists() and src.samefile(dst))):
        raise JobError("이 맥에 저장된 오디오 파일을 선택하세요.")
    emit(dict(type="progress", stage="오디오 변환 중", progress=0.05))
    try:
        # A same-volume temporary file keeps any previous WAV intact on error or cancellation.
        with tempfile.TemporaryDirectory(dir=dst.parent, prefix=".dueting-") as temp:
            out = Path(temp) / "audio.wav"
            with src.open("rb") as media:
                subprocess.run(
                    [get_ffmpeg_exe(), "-nostdin", "-hide_banner", "-loglevel", "error",
                     "-protocol_whitelist", "fd", "-format_whitelist", _FORMATS,
                     "-fd", "0", "-i", "fd:", "-map", "0:a:0", "-vn", "-sn", "-dn",
                     "-map_metadata", "-1", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le",
                     "-f", "wav", str(out)],
                    stdin=media, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                    env={"PATH": os.defpath}, check=True,
                )
            emit(dict(type="progress", stage="파형 분석 중", progress=0.85))
            info = _waveform(out)
            out.chmod(0o600)
            os.replace(out, dst)
            return info
    except (OSError, subprocess.SubprocessError, wave.Error, EOFError, RuntimeError):
        raise JobError(_IMPORT_ERROR) from None


def _local(rows):
    # No preferences or keys cross this boundary, including in partial results.
    return review.review(rows, {}, "", lambda _: None)


def _remote(rows, opts, key, emit):
    # Re-review is transactional. A failed later batch must not reset prior B
    # selections to the local A default or mix votes from two review attempts.
    prior = any(r.get("status") == "suggested" for r in rows)
    rollback = False

    def forward(event):
        nonlocal rollback
        if prior and event["type"] == "warning":
            rollback = True
            event = dict(event, message=event["message"] + " 기존 검토 결과를 유지했습니다.")
        emit(event)

    pending = [r.copy() for r in rows if r.get("status") != "manual"]
    checked = iter(review.review(pending, dict(opts, useAI=True), key, forward))
    if rollback:
        return {"rows": rows, "keptPrevious": True}
    result = []
    for original in rows:
        row = original.copy() if original.get("status") == "manual" else next(checked)
        if row["status"] == "suggested":
            row["reviewModel"] = opts.get("model") or review.DEFAULT_MODEL
        else:
            row.pop("reviewModel", None)
        result.append(row)
    return {"rows": result}


def _asr():
    if __package__:
        from . import asr
    else:
        import asr
    return asr


def run(request, emit):
    job = request["job"]
    opts = request.get("opts", {})
    if job in ("minutesDraft", "minutesRevise"):
        if __package__:
            from . import minutes
        else:
            import minutes
        return minutes.run(request, emit)
    if job in ("jiraCheck", "jiraCreate", "n8nSetup", "n8nCheck", "n8nCreate"):
        if __package__:
            from . import jira_api, n8n_api
        else:
            import jira_api, n8n_api
        adapter = n8n_api if job.startswith("n8n") else jira_api
        try:
            return adapter.run(request)
        except jira_api.JiraError as exc:
            raise JobError(str(exc)) from None
    if job == "import":
        return normalize(request["source"], request["wav"], emit)
    if job == "modelsFetch":
        return {"models": review.list_models(opts, request.get("key", ""))}
    if job == "ping":
        review.ping(opts, request.get("key", ""))
        return {}
    if job == "review":
        # The native app requests this separate job only after explicit consent.
        return _remote(request["rows"], opts, request.get("key", ""), emit)
    if job not in ("prepare", "status", "transcribe"):
        raise JobError("요청한 작업을 찾을 수 없습니다.")

    def on_event(event):
        if event["type"] == "partial":
            emit({"type": "partial", "rows": _local(event["rows"])})
        elif event["type"] in ("warning", "progress"):
            emit(event)

    asr = _asr()
    local_opts = {k: opts[k] for k in ("language", "quality", "models", "glossary") if k in opts}
    try:
        if job == "transcribe":
            return {"rows": _local(asr.transcribe(request["wav"], local_opts, on_event))}
        if job == "prepare":
            asr.prepare(local_opts, on_event)
        return {"ready": asr.status(local_opts)}
    except asr.AsrError as exc:
        raise JobError(str(exc)) from None


def _cancel(*_):
    raise Cancelled()


def main():
    os.umask(0o077)
    os.environ.pop("DUETING_API_KEY", None)
    # Reserve a non-inheritable descriptor for JSON before importing noisy ML
    # libraries. Their Python and native writes must not reach the message pipe.
    events = os.fdopen(os.dup(1), "w", encoding="utf-8")
    with open(os.devnull, "wb") as null:
        os.dup2(null.fileno(), 1)
        os.dup2(null.fileno(), 2)

    def send(event):
        events.write(json.dumps(event, ensure_ascii=False, allow_nan=False) + "\n")
        events.flush()

    signal.signal(signal.SIGTERM, _cancel)
    signal.signal(signal.SIGINT, _cancel)
    try:
        try:
            result = run(json.loads(sys.stdin.buffer.read()), send)
            send(dict(type="result", **result))
            return 0
        except (JobError, review.ReviewError) as exc:
            send(dict(type="error", message=str(exc)))
        except BrokenPipeError:
            return 143
        except Exception:
            send(dict(type="error", message="작업을 완료하지 못했습니다. 앱 설치 상태와 파일을 확인하세요."))
        return 1
    except (Cancelled, BrokenPipeError):
        return 143
    finally:
        events.close()


if __name__ == "__main__":
    raise SystemExit(main())
