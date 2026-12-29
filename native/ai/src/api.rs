use crate::{retry::Failure, strict, Safe, Transport};
use regex::Regex;
use reqwest::{redirect::Policy, Certificate, Client, Url};
use serde_json::{json, Value};
use std::{collections::HashSet, fs, sync::LazyLock, time::Duration};

pub const DEEPSEEK_1214: &str = "DeepSeek-V4.1-Flash-1214";
pub const DEFAULT_MODELS: [&str; 4] = [
    DEEPSEEK_1214,
    "DeepSeek-V4.1-Flash-NVFP4",
    "GLM-5.3-NVFP4",
    "GLM-5.3-Flash-NVFP4",
];
pub const MAX_MODELS: usize = 500;
const MAX_RESPONSE: usize = 512 * 1024;
const MAX_ERROR: usize = 8 * 1024;
const UNAUTHORIZED: &str = "사내 API 키와 모델 사용 권한을 확인하세요.";
const REJECTED: &str = "사내 API 요청이 거절되었습니다. 접속 환경과 모델 설정을 확인하세요.";
const BAD_URL: &str = "HTTPS 기본 URL을 확인하세요. /chat/completions는 앱이 붙입니다.";
const BAD_CA: &str = "신뢰할 CA 인증서 파일을 확인하세요.";
const NETWORK: &str = "사내 API에 연결하지 못했습니다. 사내망이나 VPN을 확인하세요.";
const BAD_MODEL: &str = "사용할 모델 ID를 설정에서 확인하세요.";
const UNREGISTERED: &str = "설정에 등록된 사내 모델을 선택하세요.";

static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
    r"(?i)-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----|\bBearer\s+\S{6,}",
    r"|\b(?:[A-Z0-9_]+_)?(?:api[_-]?key|access[_-]?token|password|token|authorization|x-n8n-api-key|x-dueting-key)\s*[:=]\s*\S+"
)).unwrap()
});
static MODEL_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._:/+@-]{0,199}$").unwrap());

pub fn sensitive(text: &str, key: &str) -> bool {
    (key.len() >= 6 && text.contains(key)) || SECRET.is_match(text)
}

pub(super) fn endpoint(raw: &str, suffix: &str) -> Safe<Url> {
    // Check the literal authority and path before URL normalization can change
    // the meaning of a destination, e.g. dotted octal IPv4 or parent segments.
    if raw.len() > 2048
        || !raw.bytes().all(|c| c.is_ascii_graphic())
        || raw.contains(['?', '#', '%', '\\', '@'])
    {
        return Err(BAD_URL);
    }
    let (scheme, rest) = raw.split_once("://").ok_or(BAD_URL)?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    if !scheme.eq_ignore_ascii_case("https") || authority.is_empty() || path.starts_with('/') {
        return Err(BAD_URL);
    }
    let url = Url::parse(raw).map_err(|_| BAD_URL)?;
    let host = url.host_str().ok_or(BAD_URL)?;
    if host.len() > 253 || url.port() == Some(0) {
        return Err(BAD_URL);
    }
    let expected = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None if authority.ends_with(":443") => format!("{host}:443"),
        None => host.to_owned(),
    };
    if !authority.eq_ignore_ascii_case(&expected) {
        return Err(BAD_URL);
    }
    if !host.starts_with('[')
        && host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err(BAD_URL);
    }
    let path = path.strip_suffix('/').unwrap_or(path);
    if !path.is_empty()
        && path.split('/').any(|s| {
            matches!(s, "" | "." | "..")
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b))
        })
    {
        return Err(BAD_URL);
    }
    let base = raw.strip_suffix('/').unwrap_or(raw);
    if base.to_ascii_lowercase().ends_with("/chat/completions") {
        return Err(BAD_URL);
    }
    Url::parse(&format!("{base}{suffix}")).map_err(|_| BAD_URL)
}

