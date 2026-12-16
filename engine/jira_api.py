"""Optional Jira Data Center REST v2 integration. One explicit job, one HTTPS request."""

import http.client
import ipaddress
import json
import re
import ssl
from urllib.parse import urlsplit


class JiraError(ValueError):
    """Only fixed, locally authored messages may reach the app."""


_MAX_RESPONSE = 2 * 1024 * 1024
_MAX_DESCRIPTION = 1024 * 1024
CREATE_UNKNOWN = "이슈 생성 여부를 확인하지 못했습니다. 중복 생성을 막기 위해 다시 보내기 전에 Jira에서 확인하세요."
_CHECK_ERROR = "Jira 프로젝트 정보를 확인하지 못했습니다. 서버 주소와 사내망 연결을 확인하세요."


def https_base(url):
    """Parse an HTTPS origin with an optional safe application context path."""
    try:
        # Reject ambiguous authorities, whitespace and path escapes before urlsplit normalizes them.
        if not isinstance(url, str) or not re.fullmatch(r"[!-~]{1,2048}", url) or any(c in url for c in "?#%@\\"):
            raise ValueError()
        parts = urlsplit(url)
        host, port = parts.hostname, parts.port
        if parts.scheme != "https" or not host or len(host) > 253 or port == 0:
            raise ValueError()
        if ":" in host:
            ipaddress.IPv6Address(host)
            authority = f"[{host}]"
        else:
            if re.fullmatch(r"(?:0x[a-f0-9]+|[0-9]+)(?:\.(?:0x[a-f0-9]+|[0-9]+))*", host):
                ipaddress.IPv4Address(host)
            elif not all(re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", label)
                         for label in host.split(".")):
                raise ValueError()
            authority = host
        if parts.netloc.lower() != authority + (f":{port}" if port else ""):
            raise ValueError()
        if not re.fullmatch(r"(?:/[A-Za-z0-9._~-]+)*/?", parts.path):
            raise ValueError()
        path = parts.path.rstrip("/")
        if any(x in (".", "..") for x in path.split("/")):
            raise ValueError()
        return host, port or 443, path
    except ValueError:
        raise JiraError("HTTPS 기본 주소를 확인하세요.") from None


def _endpoint(url):
    try:
        host, port, path = https_base(url)
        if "/rest/api/" in path.lower() + "/":
            raise ValueError()
        return host, port, path + "/rest/api/2"
    except ValueError:
        raise JiraError("Jira의 HTTPS 기본 주소를 입력하세요. /rest/api/2는 앱이 붙입니다.") from None


def _single_line(value):
    return isinstance(value, str) and bool(value.strip()) and value.isprintable()


def issue_text(request, token):
    summary, description = request.get("summary"), request.get("description")
    try:
        if not _single_line(summary) or len(summary.encode("utf-16-le")) > 510:
            raise JiraError("Jira 제목을 한 줄로 255자 이내로 입력하세요.")
        if not isinstance(description, str) or not description.strip() or "\x00" in description:
            raise JiraError("Jira 본문을 확인하세요.")
        if len(description.encode("utf-8")) > _MAX_DESCRIPTION:
            raise JiraError("본문이 1 MB를 넘습니다. 게시할 구간을 줄여 주세요.")
        if len(token) >= 6 and any(token in s for s in (summary, description)):
            raise JiraError("게시할 내용에서 인증 정보를 제거하세요.")
        return {"summary": summary, "description": description}
    except UnicodeError:
        raise JiraError("제목 또는 본문의 문자 인코딩을 확인하세요.") from None


