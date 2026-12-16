"""Offline n8n public API and webhook contracts. No external requests."""

import json
import ssl
import unittest
from unittest.mock import MagicMock, patch

from engine import jira_api, n8n_api


class N8nTests(unittest.TestCase):
    def setUp(self):
        self.options = dict(n8nURL="https://automate.example.test:8443/team/",
                            baseURL="https://jira.example.test/jira/", project="demo", issueType="작업",
                            route="dueting-" + "a" * 32, hookKey="bc" * 32)
        self.setup = dict(self.options, job="n8nSetup", apiKey="management-only", token="jira-only")
        self.create = dict(self.options, job="n8nCreate", summary="회의 기록", description="h2. 결정\n* 1차 확인")
        self.client = self.enterContext(patch.object(n8n_api.http.client, "HTTPSConnection"))
        self.conn = self.client.return_value
        self.hook = (200, {"id": "hookRef", "name": "not trusted", "data": {"value": "do not reflect"}})
        self.jira = (201, {"id": "jiraRef"})
        self.workflow = (200, {"id": "flow_1", "versionId": "v1"})

    def replies(self, *outcomes):
        self.client.reset_mock()
        replies = []
        for item in outcomes:
            if isinstance(item, Exception):
                replies.append(item)
                continue
            status, body = item
            res = MagicMock()
            res.__enter__.return_value = res
            res.status = status
            res.read.return_value = body if isinstance(body, bytes) else json.dumps(body).encode()
            replies.append(res)
        self.conn.getresponse.side_effect = replies

    def calls(self, management=False):
        result = []
        for call in self.client.call_args_list:
            self.assertEqual(call.args[0], "automate.example.test")
            self.assertEqual(call.kwargs["port"], 8443)
            self.assertGreater(call.kwargs["timeout"], 0)
            self.assertTrue(call.kwargs["context"].check_hostname)
            self.assertEqual(call.kwargs["context"].verify_mode, ssl.CERT_REQUIRED)
        for call in self.conn.request.call_args_list:
            method, path, body, headers = call.args
            self.assertEqual(method, "POST")
            auth = ({"X-N8N-API-KEY": self.setup["apiKey"]} if management
                    else {"X-Dueting-Key": self.options["hookKey"]})
            self.assertEqual(headers, {"Accept": "application/json", "Content-Type": "application/json; charset=utf-8",
                                       **auth})
            result.append((path, json.loads(body)))
        self.assertEqual(self.conn.close.call_count, len(result))
        return result

    def test_provision_separate_credentials_and_publish_created_revision(self):
        self.replies(self.hook, self.jira, self.workflow,
                     (200, {"id": "flow_1", "activeVersionId": "v1", "unexpected": "secret"}))
        result = n8n_api.run(dict(self.setup, summary="unshared", description="not sent"))
        self.assertEqual(result, {"workflowId": "flow_1", "activated": True})
        calls = self.calls(management=True)
        self.assertEqual([path for path, _ in calls], ["/team/api/v1/" + p for p in
                         ["credentials", "credentials", "workflows", "workflows/flow_1/activate"]])
        hook, jira, workflow, publish = [data for _, data in calls]
        self.assertEqual(hook["type"], "httpHeaderAuth")
        self.assertEqual(hook["data"], {"name": "X-Dueting-Key", "value": self.options["hookKey"]})
        self.assertEqual(jira["type"], "httpHeaderAuth")
        self.assertEqual(jira["data"], {"name": "Authorization", "value": "Bearer jira-only"})
        self.assertEqual(publish, {"versionId": "v1"})
        serialized = json.dumps(workflow)
        for secret in ("unshared", "not sent", "not trusted", "do not reflect",
                       self.setup["apiKey"], self.setup["token"], self.options["hookKey"]):
            self.assertNotIn(secret, serialized)
        self.assertIn("https://jira.example.test/jira/rest/api/2/issue", serialized)
        refs = [n["credentials"]["httpHeaderAuth"]["id"] for n in workflow["nodes"] if "credentials" in n]
        self.assertCountEqual(refs, ["hookRef", "jiraRef", "jiraRef"])

    def test_reuse_user_specified_id_and_legacy_activation(self):
        self.replies(self.hook, (200, {"id": 42}), (200, {"id": "42", "active": True}))
        result = n8n_api.run(dict(self.setup, token="", jiraCredentialId="existing-cred"))
        self.assertEqual(result, {"workflowId": "42", "activated": True})
        calls = self.calls(management=True)
        self.assertEqual(len(calls), 3)
        self.assertIn("existing-cred", json.dumps(calls[1][1]))
        self.assertNotIn("Bearer ", json.dumps(calls))
        self.assertEqual(calls[-1], ("/team/api/v1/workflows/42/activate", {}))

    def test_local_validation_precedes_provisioning(self):
        for override in (dict(job="unknown"), dict(n8nURL="http://host"), dict(n8nURL="https://host/api/v1/"),
                         dict(n8nURL="https://host/n8n/webhook/wrong"), dict(n8nURL="https://user@host"),
                         dict(n8nURL="https://host/../test"), dict(baseURL="http://jira"),
                         dict(baseURL="https://host/rest/api/2"), dict(project="BAD/1"), dict(issueType="  =2+2"),
                         dict(route="dueting-abc"), dict(hookKey="x"*64), dict(hookKey="f"*63),
                         dict(apiKey="bad\nheader"), dict(token="bad token"), dict(token=""),
                         dict(jiraCredentialId="duplicate-choice"), dict(token="", jiraCredentialId="/id"),
                         dict(token="", jiraCredentialId="x"*65), dict(token=self.setup["apiKey"]),
                         dict(issueType=self.setup["token"]), dict(apiKey=""), dict(caFile="/missing/file.pem")):
            with self.subTest(fields=list(override)), self.assertRaises(jira_api.JiraError):
                n8n_api.run(dict(self.setup, **override))
        self.client.assert_not_called()

    def test_template_errors_do_not_expose_data_or_create_credentials(self):
        with patch.object(n8n_api, "build", side_effect=ValueError("never echo")):
            with self.assertRaises(jira_api.JiraError) as err:
                n8n_api.run(self.setup)
        self.assertNotIn("never echo", str(err.exception))
        self.client.assert_not_called()

    def test_stop_at_first_failure_without_retries_or_leaking_errors(self):
        for series in (
            [(302, {"Location": "secret"})], [(401, b"secret")], [ssl.SSLCertVerificationError("secret")],
            [(200, {"id": "../../x"})], [(200, {"id": self.setup["token"]})],
            [self.hook, (403, b"secret")], [self.hook, self.hook],
            [self.hook, self.jira, (200, {"id": "id/activate"})],
            [self.hook, self.jira, (200, {"id": self.setup["apiKey"]})],
            [self.hook, self.jira, (500, b"secret")], [self.hook, self.jira, TimeoutError("secret")],
        ):
            with self.subTest(steps=len(series)):
                self.replies(*series)
                with self.assertRaisesRegex(jira_api.JiraError, "재시도 전에") as err:
                    n8n_api.run(self.setup)
                for value in ("secret", self.setup["token"], self.setup["apiKey"], self.setup["hookKey"]):
                    self.assertNotIn(value, str(err.exception))
                self.assertEqual(len(self.calls(management=True)), len(series))

    def test_activation_failure_preserves_workflow_id(self):
        for reply in (TimeoutError(), (403, {}), (409, {}), (200, b""), (200, {"active": True}),
                      (200, {"id": "other", "active": True}), (200, {"id": "flow_1", "active": False}),
                      (200, {"id": "flow_1", "active": True, "activeVersionId": None}),
                      (200, {"id": "flow_1", "activeVersionId": "v2"})):
            with self.subTest(reply=reply):
                self.replies(self.hook, self.jira, self.workflow, reply)
                self.assertEqual(n8n_api.run(self.setup), {"workflowId": "flow_1", "activated": False})
                self.assertEqual(len(self.calls(management=True)), 4)

    def test_check_posts_only_action_and_authenticates_with_hook_key(self):
        self.replies((200, {"key": "DEMO", "issueTypes": [{"id": "111", "name": "작업", "subtask": False}]}))
        req = dict(self.setup, job="n8nCheck", issueType="111", summary="unshared", description="not sent")
        self.assertEqual(n8n_api.run(req), {"project": "DEMO", "issueType": "작업"})
        self.assertEqual(self.calls(), [("/team/webhook/" + self.options["route"], {"action": "check"})])

    def test_webhook_validates_project_and_type(self):
        for data in ({"key": "OTHER", "issueTypes": [{"name": "작업"}]},
                     {"key": "DEMO", "issueTypes": [{"name": "작업", "subtask": True}]},
                     {"key": "DEMO", "issueTypes": [{"name": "other"}]}):
            self.replies((200, data))
            with self.assertRaises(jira_api.JiraError):
                n8n_api.run(dict(self.options, job="n8nCheck"))

    def test_create_uses_only_reviewed_fields_and_hook_key(self):
        self.replies((200, {"key": "DEMO-10", "extra": "ignored"}))
        req = dict(self.create, apiKey="management-only", token="jira-only", extra="not included")
        self.assertEqual(n8n_api.run(req), {"key": "DEMO-10"})
        self.assertEqual(self.calls(), [("/team/webhook/" + self.options["route"],
                                         {"action": "create", "summary": req["summary"],
                                          "description": req["description"]})])

    def test_webhook_rejects_invalid_previews_locally(self):
        for override in (dict(summary=" "), dict(summary="a"*256), dict(description=""),
                         dict(description=self.options["hookKey"])):
            with self.assertRaises(jira_api.JiraError):
                n8n_api.run(dict(self.create, **override))
        self.client.assert_not_called()

    def test_uncertain_webhook_never_retries_or_forwards_server_details(self):
        for outcome in ((200, {"key": "DEMO"}), (200, {"key": "WRONG-1"}),
                        (201, {"key": "DEMO-1"}), (307, {}), (403, b"secret"), (500, b"secret"),
                        (200, []), (200, b"x"*(n8n_api._LIMIT+1)), TimeoutError("secret")):
            self.replies(outcome)
            with self.assertRaisesRegex(jira_api.JiraError, "중복") as err:
                n8n_api.run(self.create)
            self.assertNotIn("secret", str(err.exception))
            self.assertEqual(len(self.calls()), 1)


if __name__ == "__main__":
    unittest.main()