fn selected_model(opts: &Value) -> Safe<&str> {
    let model = opts["model"].as_str().unwrap_or_default();
    if let Some(raw) = opts.get("modelIDs") {
        // An explicit empty registry or missing selection must never trigger a fallback.
        let mut registered = false;
        for (i, id) in raw.as_str().ok_or(BAD_MODEL)?.split('\n').enumerate() {
            if i >= MAX_MODELS || !MODEL_ID.is_match(id) {
                return Err(BAD_MODEL);
            }
            registered |= id == model;
        }
        return registered.then_some(model).ok_or(UNREGISTERED);
    }
    if model.is_empty() && (opts["model"].is_null() || opts["model"].is_string()) {
        return Ok(DEFAULT_MODELS[0]);
    }
    DEFAULT_MODELS
        .contains(&model)
        .then_some(model)
        .ok_or(UNREGISTERED)
}

pub fn draft_alternates(opts: &Value) -> Vec<&str> {
    let Some(ids) = opts["modelIDs"].as_str() else {
        return vec![];
    };
    let Ok(primary) = selected_model(opts) else {
        return vec![];
    };
    if opts["minutesFallback"] != true {
        return vec![];
    }
    let mut seen = HashSet::from([primary.to_ascii_lowercase()]);
    let mut alternates: Vec<_> = ids
        .lines()
        .filter(|id| {
            let lower = id.to_ascii_lowercase();
            !lower.split(|c: char| !c.is_ascii_alphanumeric()).any(|t| {
                matches!(
                    t,
                    "embedding" | "embeddings" | "ocr" | "reranker" | "rerank"
                )
            }) && seen.insert(lower)
        })
        .collect();
    if primary.to_ascii_lowercase().contains("deepseek") {
        alternates.sort_by_key(|id| !id.to_ascii_lowercase().contains("glm"));
    }
    alternates.truncate(3);
    alternates
}

pub(super) struct Session<'a> {
    client: Client,
    pub minutes: bool,
    pub url: Url,
    pub key: &'a str,
    pub model: &'a str,
    pub alternates: Vec<&'a str>,
    send: &'a Transport<'a>,
}

impl<'a> Session<'a> {
    pub fn open(request: &'a Value, send: &'a Transport) -> Safe<Self> {
        let opts = &request["opts"];
        let listing = request["job"] == "modelsFetch";
        let model = if listing { "" } else { selected_model(opts)? };
        let key = request["key"].as_str().unwrap_or_default().trim();
        if key.is_empty() || key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("사내 API 키를 확인하세요.");
        }
        let alternates = if request["job"] == "minutesDraft" {
            draft_alternates(opts)
        } else {
            vec![]
        };
        if std::iter::once(model)
            .chain(alternates.iter().copied())
            .any(|id| id == key || sensitive(id, key))
        {
            return Err("모델 ID에서 인증 정보로 보이는 문자열을 제거하세요.");
        }
        let suffix = if listing {
            "/models"
        } else {
            "/chat/completions"
        };
        let url = endpoint(opts["baseURL"].as_str().ok_or(BAD_URL)?, suffix)?;
        let minutes = matches!(
            request["job"].as_str(),
            Some("minutesDraft" | "minutesRevise")
        );
        let mut builder = Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(if minutes { 180 } else { 60 }));
        if minutes {
            builder = builder.retry(reqwest::retry::never());
        }
        if !opts["caFile"].is_null() && opts["caFile"] != "" {
            let path = opts["caFile"].as_str().ok_or(BAD_CA)?;
            let pem = fs::read(path).map_err(|_| BAD_CA)?;
            let certs = Certificate::from_pem_bundle(&pem).map_err(|_| BAD_CA)?;
            if certs.is_empty() {
                return Err(BAD_CA);
            }
            for cert in certs {
                builder = builder.add_root_certificate(cert);
            }
        }
        let client = builder.build().map_err(|_| BAD_CA)?;
        Ok(Self {
            client,
            minutes,
            url,
            key,
            model,
            alternates,
            send,
        })
    }

    pub fn chat(&self, prompt: &str, data: Value, bad_reply: &'static str) -> Safe<Value> {
        let payload = json!({"model": self.model, "messages": [
            {"role": "system", "content": prompt},
            {"role": "user", "content": data.to_string()}
        ]});
        strict::content(&(self.send)(self, Some(payload))?, bad_reply)
    }

    pub fn models(&self) -> Safe<Value> {
        let reply = strict::parse(&(self.send)(self, None)?);
        let entries = reply
            .as_ref()
            .and_then(|v| v["data"].as_array())
            .ok_or("모델 목록 응답 형식을 확인하세요. 모델 ID를 직접 추가할 수도 있습니다.")?;
        let mut seen = HashSet::new();
        let models: Vec<_> = entries
            .iter()
            .filter_map(|entry| entry["id"].as_str())
            .filter(|id| {
                MODEL_ID.is_match(id)
                    && *id != self.key
                    && !sensitive(id, self.key)
                    && seen.insert(*id)
            })
            .take(MAX_MODELS)
            .collect();
        if models.is_empty() {
            return Err("사용 가능한 모델 ID를 찾지 못했습니다. 모델 ID를 직접 추가하세요.");
        }
        Ok(json!({"models": models}))
    }
}

