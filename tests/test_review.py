import copy
import json
import ssl
import unittest
from unittest.mock import patch

from engine import review as rv


KEY = "dummy-development-key"
OPTS = {"useAI": True, "glossary": "Ceph, OpenSearch", "baseURL": "https://ai.example.com/v1"}


def row(a="오픈서치", b="OpenSearch", i=27):
    return dict(id=i, start=3.8, end=12.4, a=a, b=b, extra="NEVER_SEND_EXTRA")


def envelope(text, finish="stop"):
    return json.dumps({"choices": [
        {"message": {"content": text}, "finish_reason": finish},
    ]}).encode()


def response(*picks):
    return envelope(json.dumps({"choices": [
        dict(id=i, pick=pick) for i, pick in enumerate(picks)
    ]}))


class ReviewTests(unittest.TestCase):
    def setUp(self):
        patcher = patch("engine.review.http.client.HTTPSConnection")
        self.https = patcher.start()
        self.addCleanup(patcher.stop)
        self.conn = self.https.return_value
        self.server = self.conn.getresponse.return_value
        self.server.status = 200
        self.server.read.return_value = response("B")
        self.events = []

    def run_review(self, rows, opts=OPTS, key=KEY):
        return rv.review(rows, opts, key, self.events.append)

    def request(self):
        method, path, body, headers = self.conn.request.call_args.args
        self.assertEqual(method, "POST")
        self.assertEqual(path, "/v1/chat/completions")
        self.assertEqual(self.https.call_args.args, ("ai.example.com",))
        self.assertEqual(self.https.call_args.kwargs["port"], 443)
        self.assertEqual(headers["Authorization"], "Bearer " + KEY)
        self.assertNotIn(KEY.encode(), body)
        data = json.loads(body)
        self.assertEqual(data["messages"][1]["role"], "user")
        return data["model"], json.loads(data["messages"][1]["content"])

    def test_local_only_by_default(self):
        src = [row("안녕하세요.", "안녕하세요"), row(), row("", "B"), row("A", ""), row("", "")]
        pristine = copy.deepcopy(src)
        for value in (False, None, "true", "false", 1):
            got = self.run_review(src, {"useAI": value})
            self.assertEqual([r["status"] for r in got], ["match", "check", "single", "single", "empty"])
            self.assertEqual([r["text"] for r in got], ["안녕하세요.", "오픈서치", "B", "A", ""])
            self.assertEqual(self.events[-1]["progress"], 1.)
        self.assertEqual(src, pristine)
        self.https.assert_not_called()

    def test_skip_matching_missing_and_risky(self):
        pairs = [("회의 종료", "회의   종료."), ("끝", "")]
        pairs.extend([
            ("화요일 11시", "화요일 17시"), ("3.5.0", "3.9.0"),
            ("전송량 1Gbps", "전송량 1GBps"), ("3%", "3"), ("-20", "20"),
            ("한 대", "두 대"), ("삼십만 원", "이십만 원"),
            ("열한 대", "열두 대"), ("한 시간", "한 달"), ("마이너스 3도", "3도"),
            ("싫지 않아요", "싫어요"), ("제외했습니다", "포함했습니다"),
            ("동의한 게 아닙니다", "동의한 겁니다"), ("배포하지 마", "배포해"),
            ("안 돼요", "돼요"), ("동의하지 못합니다", "동의합니다"),
            ("관련 없습니다", "관련 있습니다"), ("불가능합니다", "가능합니다"),
            ("never run", "run"), ("we don't agree", "we agree"), ("true", "false"),
        ])
        got = self.run_review([row(a, b) for a, b in pairs])
        self.assertEqual([r["status"] for r in got[:2]], ["match", "single"])
        for r in got[2:]:
            self.assertEqual(r["status"], "check", msg=r)
            self.assertEqual(r["text"], r["a"])
        self.https.assert_not_called()

    def test_only_disagreements_are_sent(self):
        rows = [row("사적 회의", "사적 회의"), row(), row("금액 100", "금액 200")]
        got = self.run_review(rows)
        model, data = self.request()
        self.assertEqual(model, "DeepSeek-V4.1-Flash-NVFP4")
        self.assertEqual(data, {"glossary": OPTS["glossary"], "items": [
            dict(id=0, A=rows[1]["a"], B=rows[1]["b"]),
        ]})
        self.assertEqual(got[1]["status"], "suggested")
        self.assertEqual(got[1]["text"], rows[1]["b"])
        for original, output in zip(rows, got):
            for field, value in original.items():
                self.assertEqual(output[field], value)
        ctx = self.https.call_args.kwargs["context"]
        self.assertTrue(ctx.check_hostname)
        self.assertEqual(ctx.verify_mode, ssl.CERT_REQUIRED)
        self.conn.close.assert_called_once()

    def test_skip_overlong_and_sensitive(self):
        rows = [row("x" * 6500, "y"), row("MY_APP_API_KEY=other_value", "key"), row("Bearer xxxxxxx", "y")]
        result = self.run_review(rows)
        self.assertTrue(all(r["status"] == "check" for r in result))
        self.https.assert_not_called()
        self.assertNotIn(KEY, str(self.events))

    def test_all_profiles_ping_with_synthetic_data_only(self):
        self.assertEqual(rv.MODELS, ("DeepSeek-V4.1-Flash-NVFP4", "GLM-5.3-NVFP4", "GLM-5.3-Flash-NVFP4"))
        for profile in rv.MODELS:
            rv.ping(dict(OPTS, model=profile, glossary=KEY), KEY)
            model, data = self.request()
            self.assertEqual(model, profile)
            self.assertEqual(data["glossary"], "")
            self.assertEqual(len(data["items"]), 1)

    def test_other_profiles_rejected_before_network(self):
        for profile in ("Qwen4-35B-A3B-FP8", "unsupported", "GLM-5.3"):
            with self.assertRaises(rv.ReviewError):
                rv.ping(dict(OPTS, model=profile), KEY)
        self.https.assert_not_called()

    def test_https_endpoint_paths_and_ports(self):
        for url, host, port, prefix in [
            ("https://AI.example.com:8443/api/v1_0/", "ai.example.com", 8443, "/api/v1_0"),
            ("https://ai.example.com", "ai.example.com", 443, ""),
            ("https://192.0.2.1:443/", "192.0.2.1", 443, ""),
            ("https://[2001:db8::1]/v1", "2001:db8::1", 443, "/v1"),
        ]:
            rv.ping(dict(OPTS, baseURL=url), KEY)
            self.assertEqual(self.https.call_args.args, (host,))
            self.assertEqual(self.https.call_args.kwargs["port"], port)
            self.assertEqual(self.conn.request.call_args.args[1], prefix + "/chat/completions")

    def test_invalid_endpoints_fail_before_network(self):
        for candidate in [
            None, [], "", "http://ai.example.com", "ai.example.com/v1", "https:///v1",
            "https://user:secret@ai.example.com", "https://@ai.example.com", "https://ai.example.com?",
            "https://ai.example.com/v1?secret=value", "https://ai.example.com/v1#", "https://ai.example.com#x",
            "https://ai.example.com%2f.example.org", "https://ai.example.com\\@example.org",
            "https://ai.example.com/../api", "https://ai.example.com//v1", "https://ai.example.com/%0D",
            "https://ai.example.com/v1/chat/completions/", "https://ai.example.com:\t443/api",
            "https://ai.exa\nmple.com", " https://ai.example.com", "https://ai.example.com/x\r\nHeader:yes",
            "https://ai..example.com", "https://-ai.example.com", "https://ai.example.com:65536",
            "https://ai.example.com:", "https://ai.example.com:0", "https://[::1]extra",
            "https://bad host", "https://999.999.999.999", "https://127.1", "https://0x7f000001",
        ]:
            with self.subTest(candidate=candidate), self.assertRaises(rv.ReviewError):
                rv.ping(dict(OPTS, baseURL=candidate), KEY)
        rows = self.run_review([row()], {"useAI": True})
        self.assertEqual(rows[0]["status"], "check")
        self.assertIn("warning", [e["type"] for e in self.events])
        self.https.assert_not_called()

    def test_destination_does_not_change_between_batches(self):
        opts = dict(OPTS)
        self.server.read.side_effect = [response(*(["B"] * 6)), response("A")]
        def change_url(event):
            opts["baseURL"] = "https://other.example.org/api"
        rv.review([row(i=i) for i in range(7)], opts, KEY, change_url)
        self.assertEqual(self.https.call_count, 2)
        self.assertEqual([c.args[0] for c in self.https.call_args_list], ["ai.example.com"] * 2)
        self.assertEqual([c.args[1] for c in self.conn.request.call_args_list], ["/v1/chat/completions"] * 2)

    def test_invalid_config_fails_closed(self):
        for opts, key in [
            (OPTS, ""), (OPTS, "\nsecret\r\ninjected: yes"), (dict(OPTS, model="unsupported"), KEY),
            (dict(OPTS, glossary=KEY), KEY), (dict(OPTS, glossary="a" * 2001), KEY),
            (dict(OPTS, caFile="/does/not/exist.pem"), KEY),
        ]:
            self.events.clear()
            result = self.run_review([row()], opts, key)
            self.assertEqual(result[0]["status"], "check")
            self.assertIn("warning", [e["type"] for e in self.events])
            self.assertNotIn(KEY, str(self.events))
        self.https.assert_not_called()

    def test_bad_or_invented_content_keeps_original(self):
        for body in [
            b"", b"{", b"\xff", b"x" * (rv._MAX_RESPONSE + 1), b'{"choices":[]}',
            envelope(KEY), envelope('{"choices":[{"id":0,"pick":"B"}]}', finish="length"),
            envelope('{"choices":[{"id":0,"pick":"B","text":"new words"}]}'),
            envelope('{"choices":[{"id":0,"pick":"A","pick":"B"}]}'),
            envelope('{"choices":[{"id":false,"pick":"B"}]}'),
            envelope('{"choices":[{"id":0,"pick":"B"},{"id":0,"pick":"A"}]}'),
            envelope('{"choices":[{"id":27,"pick":"B"}]}'), response("A", "B"),
            response("<script>"), response(), response(1), response({"suggestion": KEY}),
        ]:
            self.events.clear()
            self.server.read.return_value = body
            result = self.run_review([row()])[0]
            self.assertEqual((result["text"], result["status"]), (row()["a"], "check"))
            self.assertIn("warning", [e["type"] for e in self.events])
            self.assertNotIn(KEY, str(self.events))

    def test_reordered_votes_abstention_and_code_fences(self):
        self.server.read.return_value = envelope("\x60\x60\x60json\n" + json.dumps({"choices": [
            dict(id=2, pick="?"), dict(id=1, pick="A"), dict(id=0, pick="B"),
        ]}) + "\n\x60\x60\x60")
        got = self.run_review([row(), row("Ceph", "세프"), row("왼쪽", "오른쪽")])
        self.assertEqual([r["text"] for r in got], ["OpenSearch", "Ceph", "왼쪽"])
        self.assertEqual([r["status"] for r in got], ["suggested", "suggested", "check"])

    def test_bounded_batches_stop_after_first_failure(self):
        self.server.read.side_effect = [response(*(["B"] * 6)), TimeoutError(KEY)]
        got = self.run_review([row(i=i + 30) for i in range(19)])
        self.assertEqual(self.https.call_count, 2)
        self.assertEqual([r["status"] for r in got], ["suggested"] * 6 + ["check"] * 13)
        self.assertNotIn(KEY, str(self.events))
        self.assertEqual(self.events[-1]["progress"], 1.)

    def test_http_errors_do_not_follow_redirects_or_echo_secrets(self):
        for status in (301, 302, 307, 401, 403, 429, 500):
            self.server.status = status
            with self.assertRaises(rv.ReviewError) as err:
                rv.ping(OPTS, KEY)
            self.assertNotIn(KEY, str(err.exception))
        self.assertEqual(self.https.call_count, 7)
        self.server.read.assert_not_called()
        for error in (TimeoutError, ssl.SSLCertVerificationError, OSError):
            self.conn.getresponse.side_effect = error(KEY)
            with self.assertRaises(rv.ReviewError) as err:
                rv.ping(OPTS, KEY)
            self.assertNotIn(KEY, str(err.exception))


if __name__ == "__main__":
    unittest.main()
