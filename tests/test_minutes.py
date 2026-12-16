"""Offline contract tests for AI proposals. No meeting data or live endpoints."""

import copy
import json
import unittest
from unittest.mock import patch

from engine import minutes, review


KEY = "unit-test-key"
OPTS = {"baseURL": "https://ai.example.com/v1", "glossary": "private-glossary"}
DOC = {
    "when": "화요일 오전", "attendees": ["민준"], "agenda": ["장비 교체"],
    "discussion": ["교체 여부 검토"], "decisions": ["교체 보류"],
    "tasks": [{"work": "일정 확인", "owner": "민준", "due": ""}],
}
LINES = ["화요일 오전 참석자 민준", "장비 교체 여부를 검토해 교체 보류.", "민준이 일정 확인."]
NOTE = """## 회의 개요
- 일시: 화요일 오전
- 참석자: 민준

## 안건
- 장비 교체

## 논의 내용
- 교체 여부 검토

## 결정 사항
- 교체 보류

## 후속 작업
- 일정 확인 | 민준 | 미기재
"""


def envelope(content=None, finish="stop", **attrs):
    if content is None:
        content = json.dumps(DOC, ensure_ascii=False)
    return json.dumps({"choices": [{"message": dict(content=content, **attrs),
                                   "finish_reason": finish}]}).encode()