fn request_error(error: reqwest::Error) -> Failure {
    if error.is_timeout() {
        Failure::timeout()
    } else if error.is_connect() {
        Failure::Stop("사내 API에 연결하지 못했습니다. 사내망과 서버 인증서, CA 설정을 확인하세요.")
    } else {
        Failure::Stop(NETWORK)
    }
}

pub(super) async fn https(
    session: &Session<'_>,
    payload: Option<Value>,
) -> Result<Vec<u8>, Failure> {
    let listing = payload.is_none();
    let request = match payload.as_ref() {
        Some(data) => session.client.post(session.url.clone()).json(data),
        None => session.client.get(session.url.clone()),
    };
    let mut response = request
        .bearer_auth(session.key)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(request_error)?;
    let status = response.status().as_u16();
    if session.minutes {
        if let Some(error) = Failure::transient(status, response.headers()) {
            return Err(error);
        }
    }
    let mut bytes = Vec::new();
    if matches!(status, 200 | 400) {
        let limit = if status == 200 {
            MAX_RESPONSE
        } else {
            MAX_ERROR
        };
        while let Some(chunk) = response.chunk().await.map_err(|err| {
            if status == 400 {
                Failure::Stop(REJECTED)
            } else {
                request_error(err)
            }
        })? {
            bytes.extend_from_slice(&chunk[..chunk.len().min(limit + 1 - bytes.len())]);
            if bytes.len() > limit {
                break;
            }
        }
    }
    response_body(status, listing, bytes).map_err(Failure::Stop)
}

pub(super) fn response_body(status: u16, listing: bool, body: impl Into<Vec<u8>>) -> Safe<Vec<u8>> {
    let limit = match status {
        200 => MAX_RESPONSE,
        400 => MAX_ERROR,
        404 | 405 | 501 if listing => {
            return Err("서버에서 모델 목록을 조회할 수 없습니다. 모델 ID를 직접 추가하세요.")
        }
        401 | 403 => return Err(UNAUTHORIZED),
        429 => return Err("사내 API 호출 한도에 도달했습니다. 잠시 후 다시 시도하세요."),
        _ => return Err(REJECTED),
    };
    let bytes = body.into();
    if bytes.len() > limit {
        return Err(if status == 400 {
            REJECTED
        } else {
            "사내 모델 응답이 너무 큽니다."
        });
    }
    if status == 400 {
        let error = strict::parse(&bytes).ok_or(REJECTED)?;
        let code = [
            "/code",
            "/errorCode",
            "/error_code",
            "/error/code",
            "/error",
        ]
        .into_iter()
        .find_map(|path| error.pointer(path).and_then(Value::as_str));
        return Err(match code {
            Some("API_UNAUTHORIZED") => UNAUTHORIZED,
            _ => REJECTED,
        });
    }
    Ok(bytes)
}
