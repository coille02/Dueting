use crate::{
    http::{self, Auth, Endpoint, SendRequest},
    issue_text, text, valid_token, workflow, Target, INVALID_TOKEN,
};
use serde_json::{json, Value};

pub(super) fn execute(request: &Value, send: &mut SendRequest<'_>) -> Result<Value, String> {
    let base = http::base(
        text(&request["n8nURL"]),
        &["/api/v1/", "/webhook/", "/webhook-test/"],
    )
    .ok_or("n8n HTTPS 기본 주소를 입력하세요. /api/v1 또는 웹훅 경로는 제외하세요.")?;
    let route = text(&request["route"]);
    if !route.strip_prefix("dueting-").is_some_and(|s| {
        s.len() == 32
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    }) {
        return Err("n8n 웹훅 경로를 확인하세요.".into());
    }
    let hook = text(&request["hookKey"]);
    if hook.len() != 64 || !hook.bytes().all(|b| b.is_ascii_hexdigit()) || base.contains(hook) {
        return Err("n8n 웹훅 인증 정보를 확인하세요.".into());
    }
    let target = Target::parse(request, hook)?;
    if target.issue_type.starts_with('=') {
        return Err(
            "n8n에서 사용할 이슈 유형을 확인하세요. 이름이 =로 시작하면 숫자 ID를 입력하세요."
                .into(),
        );
    }
    if request["job"] == "n8nSetup" {
        return setup(request, base, route, hook, &target, send);
    }

    // The production webhook never receives the API key, Jira PAT, target or source transcript.
    let url = format!("{base}/webhook/{route}");
    let auth = Auth::Webhook(hook);
    if request["job"] == "n8nCheck" {
        let req = http::request(&url, auth, Some(json!({"action":"check"})))?;
        target.checked(&send(req, Endpoint::WebhookCheck)?, hook)
    } else {
        let (summary, description) = issue_text(request)?;
        let body = json!({"action":"create", "summary":summary, "description":description});
        let req = http::request(&url, auth, Some(body))?;
        target.created(&send(req, Endpoint::WebhookCreate)?)
    }
}

fn has_secret(value: &str, secrets: &[&str]) -> bool {
    secrets
        .iter()
        .any(|secret| !secret.is_empty() && value.contains(secret))
}

fn identifier(value: &Value, secrets: &[&str]) -> Option<String> {
    let id = if value.is_i64() || value.is_u64() {
        value.to_string()
    } else {
        value.as_str()?.to_owned()
    };
    ((1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !has_secret(&id, secrets))
    .then_some(id)
}

fn setup(
    request: &Value,
    base: &str,
    route: &str,
    hook: &str,
    target: &Target<'_>,
    send: &mut SendRequest<'_>,
) -> Result<Value, String> {
    let api = text(&request["apiKey"]);
    if !valid_token(api, 16384) {
        return Err("n8n API 키를 확인하세요.".into());
    }
    let token = text(&request["token"]);
    let existing = request
        .get("jiraCredentialId")
        .filter(|v| !v.is_null() && *v != "");
    if token.is_empty() != existing.is_some()
        || request.get("token").is_some_and(|v| !v.is_string())
    {
        return Err(
            "기존 Jira 인증 정보 ID 또는 Jira 개인 액세스 토큰 중 하나만 지정하세요.".into(),
        );
    }
    if !token.is_empty() && !valid_token(token, 4096) {
        return Err(INVALID_TOKEN.into());
    }
    let secrets = [api, hook, token];
    if api == hook || api == token || hook == token || has_secret(base, &secrets) {
        return Err("n8n 주소와 서로 다른 인증 정보를 확인하세요.".into());
    }
    let existing = existing
        .map(|v| {
            identifier(v, &secrets).ok_or("기존 Jira HTTP Header Auth 인증 정보 ID를 확인하세요.")
        })
        .transpose()?;
    let suffix = &route[route.len() - 8..];
    let hook_name = format!("Dueting Webhook {suffix}");
    let jira_name = if existing.is_some() {
        "Jira HTTP Header Auth".into()
    } else {
        format!("Dueting Jira {suffix}")
    };
    let mut post = |path: &str, body: Value, operation| {
        let url = format!("{base}/api/v1/{path}");
        send(http::request(&url, Auth::Api(api), Some(body))?, operation)
    };
    let mut credential = |name: &str, header: &str, value: &str| {
        let body =
            json!({"name":name, "type":"httpHeaderAuth", "data":{"name":header, "value":value}});
        let result = post("credentials", body, Endpoint::Credential)?;
        identifier(&result["id"], &secrets).ok_or_else(|| Endpoint::Credential.failure())
    };
    let template = |hook_id: &str, jira_id: &str| {
        let body = workflow::build(route, target, (hook_id, &hook_name), (jira_id, &jira_name));
        (hook_id != jira_id && !has_secret(&body.to_string(), &secrets)).then_some(body)
    };
    // Validate the full template before creating any remote resources.
    template("hookPreview", "jiraPreview")
        .ok_or("워크플로 설정을 확인하세요. 인증 정보는 전용 입력란에만 넣으세요.")?;
    let hook_id = credential(&hook_name, "X-Dueting-Key", hook)?;
    let jira_id = match existing {
        Some(id) => id,
        None => credential(&jira_name, "Authorization", &format!("Bearer {token}"))?,
    };
    let body = template(&hook_id, &jira_id).ok_or_else(|| Endpoint::Workflow.failure())?;
    let workflow = post("workflows", body, Endpoint::Workflow)?;
    let id = identifier(&workflow["id"], &secrets).ok_or_else(|| Endpoint::Workflow.failure())?;

    // Keep the ID for manual activation after any uncertain response. Never replay a write.
    let mut activate = || -> Option<bool> {
        let mut params = json!({});
        if !workflow["versionId"].is_null() {
            params["versionId"] = Value::String(identifier(&workflow["versionId"], &secrets)?);
        }
        let active = post(
            &format!("workflows/{id}/activate"),
            params.clone(),
            Endpoint::Workflow,
        )
        .ok()?;
        if identifier(&active["id"], &secrets)? != id {
            return None;
        }
        if let Some(version) = active.get("activeVersionId") {
            let version = identifier(version, &secrets)?;
            Some(params["versionId"].is_null() || params["versionId"] == version)
        } else {
            active["active"].as_bool()
        }
    };
    Ok(json!({"workflowId": id, "activated": activate().unwrap_or(false)}))
}
