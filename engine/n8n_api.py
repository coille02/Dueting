"""Provision n8n once, then use only the authenticated production webhook."""

import http.client
import json
import re
import ssl

if __package__:
    from . import jira_api
    from .n8n_workflow import build
else:
    import jira_api
    from n8n_workflow import build


JiraError = jira_api.JiraError
_PARTIAL = "일부 항목이 생성됐을 수 있습니다. 재시도 전에 n8n에서 Dueting 인증 정보와 워크플로를 확인하세요."
_CREDENTIAL_ERROR = "n8n 인증 정보를 만들지 못했습니다. 서버 주소, API 키와 인증 정보 생성 권한을 확인하세요. " + _PARTIAL
_WORKFLOW_ERROR = "n8n 워크플로를 만들지 못했습니다. 생성 권한과 Jira 인증 정보 ID를 확인하세요. " + _PARTIAL
_CHECK_ERROR = "n8n 웹훅에 연결하지 못했습니다. 워크플로 게시 상태, 인증 정보와 Jira 연결을 확인하세요."
_LIMIT = 2 * 1024 * 1024


def _endpoint(url):
    try:
        host, port, path = jira_api.https_base(url)
        if any(p in path.lower() + "/" for p in ("/api/v1/", "/webhook/", "/webhook-test/")):
            raise ValueError()
        return host, port, path
    except ValueError:
        raise JiraError("n8n HTTPS 기본 주소를 입력하세요. /api/v1 또는 웹훅 경로는 제외하세요.") from None


def _post(endpoint, context, path, auth, payload, failure):
    """One direct POST. Never follow redirects, retry writes or expose response text."""
    host, port, base = endpoint
    headers = {"Accept": "application/json", "Content-Type": "application/json; charset=utf-8", **auth}
    conn = http.client.HTTPSConnection(host, port=port, timeout=30, context=context)
    try:
        body = json.dumps(payload, ensure_ascii=False, allow_nan=False).encode("utf-8")
        conn.request("POST", base + path, body, headers)
        with conn.getresponse() as response:
            if response.status != 200 and not (response.status == 201 and path.startswith("/api/v1/")):
                raise JiraError(failure)
            data = response.read(_LIMIT + 1)
            if len(data) > _LIMIT:
                raise JiraError(failure)
            result = json.loads(data.decode("utf-8"))
            if not isinstance(result, dict):
                raise JiraError(failure)
            return result
    except JiraError:
        raise
    except ssl.SSLCertVerificationError:
        raise JiraError("n8n 서버 인증서를 검증하지 못했습니다. CA 설정을 확인하세요. " + failure) from None
    except (OSError, http.client.HTTPException, TypeError, ValueError, RecursionError):
        raise JiraError(failure) from None
    finally:
        conn.close()


def _identifier(value, secrets, failure):
    if type(value) is int:
        value = str(value)
    if (not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", value)
            or any(key and key in value for key in secrets)):
        raise JiraError(failure)
    return value