class MinutesTests(unittest.TestCase):
    def setUp(self):
        patcher = patch.object(review, "_post", return_value=envelope())
        self.post = patcher.start()
        self.addCleanup(patcher.stop)
        self.events = []
        self.req = dict(job="minutesDraft", lines=LINES.copy(), key=KEY, opts=OPTS,
                        jiraURL="untouched", token="hidden-credential", minutes="unrelated")
        self.pristine = copy.deepcopy(self.req)

    def run_job(self, **changes):
        return minutes.run(dict(self.req, **changes), self.events.append)

    def sent(self, index=0):
        payload, key, context, endpoint = self.post.call_args_list[index].args
        self.assertEqual(key, KEY)
        self.assertEqual(endpoint, ("ai.example.com", 443, "/v1/chat/completions"))
        self.assertTrue(context.check_hostname)
        self.assertEqual([m["role"] for m in payload["messages"]], ["system", "user"])
        for private in (KEY, "hidden-credential", "private-glossary", "untouched", "unrelated"):
            self.assertNotIn(private, str(payload))
        return json.loads(payload["messages"][1]["content"])

    def test_draft_uses_only_selected_text_and_keeps_source(self):
        for model in review.MODELS:
            self.post.reset_mock()
            result = self.run_job(opts=dict(OPTS, model=model))
            self.assertEqual(result, {"minutes": NOTE})
            self.assertEqual(self.req, self.pristine)
            self.assertEqual(self.post.call_args.args[0]["model"], model)
            self.assertEqual(self.sent(), {"mode": "draft", "source": "\n".join(LINES), "instruction": ""})
        self.assertEqual(self.events[-1]["progress"], 1.0)
        self.assertNotIn(KEY, str(self.events))

    def test_revision_uses_only_visible_minutes_and_instruction(self):
        self.post.return_value = envelope("\x60\x60\x60json\n" + json.dumps(DOC) + "\n\x60\x60\x60")
        result = self.run_job(job="minutesRevise", lines=[KEY], minutes=NOTE, instruction="간단히 작성")
        self.assertEqual(result["minutes"], NOTE)
        self.assertEqual(self.sent(), {"mode": "revise", "source": NOTE, "instruction": "간단히 작성"})

    def test_missing_metadata_is_never_guessed(self):
        obj = dict(DOC, when="", attendees=[], decisions=[], tasks=[dict(work="일정 확인", owner="", due="")])
        self.post.return_value = envelope(json.dumps(obj))
        text = self.run_job()["minutes"]
        self.assertIn("- 일시: 미기재\n- 참석자: 미기재", text)
        self.assertIn("## 결정 사항\n\n## 후속 작업\n- 일정 확인 | 미기재 | 미기재", text)

    def test_invalid_or_sensitive_source_never_sends_partial_text(self):
        for changes in [
            {"job": "jiraCreate"}, {"lines": []}, {"lines": [None]}, {"lines": [" \n"]},
            {"job": "minutesRevise", "minutes": ""}, {"instruction": "x" * 2001},
            {"instruction": "Bearer " + KEY}, {"lines": ["ok" * 9000, "password=private"]},
            {"lines": ["token=private"]}, {"lines": ["X-Dueting-Key: private"]},
            {"lines": ["ok" * 9000, KEY]}, {"job": "minutesRevise", "minutes": "api_key=private"},
            {"opts": dict(OPTS, model="unknown")}, {"key": ""}, {"opts": {"baseURL": "http://ai.example.com"}},
            {"lines": ["x" * (minutes._MAX_BATCHES * minutes._BATCH_CHARS + 1)]},
        ]:
            with self.subTest(changes=list(changes)), self.assertRaises(review.ReviewError) as error:
                self.run_job(**changes)
            self.assertNotIn(KEY, str(error.exception))
            self.post.assert_not_called()

    def test_malformed_ungrounded_and_markup_responses_are_rejected(self):
        invalid = [
            b"", b"invalid", b'{"choices":[]}', envelope("{}", finish="length"),
            envelope(f'{{"agenda":["{KEY}"], "agenda":[]}}'), envelope(tool_calls=[{}]),
            envelope(refusal="refused"), envelope(function_call={"name": "post"}),
        ]
        for change in [
            dict(extra="no"), dict(agenda="not-list"), dict(when="다음 주"), dict(attendees=["가상 인물"]),
            dict(tasks=[{"work": "회의", "owner": "민준"}]),
            dict(tasks=[{"work": "회의", "owner": "민준", "due": "내일"}]),
            dict(tasks=[{"work": "작업 | 관리자", "owner": "", "due": ""}]),
            dict(discussion=["숫자 900 변경"]), dict(agenda=["제목\n## 삽입"]),
            dict(discussion=["[~jira]"]), dict(decisions=["<img src=x>"]), dict(decisions=["{noformat}"]),
            dict(discussion=[KEY]), dict(discussion=["Bearer private-value"]),
            dict(agenda=[], discussion=[], decisions=[], tasks=[]),
        ]:
            invalid.append(envelope(json.dumps(dict(DOC, **change))))
        for reply in invalid:
            self.post.return_value = reply
            with self.assertRaises(review.ReviewError) as err:
                self.run_job()
            self.assertNotIn(KEY, str(err.exception))
        self.assertNotIn(KEY, str(self.events))
        self.assertEqual(self.req, self.pristine)

    def test_long_input_keeps_every_character_and_deduplicates_sections(self):
        def reply(payload, *unused):
            source = json.loads(payload["messages"][1]["content"])["source"]
            obj = dict(DOC, when="", attendees=[], tasks=[], discussion=[source[0] + " 논의"])
            return envelope(json.dumps(obj))
        self.post.side_effect = reply
        lines = ["가" * 9000, "나" * 14000, "다" * 10000]
        result = self.run_job(lines=lines)["minutes"]
        chunks = [self.sent(i)["source"] for i in range(self.post.call_count)]
        self.assertEqual("".join(chunks), "\n".join(lines))
        self.assertGreater(len(chunks), 1)
        self.assertTrue(all(len(c) <= minutes._BATCH_CHARS for c in chunks))
        self.assertEqual(result.count("- 교체 보류"), 1)
        self.assertIn("- 가 논의", result)
        self.assertIn("- 다 논의", result)
        self.assertEqual([x["progress"] for x in self.events], [i / len(chunks) for i in range(len(chunks)+1)])

    def test_failed_second_batch_returns_no_partial_draft(self):
        self.post.side_effect = [envelope(), review.ReviewError("연결 실패")]
        with self.assertRaisesRegex(review.ReviewError, "연결 실패"):
            self.run_job(lines=LINES + ["x" * (minutes._BATCH_CHARS * 3)])
        self.assertEqual(self.post.call_count, 2)
        self.assertTrue(all(e["type"] == "progress" and e["progress"] < 1 for e in self.events))


if __name__ == "__main__":
    unittest.main()
