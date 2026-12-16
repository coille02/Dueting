"""Create the public n8n API payload for one fixed Jira project and issue type."""

import re
import uuid


_CREATE = (
    "={{ !!$json.body && $json.body.action === 'create'"
    " && typeof $json.body.summary === 'string' && $json.body.summary.trim().length > 0"
    " && $json.body.summary.length <= 255 && !/[\\r\\n]/.test($json.body.summary)"
    " && typeof $json.body.description === 'string' && $json.body.description.trim().length > 0 }}"
)

_TYPES = (
    "={{ $json.statusCode === 200 && $json.body && Array.isArray($json.body.issueTypes)"
    " ? $json.body.issueTypes.filter(t => t && typeof t.name === 'string'"
    " && (typeof t.id === 'string' || typeof t.id === 'number'))"
    " .map(t => ({ id: String(t.id), name: t.name, subtask: !!t.subtask })) : [] }}"
)


def _credential(ref):
    # Never copy an API response wholesale; it can include credential data.
    return {"httpHeaderAuth": {"id": str(ref["id"]), "name": ref["name"]}}


def _request(method, url):
    return {
        "method": method, "url": url,
        "authentication": "genericCredentialType", "genericAuthType": "httpHeaderAuth",
        "options": {
            "timeout": 20000, "allowUnauthorizedCerts": False,
            "redirect": {"redirect": {"followRedirects": False}},
            "response": {"response": {"fullResponse": True, "responseFormat": "json"}},
        },
    }


def _output(key, types=False):
    assignments = [{"name": "key", "type": "string", "value": key}]
    if types:
        assignments.append({"name": "issueTypes", "type": "array", "value": _TYPES})
    return {"mode": "manual", "includeOtherFields": False,
            "assignments": {"assignments": assignments}, "options": {}}


def _to(*names):
    return {"main": [[{"node": name, "type": "main", "index": 0}] for name in names]}


def build(*, route, jira_url, project, issue_type, webhook_credential, jira_credential):
    """Use prevalidated HTTPS settings and n8n credential references only."""
    if not re.fullmatch(r"dueting-[a-f0-9]{32}", route):
        raise ValueError("잘못된 웹훅 경로입니다.")
    if not re.fullmatch(r"[A-Z][A-Z0-9_]{0,254}", project):
        raise ValueError("Jira 프로젝트 키를 확인하세요.")
    if not jira_url.startswith("https://") or jira_url.endswith("/"):
        raise ValueError("Jira HTTPS 기본 주소를 확인하세요.")
    if not issue_type.strip() or issue_type.lstrip().startswith("="):
        raise ValueError("Jira 이슈 유형의 숫자 ID를 사용하세요.")
    if str(webhook_credential["id"]) == str(jira_credential["id"]):
        raise ValueError("웹훅과 Jira에 별도의 인증 정보를 사용하세요.")

    def uid(name):
        return str(uuid.uuid5(uuid.NAMESPACE_URL, route + "/" + name))

    def node(name, kind, version, position, parameters, **options):
        return {"id": uid(name), "name": name, "type": "n8n-nodes-base." + kind,
                "typeVersion": version, "position": position, "parameters": parameters, **options}

    api = jira_url + "/rest/api/2"
    # HTTP Request v4 expands dot-separated field names when encoding JSON.
    # Values stay separate, so quotes, braces and wiki markup stay literal.
    by = "id" if re.fullmatch("[0-9]+", issue_type) else "name"
    create = _request("POST", api + "/issue")
    create.update(sendBody=True, contentType="json", specifyBody="keypair", bodyParameters={
        "parameters": [
            {"name": "fields.project.key", "value": project},
            {"name": "fields.issuetype." + by, "value": issue_type},
            {"name": "fields.summary", "value": "={{ $json.body.summary }}"},
            {"name": "fields.description", "value": "={{ $json.body.description }}"},
        ],
    })
    check = _request("GET", api + "/project/" + project + "?expand=issueTypes")
    # Only the validated project key is compiled into the response filters.
    issue_key = ("={{ $json.statusCode === 201 && $json.body && typeof $json.body.key === 'string'"
                 " && /^" + project + "-[1-9][0-9]{0,18}$/.test($json.body.key) ? $json.body.key : '' }}")
    project_key = ("={{ $json.statusCode === 200 && $json.body && $json.body.key === '"
                   + project + "' ? $json.body.key : '' }}")

    return {
        "name": "Dueting · Jira · " + project + " · " + route[-8:],
        "nodes": [
            node("Dueting", "webhook", 2, [0, 0], {
                "httpMethod": "POST", "path": route, "authentication": "headerAuth",
                "responseMode": "lastNode", "responseData": "firstEntryJson", "options": {},
            }, webhookId=uid("webhook"), credentials=_credential(webhook_credential)),
            node("Create requested", "if", 2, [240, 0], {
                "conditions": {
                    "options": {"caseSensitive": True, "typeValidation": "strict", "version": 1},
                    "conditions": [{
                        "id": uid("condition"), "leftValue": _CREATE, "rightValue": "",
                        "operator": {"type": "boolean", "operation": "true", "singleValue": True},
                    }],
                    "combinator": "and",
                }, "options": {},
            }),
            node("Create issue", "httpRequest", 4.2, [480, -140], create,
                 credentials=_credential(jira_credential), retryOnFail=False),
            node("Check project", "httpRequest", 4.2, [480, 140], check,
                 credentials=_credential(jira_credential), retryOnFail=False),
            node("Issue key", "set", 3.4, [720, -140], _output(issue_key)),
            node("Project types", "set", 3.4, [720, 140], _output(project_key, types=True)),
        ],
        "connections": {
            "Dueting": _to("Create requested"),
            "Create requested": _to("Create issue", "Check project"),
            "Create issue": _to("Issue key"),
            "Check project": _to("Project types"),
        },
        "settings": {
            "executionOrder": "v1", "saveExecutionProgress": False, "saveManualExecutions": False,
            "saveDataErrorExecution": "none", "saveDataSuccessExecution": "none",
        },
    }
