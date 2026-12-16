"""The worker protocol is testable without macOS, downloaded models or a real API."""

import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import wave

from engine import worker

BASE_URL = "https://ai.example.com/v1"


def run_job(request, code=None):
    command = [sys.executable, "-B", "-u"]
    command += ["-c", code] if code else [worker.__file__]
    proc = subprocess.run(command, input=json.dumps(request), cwd=Path(worker.__file__).parents[1],
                          capture_output=True, text=True, timeout=20)
    return proc, [json.loads(line) for line in proc.stdout.splitlines()]


def row(index, a="완료", b="완료"):
    return dict(id=index, start=index * 1.0, end=index + 1.0, a=a, b=b)


class TestWorker(unittest.TestCase):
    def test_asr_jobs_local_only(self):
        events = []
        req = {"opts": {"language": "ko", "useAI": True}, "key": "unused", "wav": "/audio.wav"}

        def transcribe(path, opts, emit):
            self.assertEqual(path, "/audio.wav")
            self.assertEqual(opts, {"language": "ko"})
            emit(dict(type="progress", stage="테스트", progress=0.5))
            emit(dict(type="partial", rows=[row(0, b="")]))
            emit(dict(type="warning", message="테스트"))
            return [row(0), row(1, "서버", "써버")]

        with mock.patch.object(worker, "_asr") as load, mock.patch.object(worker.review, "_post") as post:
            asr = load.return_value
            asr.status.return_value = {"a": True, "b": False}
            asr.transcribe.side_effect = transcribe
            status = worker.run(dict(req, job="status"), events.append)
            asr.prepare.assert_not_called()
            self.assertEqual(status, {"ready": {"a": True, "b": False}})
            self.assertEqual(status, worker.run(dict(req, job="prepare"), events.append))
            asr.prepare.assert_called_once()
            result = worker.run(dict(req, job="transcribe"), events.append)
            post.assert_not_called()
        self.assertEqual([e["type"] for e in events], ["progress", "partial", "warning"])
        self.assertEqual(events[1]["rows"][0]["status"], "single")
        self.assertEqual([r["status"] for r in result["rows"]], ["match", "check"])

    def test_native_review_skips_manual_and_keeps_order(self):
        protected = dict(row(1, "수정한 원문", "수정한 후보"), status="manual", text="직접 수정")
        req = {"job": "review", "key": "test-token", "opts": {"baseURL": BASE_URL}, "rows": [
            row(0, "서버", "써버"), protected, row(2), row(3, "3대", "4대")]}
        with mock.patch.object(worker.review, "_vote", return_value={0: "B"}) as vote:
            result = worker.run(req, lambda _: None)["rows"]
            self.assertEqual([x["id"] for x in vote.call_args.args[0]], [0])
            self.assertEqual([r["status"] for r in result], ["suggested", "manual", "match", "check"])
            self.assertEqual(result[0]["text"], "써버")
            self.assertEqual(result[0]["reviewModel"], worker.review.DEFAULT_MODEL)
            self.assertEqual(result[1], protected)
        with mock.patch.object(worker.review, "ping") as ping:
            self.assertEqual(worker.run({"job": "ping", "key": "x", "opts": req["opts"]}, lambda _: None), {})
            ping.assert_called_once_with({"baseURL": BASE_URL}, "x")

    def test_re_review_failure_rolls_back_even_after_new_votes(self):
        rows = [row(i, "기존", "후보") for i in range(7)]
        rows[0].update(status="suggested", text="후보", reviewModel=worker.review.DEFAULT_MODEL)
        rows.insert(1, dict(row(8), status="manual", text="직접 수정"))
        events = []
        votes = [dict.fromkeys(range(6), "A"), worker.review.ReviewError("연결 실패")]
        with mock.patch.object(worker.review, "_vote", side_effect=votes) as vote:
            result = worker.run(dict(job="review", rows=rows, key="test-token",
                                     opts={"model": worker.review.MODELS[1], "baseURL": BASE_URL}), events.append)
        self.assertEqual(vote.call_count, 2)
        self.assertEqual(result, {"rows": rows, "keptPrevious": True})
        self.assertEqual(result["rows"][0]["text"], "후보")
        self.assertEqual(result["rows"][0]["reviewModel"], worker.review.DEFAULT_MODEL)
        self.assertEqual(result["rows"][1]["text"], "직접 수정")
        warnings = [e["message"] for e in events if e["type"] == "warning"]
        self.assertEqual(len(warnings), 1)
        self.assertIn("기존 검토 결과를 유지", warnings[0])

    def test_first_partial_review_keeps_votes_and_clears_stale_models(self):
        model = worker.review.MODELS[1]
        rows = [dict(row(i, "기존", "후보"), reviewModel="old") for i in range(7)]
        rows.append(dict(row(7), status="manual", text="직접 수정", reviewModel="old"))
        rows.append(dict(row(8), reviewModel="old"))
        votes = [{0: "?", **dict.fromkeys(range(1, 6), "B")}, worker.review.ReviewError("오류")]
        events = []
        with mock.patch.object(worker.review, "_vote", side_effect=votes):
            result = worker.run(dict(job="review", rows=rows, key="test-token",
                                     opts={"model": model, "baseURL": BASE_URL}), events.append)
        self.assertNotIn("keptPrevious", result)
        self.assertTrue(any(e["type"] == "warning" for e in events))
        self.assertEqual([r.get("reviewModel") for r in result["rows"]],
                         [None] + [model] * 5 + [None] * 3)
        self.assertEqual(result["rows"][7]["text"], "직접 수정")
        self.assertEqual(rows[7]["reviewModel"], "old")

    def test_successful_re_review_replaces_old_votes_and_clears_abstention(self):
        rows = [dict(row(i, "기존", "후보"), status="suggested", text="후보",
                     reviewModel=worker.review.DEFAULT_MODEL) for i in range(2)]
        model = worker.review.MODELS[1]
        with mock.patch.object(worker.review, "_vote", return_value={0: "A", 1: "?"}):
            result = worker.run(dict(job="review", rows=rows, key="test-token",
                                     opts={"model": model, "baseURL": BASE_URL}), lambda _: None)
        self.assertNotIn("keptPrevious", result)
        self.assertEqual(result["rows"][0]["reviewModel"], model)
        self.assertEqual(result["rows"][0]["text"], "기존")
        self.assertEqual(result["rows"][1]["status"], "check")
        self.assertNotIn("reviewModel", result["rows"][1])

    def test_cli_does_not_echo_exceptions_keys_or_library_output(self):
        code = """
import os
from engine import worker
def noisy(request, emit):
    print('Python output')
    os.write(1, b'Library output')
    os.write(2, b'Library warning')
    raise RuntimeError(request['key'])
worker.run = noisy
raise SystemExit(worker.main())
"""
        proc, events = run_job({"job": "status", "key": "never-print-this"}, code)
        self.assertEqual(proc.returncode, 1)
        self.assertEqual(proc.stderr, "")
        self.assertNotIn("never-print-this", proc.stdout)
        self.assertEqual([e["type"] for e in events], ["error"])

    def test_cli_invalid_ping_key_does_not_call_intranet(self):
        proc, events = run_job({"job": "ping", "key": "invalid key"})
        self.assertEqual(proc.returncode, 1)
        self.assertNotIn("invalid key", proc.stdout)
        self.assertEqual(events[0]["type"], "error")
        self.assertIn("키", events[0]["message"])


