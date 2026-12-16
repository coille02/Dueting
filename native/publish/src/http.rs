use crate::{text, valid_token, CREATE_UNKNOWN};
use reqwest::blocking::{Client, Request};
use reqwest::header::{HeaderValue, ACCEPT, CONTENT_TYPE};
use reqwest::{Certificate, Method, Url};
use serde_json::Value;
use std::io::Read;
use std::time::Duration;

pub(super) type SendRequest<'a> = dyn FnMut(Request, Endpoint) -> Result<Value, String> + 'a;

const LIMIT: u64 = 2 * 1024 * 1024;
const PARTIAL: &str = "일부 항목이 생성됐을 수 있습니다. 재시도 전에 n8n에서 Dueting 인증 정보와 워크플로를 확인하세요.";

#[derive(Copy, Clone)]
pub(super) enum Endpoint {
    JiraCheck,
    JiraCreate,
    WebhookCheck,
    WebhookCreate,
    Credential,
    Workflow,
}

impl Endpoint {
    pub(super) fn failure(self) -> String {
        match self {
            Self::JiraCheck => "Jira 프로젝트 정보를 확인하지 못했습니다. 서버 주소와 사내망 연결을 확인하세요.".into(),
            Self::JiraCreate | Self::WebhookCreate => CREATE_UNKNOWN.into(),
            Self::WebhookCheck => "n8n 웹훅에 연결하지 못했습니다. 워크플로 게시 상태, 인증 정보와 Jira 연결을 확인하세요.".into(),
            Self::Credential => format!("n8n 인증 정보를 만들지 못했습니다. 서버 주소, API 키와 인증 정보 생성 권한을 확인하세요. {PARTIAL}"),
            Self::Workflow => format!("n8n 워크플로를 만들지 못했습니다. 생성 권한과 Jira 인증 정보 ID를 확인하세요. {PARTIAL}"),
        }
    }

    fn status(self, status: u16) -> Result<(), String> {
        match self {
            Self::JiraCheck if status == 200 => Ok(()),
            Self::JiraCreate if status == 201 => Ok(()),
            Self::JiraCheck | Self::JiraCreate => Err(match status {
                401 | 403 => "Jira 개인 액세스 토큰과 프로젝트 접근 권한을 확인하세요.".into(),
                404 => "Jira 기본 주소, 프로젝트 키와 조회 권한을 확인하세요.".into(),
                400 | 422 => {
                    "Jira 프로젝트 키, 이슈 유형, 필수 입력 항목과 본문 길이를 확인하세요.".into()
                }
                413 => "Jira에서 본문 크기를 제한했습니다. 내용을 줄여 주세요.".into(),
                429 => "Jira 요청 한도에 도달했습니다. 잠시 후 Jira에서 결과를 확인하세요.".into(),
                300..=399 => format!(
                    "Jira가 다른 주소로 연결을 요청해 중단했습니다. {}",
                    self.failure()
                ),
                _ => self.failure(),
            }),
            Self::Credential | Self::Workflow if status == 201 => Ok(()),
            _ if status == 200 => Ok(()),
            _ => Err(self.failure()),
        }
    }
}

// Inspect raw bytes before URL parsing can normalize dot segments, ambiguous IPs or whitespace.
pub(super) fn base<'a>(value: &'a str, excluded: &[&str]) -> Option<&'a str> {
    if !valid_token(value, 2048) || value.contains(['?', '#', '%', '@', '\\']) {
        return None;
    }
    let rest = value.strip_prefix("https://")?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?;
    let expected = match url.port() {
        Some(0) => return None,
        Some(port) => format!("{host}:{port}"),
        None if authority.ends_with(":443") => format!("{host}:443"),
        None => host.to_owned(),
    };
    if !authority.eq_ignore_ascii_case(&expected) || host.len() > 253 {
        return None;
    }
    if !host.starts_with('[')
        && !host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return None;
    }
    if path.starts_with('/')
        || path.contains("//")
        || path.split('/').any(|s| matches!(s, "." | ".."))
        || !path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/._~-".contains(&c))
    {
        return None;
    }
    let normalized = format!("/{}/", path.to_ascii_lowercase());
    if excluded.iter().any(|p| normalized.contains(p)) {
        return None;
    }
    Some(value.trim_end_matches('/'))
}

pub(super) fn client(request: &Value) -> Result<Client, String> {
    let service = if text(&request["job"]).starts_with("n8n") {
        "n8n"
    } else {
        "Jira"
    };
    let ca_error = || format!("{service} 연결에 사용할 CA 인증서 파일을 확인하세요.");
    let mut builder = Client::builder()
        .https_only(true)
        .no_proxy()
        .http1_only()
        .pool_max_idle_per_host(0)
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30));
    if !request["caFile"].is_null() && request["caFile"] != "" {
        let path = request["caFile"].as_str().ok_or_else(ca_error)?;
        let pem = std::fs::read(path).map_err(|_| ca_error())?;
        let certs = Certificate::from_pem_bundle(&pem).map_err(|_| ca_error())?;
        if certs.is_empty() {
            return Err(ca_error());
        }
        for cert in certs {
            builder = builder.add_root_certificate(cert);
        }
    }
    builder.build().map_err(|_| ca_error())
}

#[derive(Copy, Clone)]
pub(super) enum Auth<'a> {
    Jira(&'a str),
    Webhook(&'a str),
    Api(&'a str),
}

pub(super) fn request(url: &str, auth: Auth<'_>, body: Option<Value>) -> Result<Request, String> {
    let method = if body.is_some() {
        Method::POST
    } else {
        Method::GET
    };
    let mut req = Request::new(
        method,
        Url::parse(url).map_err(|_| "HTTPS 기본 주소를 확인하세요.")?,
    );
    let (name, value) = match auth {
        Auth::Jira(token) => (
            "authorization",
            HeaderValue::from_str(&format!("Bearer {token}")),
        ),
        Auth::Api(key) => ("x-n8n-api-key", HeaderValue::from_str(key)),
        Auth::Webhook(key) => ("x-dueting-key", HeaderValue::from_str(key)),
    };
    let mut value = value.map_err(|_| "인증 정보를 확인하세요.")?;
    value.set_sensitive(true);
    req.headers_mut().insert(name, value);
    req.headers_mut()
        .insert(ACCEPT, HeaderValue::from_static("application/json"));
    if let Some(body) = body {
        req.headers_mut().insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        *req.body_mut() = Some(body.to_string().into());
    }
    Ok(req)
}

pub(super) fn send(
    client: &Client,
    request: Request,
    operation: Endpoint,
) -> Result<Value, String> {
    let response = client.execute(request).map_err(|e| {
        if e.is_connect() {
            format!(
                "서버 연결과 CA 인증서 설정을 확인하세요. {}",
                operation.failure()
            )
        } else {
            operation.failure()
        }
    })?;
    decode(operation, response.status().as_u16(), response)
}

pub(super) fn decode(
    operation: Endpoint,
    status: u16,
    response: impl Read,
) -> Result<Value, String> {
    operation.status(status)?;
    let mut bytes = Vec::new();
    response
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| operation.failure())?;
    if bytes.len() as u64 > LIMIT {
        return Err(operation.failure());
    }
    serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| operation.failure())
}