def _setup(request, endpoint, context, route, hook_key, project, issue_type):
    api_key = request.get("apiKey")
    pat = request.get("token", "")
    existing = request.get("jiraCredentialId", "")
    if not isinstance(api_key, str) or not re.fullmatch(r"[!-~]{1,16384}", api_key):
        raise JiraError("n8n API 키를 확인하세요.")
    if not isinstance(pat, str) or bool(pat) == bool(existing):
        raise JiraError("기존 Jira 인증 정보 ID 또는 Jira 개인 액세스 토큰 중 하나만 지정하세요.")
    if pat and not re.fullmatch(r"[!-~]{1,4096}", pat):
        raise JiraError("Jira 개인 액세스 토큰을 확인하세요.")
    secrets = (api_key, hook_key, pat)
    if len(set(secrets)) != 3 or any(key and key in request["n8nURL"] for key in secrets):
        raise JiraError("n8n 주소와 서로 다른 인증 정보를 확인하세요.")
    if existing:
        existing = _identifier(existing, secrets, "기존 Jira HTTP Header Auth 인증 정보 ID를 확인하세요.")

    hook_name = "Dueting Webhook " + route[-8:]
    jira_name = "Dueting Jira " + route[-8:] if not existing else "Jira HTTP Header Auth"
    auth = {"X-N8N-API-KEY": api_key}

    def credential(name, header, value):
        record = {"name": name, "type": "httpHeaderAuth", "data": {"name": header, "value": value}}
        response = _post(endpoint, context, "/api/v1/credentials", auth, record, _CREDENTIAL_ERROR)
        return _identifier(response.get("id"), secrets, _CREDENTIAL_ERROR)

    def workflow(hook_id, jira_id, failure):
        try:
            template = build(route=route, jira_url=request["baseURL"].rstrip("/"), project=project,
                             issue_type=issue_type, webhook_credential={"id": hook_id, "name": hook_name},
                             jira_credential={"id": jira_id, "name": jira_name})
            serialized = json.dumps(template, ensure_ascii=False, allow_nan=False)
            if not isinstance(template, dict) or any(key and key in serialized for key in secrets):
                raise ValueError()
            return template
        except (KeyError, TypeError, ValueError, RecursionError):
            raise JiraError(failure) from None

    # Validate the complete template before creating any server-side resources.
    workflow("hookPreview", "jiraPreview", "워크플로 설정을 확인하세요. 인증 정보는 전용 입력란에만 넣으세요.")
    hook_id = credential(hook_name, "X-Dueting-Key", hook_key)
    jira_id = existing or credential(jira_name, "Authorization", "Bearer " + pat)
    payload = workflow(hook_id, jira_id, _WORKFLOW_ERROR)
    response = _post(endpoint, context, "/api/v1/workflows", auth, payload, _WORKFLOW_ERROR)
    workflow_id = _identifier(response.get("id"), secrets, _WORKFLOW_ERROR)
    try:
        # Pin the created revision when the API supplies one. Never retry a failed publish.
        params = {}
        if response.get("versionId") is not None:
            params["versionId"] = _identifier(response["versionId"], secrets, _WORKFLOW_ERROR)
        published = _post(endpoint, context, f"/api/v1/workflows/{workflow_id}/activate",
                          auth, params, _WORKFLOW_ERROR)
        if _identifier(published.get("id"), secrets, _WORKFLOW_ERROR) != workflow_id:
            raise JiraError(_WORKFLOW_ERROR)
        if "activeVersionId" in published:
            version = _identifier(published["activeVersionId"], secrets, _WORKFLOW_ERROR)
            activated = version == params.get("versionId", version)
        else:
            activated = published.get("active") is True
    except JiraError:
        activated = False  # Keep the ID and local webhook key for manual activation.
    return {"workflowId": workflow_id, "activated": activated}


def run(request):
    job = request.get("job")
    if job not in ("n8nSetup", "n8nCheck", "n8nCreate"):
        raise JiraError("지원하지 않는 n8n 작업입니다.")
    endpoint = _endpoint(request.get("n8nURL"))
    route, hook_key = request.get("route"), request.get("hookKey")
    if not isinstance(route, str) or not re.fullmatch(r"dueting-[a-f0-9]{32}", route):
        raise JiraError("n8n 웹훅 경로를 확인하세요.")
    if (not isinstance(hook_key, str) or not re.fullmatch(r"[a-fA-F0-9]{64}", hook_key)
            or hook_key in request["n8nURL"]):
        raise JiraError("n8n 웹훅 인증 정보를 확인하세요.")
    _, project, type_field, issue_type = jira_api.target(request, hook_key)
    if issue_type.startswith("="):
        raise JiraError("n8n에서 사용할 이슈 유형을 확인하세요. 이름이 =로 시작하면 숫자 ID를 입력하세요.")
    try:
        context = ssl.create_default_context()
        if request.get("caFile"):
            context.load_verify_locations(cafile=request["caFile"])
    except (OSError, ValueError, TypeError):
        raise JiraError("n8n 연결에 사용할 CA 인증서 파일을 확인하세요.") from None

    if job == "n8nSetup":
        return _setup(request, endpoint, context, route, hook_key, project, issue_type)

    path = "/webhook/" + route
    auth = {"X-Dueting-Key": hook_key}
    if job == "n8nCheck":
        result = _post(endpoint, context, path, auth, {"action": "check"}, _CHECK_ERROR)
        return jira_api.checked_project(result, project, type_field, issue_type, hook_key)
    payload = {"action": "create", **jira_api.issue_text(request, hook_key)}
    result = _post(endpoint, context, path, auth, payload, jira_api.CREATE_UNKNOWN)
    return jira_api.created_issue(result, project)