class TestImport(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.source = self.root / "회의 원음.wav"
        self.wav = self.root / "audio.wav"
        self.req = dict(job="import", source=str(self.source), wav=str(self.wav))
        with wave.open(str(self.source), "wb") as out:
            out.setparams((2, 2, 48000, 0, "NONE", ""))
            out.writeframes(struct.pack("<hh", 10000, 5000) * 24000 + bytes(24000 * 4))

    def test_real_conversion_and_silence(self):
        proc, events = run_job(self.req)
        self.assertEqual(proc.returncode, 0, events)
        result = events[-1]
        self.assertEqual(result["type"], "result")
        self.assertEqual(result["duration"], 1)
        self.assertEqual(len(result["peaks"]), 240)
        self.assertEqual(max(result["peaks"]), 1.0)
        self.assertEqual(min(result["peaks"]), 0.0)
        self.assertEqual(result["peaks"][-1], 0.0)
        with wave.open(str(self.wav), "rb") as audio:
            self.assertEqual(audio.getparams()[:4], (1, 2, 16000, 16000))
        self.assertEqual(self.wav.stat().st_mode & 0o777, 0o600)
        with wave.open(str(self.source), "wb") as out:
            out.setparams((1, 2, 16000, 0, "NONE", ""))
            out.writeframes(bytes(32000))
        self.assertEqual(worker.run(self.req, lambda _: None)["peaks"], [0] * 240)

    def test_real_aac_container(self):
        from imageio_ffmpeg import get_ffmpeg_exe
        m4a = self.root / "녹음.m4a"
        subprocess.run([get_ffmpeg_exe(), "-loglevel", "error", "-i", str(self.source),
                        "-c:a", "aac", str(m4a)], check=True)
        result = worker.run(dict(self.req, source=str(m4a)), lambda _: None)
        self.assertAlmostEqual(result["duration"], 1.0, delta=0.05)

    def test_reject_urls_playlists_and_overwriting_input(self):
        hidden = self.root / "playlist.m4a"
        hidden.write_text(f"ffconcat version 1.0\nfile '{self.source}'\n", encoding="utf-8")
        self.wav.write_bytes(b"previous")
        for name in [str(hidden), "https://example.invalid/file.wav", str(self.wav)]:
            with self.subTest(name=name):
                with self.assertRaises(worker.JobError):
                    worker.run(dict(self.req, source=name), lambda _: None)
                self.assertEqual(self.wav.read_bytes(), b"previous")
        self.assertEqual(list(self.root.glob(".dueting-*")), [])

    def test_cancel_during_conversion(self):
        self.wav.write_bytes(b"previous")
        with mock.patch.object(worker.subprocess, "run", side_effect=worker.Cancelled):
            with self.assertRaises(worker.Cancelled):
                worker.run(self.req, lambda _: None)
        self.assertEqual(self.wav.read_bytes(), b"previous")
        self.assertEqual(list(self.root.glob(".dueting-*")), [])


if __name__ == "__main__":
    unittest.main()
