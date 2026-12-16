//! Optional Jira publishing. Each call performs only the requested operation.
//! The app owns all settings and credentials. Never include an upstream error in a UI message.
mod http;
mod n8n;
mod workflow;

#[cfg(test)]
mod tests;

use http::{Auth, Endpoint, SendRequest};
use serde_json::{json, Value};

const CREATE_UNKNOWN: &str = "이슈 생성 여부를 확인하지 못했습니다. 중복 생성을 막기 위해 다시 보내기 전에 Jira에서 확인하세요.";
const INVALID_TOKEN: &str = "Jira 개인 액세스 토큰을 확인하세요.";

pub fn run(request: &Value) -> Result<Value, String> {
    let client = http::client(request)?;
    execute(request, &mut |request, operation| {
        http::send(&client, request, operation)
    })
}

fn execute(request: &Value, send: &mut SendRequest<'_>) -> Result<Value, String> {
    match text(&request["job"]) {
        "jiraCheck" | "jiraCreate" => {
            let token = text(&request["token"]);
            if !valid_token(token, 4096) {
                return Err(INVALID_TOKEN.into());
            }
            let target = Target::parse(request, token)?;
            let auth = Auth::Jira(token);
            if request["job"] == "jiraCheck" {
                let req = http::request(&target.check_url(), auth, None)?;
                let result = send(req, Endpoint::JiraCheck)?;
                target.checked(&result, token)
            } else {
                let (summary, description) = issue_text(request)?;
                let payload = json!({"fields": {
                    "project": {"key": target.project},
                    "issuetype": {(target.by): target.issue_type},
                    "summary": summary, "description": description
                }});
                let req = http::request(&target.create_url(), auth, Some(payload))?;
                target.created(&send(req, Endpoint::JiraCreate)?)
            }
        }
        "n8nCheck" | "n8nCreate" | "n8nSetup" => n8n::execute(request, send),
        _ => Err("지원하지 않는 게시 작업입니다.".into()),
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn valid_token(value: &str, limit: usize) -> bool {
    (1..=limit).contains(&value.len()) && value.bytes().all(|c| c.is_ascii_graphic())
}

fn single_line(value: &str) -> bool {
    !value.trim().is_empty() && value.chars().all(|c| {
        c == ' ' || (!c.is_control() && !c.is_whitespace()
            && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
    })
}

fn issue_text(request: &Value) -> Result<(&str, &str), String> {
    let summary = text(&request["summary"]);
    let description = text(&request["description"]);
    if !single_line(summary) || summary.encode_utf16().count() > 255 {
        return Err("Jira 제목을 한 줄로 255자 이내로 입력하세요.".into());
    }
    if description.trim().is_empty() || description.contains('\0') {
        return Err("Jira 본문을 확인하세요.".into());
    }
    if description.len() > 1024 * 1024 {
        return Err("본문이 1 MB를 넘습니다. 게시할 구간을 줄여 주세요.".into());
    }
    for field in ["token", "hookKey", "apiKey", "key"] {
        let secret = text(&request[field]);
        if secret.len() >= 6 && (summary.contains(secret) || description.contains(secret)) {
            return Err("게시할 내용에서 인증 정보를 제거하세요.".into());
        }
    }
    Ok((summary, description))
}

struct Target<'a> {
    base: &'a str,
    project: String,
    by: &'static str,
    issue_type: &'a str,
}

impl<'a> Target<'a> {
    fn parse(request: &'a Value, token: &str) -> Result<Self, String> {
        let base = http::base(text(&request["baseURL"]), &["/rest/api/"])
            .ok_or("Jira의 HTTPS 기본 주소를 입력하세요. /rest/api/2는 앱이 붙입니다.")?;
        let key = text(&request["project"]);
        if key.len() > 255
            || !key.bytes().next().is_some_and(|c| c.is_ascii_alphabetic())
            || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Err("Jira 프로젝트 키를 입력하세요.".into());
        }
        let project = key.to_ascii_uppercase();
        let issue_type = text(&request["issueType"]);
        if !single_line(issue_type) || issue_type.chars().count() > 255 {
            return Err("Jira 이슈 유형의 이름 또는 ID를 입력하세요.".into());
        }
        let issue_type = issue_type.trim();
        let by = if issue_type.bytes().all(|c| c.is_ascii_digit()) {
            "id"
        } else {
            "name"
        };
        if token.len() >= 6
            && [base, key, &project, issue_type]
                .iter()
                .any(|s| s.contains(token))
        {
            return Err("주소, 프로젝트 키 또는 이슈 유형에서 인증 정보를 제거하세요.".into());
        }
        Ok(Self {
            base,
            project,
            by,
            issue_type,
        })
    }

    fn check_url(&self) -> String {
        format!(
            "{}/rest/api/2/project/{}?expand=issueTypes",
            self.base, self.project
        )
    }

    fn create_url(&self) -> String {
        format!("{}/rest/api/2/issue", self.base)
    }

    fn checked(&self, result: &Value, token: &str) -> Result<Value, String> {
        let types = result["issueTypes"]
            .as_array()
            .filter(|_| result["key"] == self.project)
            .ok_or("응답의 Jira 프로젝트 키 또는 이슈 유형 목록을 확인할 수 없습니다.")?;
        for item in types {
            if !matches!(item.get("subtask"), None | Some(Value::Bool(false))) {
                continue;
            }
            let name = text(&item["name"]);
            let selected = &item[self.by];
            let matches = selected == self.issue_type
                || (self.by == "id"
                    && selected
                        .as_u64()
                        .is_some_and(|n| n.to_string() == self.issue_type));
            if matches && single_line(name) && name.chars().count() <= 255 && !name.contains(token)
            {
                return Ok(json!({"project": self.project, "issueType": name}));
            }
        }
        Err("이 프로젝트에서 사용할 수 있는 일반 이슈 유형의 이름 또는 ID를 확인하세요.".into())
    }

    fn created(&self, result: &Value) -> Result<Value, String> {
        let key = text(&result["key"]);
        let number = key
            .strip_prefix(&self.project)
            .and_then(|s| s.strip_prefix('-'))
            .ok_or(CREATE_UNKNOWN)?;
        if !(1..=19).contains(&number.len())
            || number.starts_with('0')
            || !number.bytes().all(|c| c.is_ascii_digit())
        {
            return Err(CREATE_UNKNOWN.into());
        }
        // Discard server-provided URLs and any extraneous fields.
        Ok(json!({"key": key}))
    }
}
