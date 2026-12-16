"""Offline validation of the generated public API request and n8n expressions."""

import json
import shutil
import subprocess
import unittest

from engine.n8n_workflow import build


def workflow(**changes):
    params = dict(
        route="dueting-" + "a" * 32, jira_url="https://jira.example.com/context",
        project="WORK", issue_type="작업",
        webhook_credential={"id": "abc", "name": "Webhook", "data": {"value": "private-a"}},
        jira_credential={"id": "def", "name": "Jira", "data": {"value": "private-b"}},
    )
    return build(**{**params, **changes})


class TestWorkflow(unittest.TestCase):
    def test_public_create_schema_and_credentials(self):
        doc = workflow()
        self.assertEqual(set(doc), {"name", "nodes", "connections", "settings"})
        serialized = json.dumps(doc)
        for secret in ("private-a", "private-b", "X-N8N-API-KEY", "Bearer "):
            self.assertNotIn(secret, serialized)
        for flag in ("saveExecutionProgress", "saveManualExecutions"):
            self.assertIs(doc["settings"][flag], False)
        for flag in ("saveDataErrorExecution", "saveDataSuccessExecution"):
            self.assertEqual(doc["settings"][flag], "none")
        self.assertEqual(len({n["id"] for n in doc["nodes"]}), len(doc["nodes"]))
        nodes = {n["name"]: n for n in doc["nodes"]}
        hook = nodes["Dueting"]
        self.assertEqual(hook["credentials"]["httpHeaderAuth"]["id"], "abc")
        self.assertEqual(hook["parameters"], {
            "httpMethod": "POST", "path": "dueting-" + "a" * 32, "authentication": "headerAuth",
            "responseMode": "lastNode", "responseData": "firstEntryJson", "options": {},
        })
        for name, method, suffix in (
            ("Create issue", "POST", "/issue"),
            ("Check project", "GET", "/project/WORK?expand=issueTypes"),
        ):
            n = nodes[name]
            self.assertIs(n["retryOnFail"], False)
            self.assertEqual(n["credentials"]["httpHeaderAuth"]["id"], "def")
            p = n["parameters"]
            self.assertEqual(p["method"], method)
            self.assertEqual(p["url"], "https://jira.example.com/context/rest/api/2" + suffix)
            self.assertEqual(p["genericAuthType"], "httpHeaderAuth")
            self.assertFalse(p["options"]["redirect"]["redirect"]["followRedirects"])
            self.assertFalse(p["options"]["allowUnauthorizedCerts"])
            self.assertTrue(p["options"]["response"]["response"]["fullResponse"])
        self.assertNotIn("bodyParameters", nodes["Check project"]["parameters"])
        for name in ("Project types", "Issue key"):
            self.assertFalse(nodes[name]["parameters"]["includeOtherFields"])

    def test_invalid_configuration(self):
        for k, v in (("jira_url", "http://jira.example.com"), ("project", "XX/YY"),
                     ("route", "webhook/x"), ("issue_type", "={{ 1 + 2 }}"),
                     ("webhook_credential", {"id": "def", "name": "duplicate"})):
            with self.subTest(key=k), self.assertRaises(ValueError):
                workflow(**{k: v})

    @unittest.skipUnless(shutil.which("node"), "Node.js is optional on the target Mac")
    def test_route_request_and_output_expressions(self):
        # Only expressions from this local generator are evaluated. Mock requests
        # and responses are passed to JavaScript as data, not executable strings.
        script = r"""
const assert = require('node:assert/strict');
const vm = require('node:vm');
const workflows = JSON.parse(require('node:fs').readFileSync(0, 'utf8'));
function resolve(expr, item) {
  if (!expr.startsWith('=')) return expr;
  assert.match(expr, /^=\{\{ [\s\S]+ \}\}$/);
  return vm.runInNewContext(expr.slice(3, -2), {$json: item}, {timeout: 500});
}
for (const [index, doc] of workflows.entries()) {
  const nodes = Object.fromEntries(doc.nodes.map(n => [n.name, n]));
  const to = (node, port=0) => nodes[doc.connections[node.name].main[port][0].node];
  const branch = to(nodes.Dueting);
  const test = branch.parameters.conditions.conditions[0];
  assert.equal(test.operator.operation, "true");
  const route = body => to(branch, resolve(test.leftValue, {body}) === true ? 0 : 1);
  const summary = '회의 "일정" \\ {{ 2 + 3 }}', description = '={{ 1 + 2 }}\n* 점검\n{noformat}';
  const create = {action: 'create', summary, description, fields: {project: 'OTHER'}, url: 'elsewhere'};
  for (const body of [null, {}, {action: 'check'}, {...create,action:'check'},
                      {...create,description:[]}, {...create,description:' '}, {...create,summary:''},
                      {...create,summary:'a\nb'}, {...create,summary:'x'.repeat(256)}]) {
    assert.equal(route(body).parameters.method, 'GET');
  }
  const post = route(create), get = route({action:'check'});
  assert.equal(post.parameters.method, 'POST');
  const params = post.parameters.bodyParameters.parameters;
  assert.deepEqual(Object.fromEntries(params.map(p=>[p.name, resolve(p.value,{body:create})])), {
    'fields.project.key':'WORK',
    [index ? 'fields.issuetype.id' : 'fields.issuetype.name']: index ? '12345' : '작업',
    'fields.summary':summary, 'fields.description':description,
  });
  function output(node, statusCode, body) {
    const assignments = to(node).parameters.assignments.assignments;
    const response = {statusCode, body, headers:{cookie:'private'}};
    const obj = Object.fromEntries(assignments.map(a=>[a.name,resolve(a.value,response)]));
    return JSON.parse(JSON.stringify(obj));
  }
  assert.deepEqual(output(post,201,{key:'WORK-123', self:'private'}),{key:'WORK-123'});
  assert.deepEqual(output(post,200,{key:'WORK-123'}),{key:''});
  assert.deepEqual(output(post,201,{key:'OTHER-123'}),{key:''});
  const type = {id:'12345',name:'작업',subtask:false};
  const response = {key:'WORK',issueTypes:[{...type,iconUrl:'private'},null],lead:'private'};
  assert.deepEqual(output(get,200,response),{key:'WORK',issueTypes:[type]});
  assert.deepEqual(output(get,403,response),{key:'',issueTypes:[]});
}
"""
        subprocess.run(["node", "-e", script], check=True, timeout=15, text=True,
                       input=json.dumps([workflow(), workflow(issue_type="12345")]))


if __name__ == "__main__":
    unittest.main()
