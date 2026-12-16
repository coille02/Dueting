"""No network or GPU required for these tests. Run from Dueting/."""

import json
import os
import tempfile
import unittest
import wave
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

import numpy as np

from engine import asr


def tone(seconds):
    return (np.sin(np.arange(int(seconds * 16_000)) * (2 * np.pi * 330 / 16_000)) * 3000).astype("<i2")


def silence(seconds):
    return np.zeros(int(seconds * 16_000), "<i2")


class EngineTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.opts = {"models": tmp.name, "glossary": "RGW,Ceph\nKubernetes,Ceph"}
        self.path = str(Path(tmp.name) / "녹음 파일.wav")
        self.events = []
        for name in ("_COHERE", "_COHERE_LIGHT", "_QWEN", "_QWEN_HIGH"):
            self.enterContext(patch.object(asr, name, replace(getattr(asr, name), weight_bytes=4)))
        self.enterContext(patch.dict(os.environ))
        self.enterContext(patch.object(asr, "_release"))

    def write_wav(self, samples, rate=16000):
        with wave.open(self.path, "wb") as f:
            f.setparams((1, 2, rate, 0, "NONE", "NONE"))
            f.writeframes(samples.tobytes())

    def spans(self, samples):
        self.write_wav(samples)
        with wave.open(self.path, "rb") as f:
            return asr._intervals(f)

    @staticmethod
    def install(folder, spec, slot, emit):
        folder.mkdir(exist_ok=True)
        (folder / "model.safetensors").write_bytes(b"test")
        (folder / "config.json").write_text(json.dumps({"model_type": spec.kind}))
        for filename in ["vocab.json", "merges.txt", "preprocessor_config.json", "tokenizer_config.json",
                         "tokenizer.json", "processor_config.json"]:
            (folder / filename).write_text("{}")

    def provision(self):
        with patch.object(asr, "_download", side_effect=self.install):
            asr.prepare(self.opts, self.events.append)
        self.events.clear()

    def run_engine(self):
        return asr.transcribe(self.path, self.opts, self.events.append)

    def test_pinned_pair_and_complete_cache_need_no_network(self):
        self.provision()
        self.assertEqual(asr.status(self.opts), {"a": True, "b": True})
        with patch.object(asr, "_download") as net:
            asr.prepare(self.opts, self.events.append)
            net.assert_not_called()
        self.assertEqual(asr.status(dict(self.opts, quality="high")), {"a": True, "b": False})
        self.assertEqual(asr.status(dict(self.opts, quality="light")), {"a": False, "b": True})
        light = asr._models({"quality": "light"})
        self.assertEqual(light["a"].name, "cohere-transcribe-2.0-nano-8bit")
        self.assertEqual(light["b"].name, "Qwen3-ASR-0.6B-8bit")

    def test_truncated_weights_or_remote_tokenizer_not_ready(self):
        self.provision()
        a, b = [asr._folder(self.opts, m) for m in asr._models(self.opts).values()]
        (a / "model.safetensors").write_bytes(b"1")
        (b / "tokenizer_config.json").write_text('{"auto_map":{"AutoTokenizer":"path.Class"}}')
        self.assertEqual(asr.status(self.opts), {"a": False, "b": False})

    def test_offline_no_implicit_download(self):
        with patch.object(asr, "_download") as net, self.assertRaises(asr.AsrError):
            self.run_engine()
        net.assert_not_called()

    def test_split_favors_pause_preserves_last_sample(self):
        audio = np.concatenate((tone(17), silence(0.5), tone(41), tone(0.001)))
        spans = self.spans(audio)
        self.assertEqual(len(spans), 3)
        self.assertTrue(17 < spans[0][1] / 16000 < 17.5)
        self.assertTrue(all(lo < hi and hi - lo < 30 * 16000 for lo, hi in spans))
        self.assertEqual(spans[0][0], 0)
        self.assertEqual(spans[-1][1], len(audio))
        self.assertEqual([hi for _, hi in spans[:-1]], [lo for lo, _ in spans[1:]])

    def test_silence_and_wrong_sample_rate(self):
        self.provision()
        for samples, rate in [(silence(3), 16000), (silence(0), 16000), (tone(1), 44100)]:
            self.write_wav(samples, rate)
            with self.assertRaises(asr.AsrError):
                self.run_engine()

    def test_skip_isolated_click_after_speech_but_keep_short_acknowledgement(self):
        samples = np.concatenate((tone(3), silence(2), tone(0.04), silence(2), tone(0.18)))
        spans = self.spans(samples)
        self.assertEqual(len(spans), 2)
        self.assertLess(spans[0][1], 4 * 16000)
        self.assertGreater(spans[1][0], 6 * 16000)
        self.assertEqual(spans[1][1], len(samples))

    def test_aligned_inputs_stable_partial_copies_and_language(self):
        self.provision()
        self.write_wav(np.concatenate((tone(1), silence(3), tone(2))))
        a, b = Mock(), Mock()
        a.generate.return_value = SimpleNamespace(text=" 전사 A ")
        b.generate.return_value = SimpleNamespace(text="전사 B")
        with patch.object(asr, "_load", side_effect=[a, b]):
            rows = self.run_engine()
        self.assertEqual([r["id"] for r in rows], [0, 1])
        self.assertLess(rows[0]["end"], rows[1]["start"])
        self.assertEqual([r["a"] for r in rows], ["전사 A", "전사 A"])
        self.assertEqual([r["b"] for r in rows], ["전사 B", "전사 B"])
        self.assertEqual([a.generate.call_count, b.generate.call_count], [2, 2])
        for left, right in zip(a.generate.call_args_list, b.generate.call_args_list):
            np.testing.assert_array_equal(left.args[0], right.args[0])
            self.assertEqual(left.kwargs["language"], "ko")
            self.assertEqual(left.kwargs["transcript_mode"], "clean")
            self.assertEqual(left.kwargs["sample_rate"], 16_000)
            self.assertNotIn("hotwords", left.kwargs)
            self.assertEqual(right.kwargs["language"], "Korean")
            self.assertEqual(right.kwargs["hotwords"], ["RGW", "Ceph", "Kubernetes"])
            self.assertLessEqual(abs(left.args[0]).max(), 1)
        partials = [e["rows"] for e in self.events if e["type"] == "partial"]
        self.assertEqual(partials[0][0]["b"], "")
        self.assertEqual(partials[-1], rows)
        progress = [e["progress"] for e in self.events if e["type"] == "progress"]
        self.assertEqual(progress, sorted(progress))
        self.assertEqual(progress[-1], 1)
        self.assertEqual(os.environ["HF_HUB_OFFLINE"], "1")

    def test_automatic_language_uses_native_parameters(self):
        a, b = Mock(), Mock()
        for key, model in [("a", a), ("b", b)]:
            model.generate.return_value = SimpleNamespace(text="OK")
            self.assertEqual(asr._recognize(model, key, tone(1), "auto", []), "OK")
        self.assertEqual(a.generate.call_args.kwargs["language"], "auto")
        self.assertIsNone(b.generate.call_args.kwargs["language"])

    def test_one_load_failure_keeps_second_and_hides_private_exception(self):
        self.provision()
        self.write_wav(tone(0.3))
        b = Mock()
        b.generate.return_value = SimpleNamespace(text="보존됨")
        with patch.object(asr, "_load", side_effect=[RuntimeError("PRIVATE"), b]):
            row = self.run_engine()[0]
        self.assertEqual((row["a"], row["b"]), ("", "보존됨"))
        self.assertEqual(row["end"], 0.3)
        self.assertNotIn("PRIVATE", str(self.events))
        self.assertTrue(any(e["type"] == "warning" for e in self.events))

    def test_transient_decoder_failure_keeps_other_chunks(self):
        self.provision()
        self.write_wav(tone(33))
        a, b = Mock(), Mock()
        a.generate.side_effect = [ValueError("PRIVATE"), SimpleNamespace(text="복구")]
        b.generate.return_value = SimpleNamespace(text="Qwen")
        with patch.object(asr, "_load", side_effect=[a, b]):
            rows = self.run_engine()
        self.assertEqual([(r["a"], r["b"]) for r in rows], [("", "Qwen"), ("복구", "Qwen")])
        self.assertNotIn("PRIVATE", str(self.events))

    def test_two_empty_decoders_do_not_report_success(self):
        self.provision()
        self.write_wav(tone(1))
        with patch.object(asr, "_load") as loader, self.assertRaises(asr.AsrError):
            loader.return_value.generate.return_value = SimpleNamespace(text="  ")
            self.run_engine()


if __name__ == "__main__":
    unittest.main()