def _request(endpoint, token, ca_file, suffix, body=None):
    host, port, base = endpoint
    create = body is not None
    failure = CREATE_UNKNOWN if create else _CHECK_ERROR
    try:
        context = ssl.create_default_context()
        if ca_file:
            context.load_verify_locations(cafile=ca_file)
    except (OSError, ValueError, TypeError):
        raise JiraError("Jira 연결에 사용할 CA 인증서 파일을 확인하세요.") from None
    headers = {"Accept": "application/json", "Authorization": "Bearer " + token}
    if create:
        headers["Content-Type"] = "application/json; charset=utf-8"
    # A direct connection has no cookie jar, proxy lookup, redirect handling or POST retry.
    conn = http.client.HTTPSConnection(host, port=port, timeout=30, context=context)
    try:
        conn.request("POST" if create else "GET", base + suffix, body, headers)
        with conn.getresponse() as response:
            status = response.status
            if status in (401, 403):
                raise JiraError("Jira 개인 액세스 토큰과 프로젝트 접근 권한을 확인하세요.")
            if status == 404:
                raise JiraError("Jira 기본 주소, 프로젝트 키와 조회 권한을 확인하세요.")
            if status in (400, 422):
                raise JiraError("Jira 프로젝트 키, 이슈 유형, 필수 입력 항목과 본문 길이를 확인하세요.")
            if status == 413:
                raise JiraError("Jira에서 본문 크기를 제한했습니다. 내용을 줄여 주세요.")
            if status == 429:
                raise JiraError("Jira 요청 한도에 도달했습니다. 잠시 후 Jira에서 결과를 확인하세요.")
            if 300 <= status < 400:
                raise JiraError("Jira가 다른 주소로 연결을 요청해 중단했습니다. " + failure)
            if status != (201 if create else 200):
                raise JiraError(failure)
            data = response.read(_MAX_RESPONSE + 1)
            if len(data) > _MAX_RESPONSE:
                raise JiraError(failure)
            result = json.loads(data.decode("utf-8"))
            if not isinstance(result, dict):
                raise JiraError(failure)
            return result
    except JiraError:
        raise
    except ssl.SSLCertVerificationError:
        raise JiraError("Jira 서버 인증서를 검증할 수 없습니다. 주소와 CA 설정을 확인하세요.") from None
    except (OSError, http.client.HTTPException, ValueError, RecursionError):
        raise JiraError(failure) from None
    finally:
        conn.close()


def target(request, token):
    url = request.get("baseURL")
    endpoint = _endpoint(url)
    project, issue_type = request.get("project"), request.get("issueType")
    if not isinstance(project, str) or not re.fullmatch(r"[A-Za-z][A-Za-z0-9_]{0,254}", project):
        raise JiraError("Jira 프로젝트 키를 입력하세요.")
    project = project.upper()
    if not _single_line(issue_type) or len(issue_type) > 255:
        raise JiraError("Jira 이슈 유형의 이름 또는 ID를 입력하세요.")
    issue_type = issue_type.strip()
    type_field = "id" if re.fullmatch(r"[0-9]+", issue_type) else "name"
    if len(token) >= 6 and any(token in s for s in (url, project, issue_type)):
        raise JiraError("주소, 프로젝트 키 또는 이슈 유형에서 인증 정보를 제거하세요.")
    return endpoint, project, type_field, issue_type


def checked_project(project_info, project, type_field, issue_type, token):
    types = project_info.get("issueTypes")
    if project_info.get("key") != project or not isinstance(types, list):
        raise JiraError("응답의 Jira 프로젝트 키 또는 이슈 유형 목록을 확인할 수 없습니다.")
    for entry in types:
        if not isinstance(entry, dict) or entry.get("subtask"):
            continue
        name = entry.get("name")
        if (str(entry.get(type_field)) == issue_type and _single_line(name)
                and len(name) <= 255 and token not in name):
            return {"project": project, "issueType": name}
    raise JiraError("이 프로젝트에서 사용할 수 있는 일반 이슈 유형의 이름 또는 ID를 확인하세요.")


def created_issue(result, project):
    key = result.get("key")
    if not isinstance(key, str) or not re.fullmatch(project + r"-[1-9][0-9]{0,18}", key):
        raise JiraError(CREATE_UNKNOWN)
    # The response's self URL and arbitrary fields are intentionally discarded.
    return {"key": key}


def run(request):
    """Validate a project/type or create a single issue from the reviewed preview."""
    job = request.get("job")
    if job not in ("jiraCheck", "jiraCreate"):
        raise JiraError("지원하지 않는 Jira 작업입니다.")
    token = request.get("token")
    if not isinstance(token, str) or not re.fullmatch(r"[!-~]{1,4096}", token):
        raise JiraError("Jira 개인 액세스 토큰을 확인하세요.")
    endpoint, project, type_field, issue_type = target(request, token)
    ca_file = request.get("caFile")
    if job == "jiraCheck":
        project_info = _request(endpoint, token, ca_file, f"/project/{project}?expand=issueTypes")
        return checked_project(project_info, project, type_field, issue_type, token)

    fields = {"project": {"key": project}, "issuetype": {type_field: issue_type}, **issue_text(request, token)}
    body = json.dumps({"fields": fields}, ensure_ascii=False).encode("utf-8")
    return created_issue(_request(endpoint, token, ca_file, "/issue", body), project)
