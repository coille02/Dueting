"""Offline Jira API contract tests. Never connect to an actual Jira server."""

import http.client
import json
import ssl
import unittest
from unittest.mock import patch

from engine import jira_api


class JiraTests(unittest.TestCase):
    def setUp(self):
        self.config = dict(job="jiraCheck", baseURL="https://jira.example.test:8443/team/jira/",
                           project="DEMO", issueType="작업", token="demo-token-123")
        self.issue = dict(self.config, job="jiraCreate", summary="점검 회의",
                          description="h2. 논의 사항\n* 일정 확인\n\n{{example}}")
        self.client = self.enterContext(patch.object(jira_api.http.client, "HTTPSConnection"))
        self.conn = self.client.return_value
        self.response = self.conn.getresponse.return_value.__enter__.return_value

    def reply(self, status, data):
        self.response.status = status
        self.response.read.return_value = data if isinstance(data, bytes) else json.dumps(data).encode()

    def test_check_only_get_project_and_match_non_subtask_by_name_or_id(self):
        self.reply(200, {"key": "DEMO", "issueTypes": [
            {"name": "하위 작업", "id": "101", "subtask": True},
            {"name": "작업", "id": "102", "subtask": False}]})
        for issue_type in ("작업", "102"):
            with self.subTest(issue_type=issue_type):
                self.client.reset_mock()
                req = dict(self.issue, job="jiraCheck", project="demo", issueType=issue_type)
                self.assertEqual(jira_api.run(req), {"project": "DEMO", "issueType": "작업"})
                self.assertEqual(self.client.call_args.args, ("jira.example.test",))
                conf = self.client.call_args.kwargs
                self.assertEqual(conf["port"], 8443)
                self.assertGreater(conf["timeout"], 0)
                self.assertTrue(conf["context"].check_hostname)
                self.assertEqual(conf["context"].verify_mode, ssl.CERT_REQUIRED)
                self.conn.request.assert_called_once_with(
                    "GET", "/team/jira/rest/api/2/project/DEMO?expand=issueTypes", None,
                    {"Authorization": "Bearer demo-token-123", "Accept": "application/json"})
                self.conn.close.assert_called_once()

    def test_check_rejects_wrong_project_missing_type_subtask_and_unsafe_reply(self):
        for data in [
            {"key": "OTHER", "issueTypes": [{"id": "123", "name": "작업"}]},
            {"key": "DEMO"},
            {"key": "DEMO", "issueTypes": [None, {"id": "124", "name": "작업"}]},
            {"key": "DEMO", "issueTypes": [{"id": "123", "name": "작업", "subtask": True}]},
            {"key": "DEMO", "issueTypes": [{"id": "123", "name": "demo-token-123"}]},
            {"key": "DEMO", "issueTypes": [{"id": "123", "name": "작업\n오류"}]},
            b"<html>Sign in</html>"
        ]:
            with self.subTest(data=data):
                self.reply(200, data)
                with self.assertRaises(jira_api.JiraError):
                    jira_api.run(dict(self.config, issueType="123"))

    def test_create_once_with_preview_fields_only(self):
        self.reply(201, {"key": "DEMO-1", "self": "https://other.example.test", "extra": "ignored"})
        for issue_type, expected in (("작업", {"name": "작업"}), ("10500", {"id": "10500"})):
            with self.subTest(issue_type=issue_type):
                self.client.reset_mock()
                request = dict(self.issue, baseURL="https://jira.example.test", issueType=issue_type,
                               rows=[{"text": "not-shared"}], opts={"key": "never-send"})
                self.assertEqual(jira_api.run(request), {"key": "DEMO-1"})
                self.conn.request.assert_called_once()
                method, path, data, headers = self.conn.request.call_args.args
                self.assertEqual((method, path), ("POST", "/rest/api/2/issue"))
                self.assertEqual(headers["Authorization"], "Bearer demo-token-123")
                self.assertNotIn("Cookie", headers)
                self.assertEqual(json.loads(data), {"fields": {
                    "project": {"key": "DEMO"}, "issuetype": expected,
                    "summary": self.issue["summary"], "description": self.issue["description"]}})
                self.conn.close.assert_called_once()

    def test_rejects_ambiguous_urls_before_network(self):
        for url in ("", None, "http://jira.example.test", "https://user@host", "https://host:0",
                    "https://host:99999", "https://host/path?x=y", "https://host/#",
                    "https://host\n.invalid", "https://host\\foo", "https://host//jira", "https://host/..",
                    "https://host/./other", "https://host/%2f", "https://host/rest/api/2/issue",
                    "https://host:", "https://127.1", "https://[::1]other"):
            with self.subTest(url=url), self.assertRaises(jira_api.JiraError):
                jira_api.run(dict(self.issue, baseURL=url))
        self.client.assert_not_called()

    def test_invalid_fields_fail_locally_without_truncation_or_leaks(self):
        for key, value in (("job", "other"), ("token", ""), ("token", "test\r\nOther: secret"),
                           ("project", "DEMO/123"), ("project", "123"), ("issueType", " "),
                           ("issueType", "작업\n설명"), ("summary", "한\n줄"), ("summary", "😀" * 128),
                           ("description", ""), ("description", "demo-token-123"),
                           ("description", "a" * (jira_api._MAX_DESCRIPTION + 1))):
            with self.subTest(key=key), self.assertRaises(jira_api.JiraError) as err:
                jira_api.run(dict(self.issue, **{key: value}))
            self.assertNotIn(self.issue["token"], str(err.exception))
        self.client.assert_not_called()

    def test_ca_file_adds_trust_and_rejects_failure(self):
        with patch.object(jira_api.ssl, "create_default_context") as context:
            self.reply(201, {"key": "DEMO-99"})
            jira_api.run(dict(self.issue, caFile="/example.pem"))
            context.return_value.load_verify_locations.assert_called_once_with(cafile="/example.pem")
            self.assertIs(self.client.call_args.kwargs["context"], context.return_value)
            self.client.reset_mock()
            context.return_value.load_verify_locations.side_effect = OSError("secret")
            with self.assertRaisesRegex(jira_api.JiraError, "CA"):
                jira_api.run(dict(self.issue, caFile="/example.pem"))
            self.client.assert_not_called()

    def test_server_errors_never_follow_redirects_or_reflect_details(self):
        for status in (301, 302, 307, 308, 400, 401, 403, 404, 413, 422, 429, 500, 503):
            with self.subTest(status=status):
                self.client.reset_mock()
                self.reply(status, {"key": "DEMO-33", "errors": "demo-token-123"})
                with self.assertRaises(jira_api.JiraError) as err:
                    jira_api.run(self.issue)
                self.assertNotIn("demo-token-123", str(err.exception))
                self.client.assert_called_once()
                self.conn.request.assert_called_once()
                self.response.read.assert_not_called()
                self.conn.close.assert_called_once()

    def test_uncertain_post_results_warn_against_duplicates(self):
        for status, data in (
            (200, {"key": "DEMO-12"}), (201, {"key": "OTHER-12"}), (201, {"key": "DEMO-12/a"}),
            (201, {"key": "DEMO-0"}), (201, {"key": None}), (201, {}), (201, []), (201, b"not-json"),
            (201, b"x" * (jira_api._MAX_RESPONSE + 1)), (504, {})
        ):
            with self.subTest(status=status):
                self.client.reset_mock()
                self.reply(status, data)
                with self.assertRaisesRegex(jira_api.JiraError, "중복"):
                    jira_api.run(self.issue)
                self.conn.request.assert_called_once()
                if status == 201:
                    self.response.read.assert_called_once_with(jira_api._MAX_RESPONSE + 1)

    def test_network_and_tls_errors_are_safe_and_not_retried(self):
        for exc in (TimeoutError, ConnectionResetError, http.client.RemoteDisconnected,
                    http.client.IncompleteRead, ssl.SSLCertVerificationError):
            with self.subTest(exc=exc):
                self.client.reset_mock()
                self.conn.getresponse.side_effect = exc(b"demo-token-123")
                message = "인증서" if exc is ssl.SSLCertVerificationError else "중복"
                with self.assertRaisesRegex(jira_api.JiraError, message) as err:
                    jira_api.run(self.issue)
                self.assertNotIn("demo-token-123", str(err.exception))
                self.conn.request.assert_called_once()
                self.conn.close.assert_called_once()


if __name__ == "__main__":
    unittest.main()
