"""Run with python3 tools/compare_koasr_test.py. No model files or network required."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import wave

import compare_koasr


class CompareTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.engine = self.folder / "fake engine"
        self.engine.write_text(f"#!{sys.executable}\n" + """
import json, os, sys
assert os.environ["HF_HUB_OFFLINE"] == "1"
if sys.argv[1:] == ["--koasr-modes"]:
    print("clean verbatim")
else:
    req = json.load(sys.stdin)
    assert req["engine"] == "a" and req["language"] == "ko"
    assert req["segments"] == [[0, 16000], [24000, 32000]]
    for i in range(len(req["segments"])):
        text = "승인 보류" if req["transcriptMode"] == "clean" else "어 승인 보류"
        print(json.dumps({"index": i, "text": text if not i else ""}))
""", encoding="utf-8")
        self.engine.chmod(0o700)
        self.wav = self.folder / "audio.wav"
        with wave.open(str(self.wav), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", ""))
            wav.writeframes(b"\x01\x00" * 32000)
        session = dict(state="done", rows=[dict(start=0, end=1), dict(start=1.5, end=2)])
        (self.folder / "session.json").write_text(json.dumps(session), encoding="utf-8")
        (self.folder / "model.safetensors").write_bytes(b"fixture")

    def test_cli_compares_the_same_segments_without_overwriting(self):
        command = [sys.executable, "-c",
                   f"import compare_koasr as c; c.WEIGHTS='{hashlib.sha256(b'fixture').hexdigest()}'; c.main()",
                   self.wav, "--model", self.folder, "--engine", self.engine, "--first", "verbatim"]
        for _ in range(2):
            subprocess.run(command, cwd=self.folder, check=True, stdout=subprocess.PIPE,
                           env=dict(os.environ, PYTHONPATH=str(Path(__file__).resolve().parent)))
        files = list((self.folder / "results").glob("koasr-*.json"))
        self.assertEqual(len(files), 2)
        report = json.loads(files[0].read_text(encoding="utf-8"))
        self.assertEqual(report["segmentSource"], "session")
        self.assertEqual(report["different"], 1)
        self.assertEqual([run["mode"] for run in report["runs"]], ["verbatim", "clean"])
        self.assertTrue(all(run["empty"] == 1 and run["elapsedMs"] > 0 for run in report["runs"]))
        self.assertEqual(report["rows"][0]["verbatim"], "어 승인 보류")
        self.assertEqual(report["rows"][0]["clean"], "승인 보류")

    def test_stale_engine_and_damaged_weights_fail(self):
        with self.assertRaisesRegex(ValueError, "가중치"):
            compare_koasr.compare(self.wav, self.engine, self.folder, "clean")
        self.engine.write_text("#!/bin/sh\nexit 0\n")
        with self.assertRaisesRegex(ValueError, "빌드 11"):
            compare_koasr.compare(self.wav, self.engine, self.folder, "clean")

    def test_incomplete_session_never_truncates_the_plan(self):
        (self.folder / "session.json").write_text('{"state":"partial","rows":[{"start":0,"end":1}]}')
        self.assertEqual(compare_koasr.plan(self.wav), (32000, "fixed-20s", [[0, 32000]]))


if __name__ == "__main__":
    unittest.main()
