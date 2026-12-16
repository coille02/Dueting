"""The exact worker entry point, without model files or outbound network access."""
import json
import subprocess
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

from engine import worker, review

ROOT = Path(__file__).resolve().parents[1]


class PublishingWorkerTests(unittest.TestCase):
    def test_new_jobs_reject_invalid_destinations_without_exposing_input(self):
        for job in ("modelsFetch", "minutesDraft", "minutesRevise", "jiraCheck", "jiraCreate",
                    "n8nSetup", "n8nCheck", "n8nCreate"):
            with self.subTest(job=job):
                marker = "fixture-private-value"
                req = dict(job=job, opts={"baseURL": "invalid"}, key=marker, baseURL="invalid",
                           apiKey=marker, token=marker, n8nURL="invalid", description=marker,
                           lines=[marker], minutes=marker)
                result = subprocess.run([sys.executable, "-B", "-s", "-u", str(ROOT / "engine/worker.py")],
                                        input=json.dumps(req), text=True, capture_output=True, timeout=10)
                self.assertEqual(result.returncode, 1)
                self.assertEqual(result.stderr, "")
                self.assertNotIn(marker, result.stdout)
                message = json.loads(result.stdout)
                self.assertEqual(message["type"], "error")
                self.assertTrue(message["message"])
                self.assertNotIn("설치 상태", message["message"])

    def test_new_model_through_draft_and_edit(self):
        opts = dict(baseURL="https://ai.example.test/v1", model="team/meeting-1", modelIDs="team/meeting-1")
        events = []
        with patch.object(review, "_request", return_value=b'{"data":[{"id":"team/meeting-1"}]}') as get:
            self.assertEqual(worker.run(dict(job="modelsFetch", opts=opts, key="fixture-key"), events.append),
                             {"models": ["team/meeting-1"]})
            self.assertEqual(get.call_args.args[2][-1], "/v1/models")
        entry = dict(when="", attendees=[], agenda=["정기 점검"], discussion=["계획 확인"],
                     decisions=[], tasks=[dict(work="일정 확인", owner="", due="")])
        envelope = json.dumps({"choices":[{"message":{"content":json.dumps(entry)}}]}).encode()
        with patch.object(review, "_post", return_value=envelope) as post:
            res = worker.run(dict(job="minutesDraft", opts=opts, key="fixture-key", lines=["정기 점검 계획과 일정 확인"]), events.append)
            self.assertIn("## 후속 작업", res["minutes"])
            self.assertEqual(post.call_args.args[0]["model"], "team/meeting-1")
            revised = worker.run(dict(job="minutesRevise", opts=opts, key="fixture-key", minutes=res["minutes"],
                                      instruction="짧게 정리", lines=["private-original"]),events.append)
            self.assertNotIn("private-original", str(post.call_args))
            self.assertNotIn("fixture-key", str(revised))
            self.assertEqual(events[-1]["progress"], 1.0)

    def test_relay_never_falls_back_to_direct(self):
        from engine import jira_api, n8n_api
        with patch.object(n8n_api, "run", side_effect=jira_api.JiraError("전송 확인 필요")) as relay, \
             patch.object(jira_api, "run", return_value={"key": "OPS-1"}) as direct:
            with self.assertRaisesRegex(worker.JobError, "전송 확인 필요"):
                worker.run({"job": "n8nCreate"}, lambda _: None)
            relay.assert_called_once()
            direct.assert_not_called()
            self.assertEqual(worker.run({"job":"jiraCreate"}, lambda _: None), {"key": "OPS-1"})
            direct.assert_called_once()
            relay.assert_called_once()


if __name__ == "__main__":
    unittest.main()
