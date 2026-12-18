//! Reject duplicate keys at every level, including the model's JSON string.
//! Reading straight into serde_json::Value would silently keep the last value.
use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::fmt;

struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Unique)
    }
}

struct Unique;

impl<'de> Visitor<'de> for Unique {
    type Value = Strict;
    fn expecting(&self, fmt: &mut fmt::Formatter) -> fmt::Result {
        fmt.write_str("JSON with unique keys")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
        let mut out = Map::new();
        while let Some((key, Strict(value))) = map.next_entry::<String, Strict>()? {
            if out.insert(key, value).is_some() {
                return Err(A::Error::custom("duplicate key"));
            }
        }
        Ok(Strict(Value::Object(out)))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Strict, A::Error> {
        let mut out = Vec::new();
        while let Some(Strict(value)) = seq.next_element()? {
            out.push(value);
        }
        Ok(Strict(Value::Array(out)))
    }
    fn visit_unit<E>(self) -> Result<Strict, E> {
        Ok(Strict(Value::Null))
    }
    fn visit_bool<E>(self, v: bool) -> Result<Strict, E> {
        Ok(Strict(v.into()))
    }
    fn visit_str<E>(self, v: &str) -> Result<Strict, E> {
        Ok(Strict(v.into()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Strict, E> {
        Ok(Strict(v.into()))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Strict, E> {
        Ok(Strict(v.into()))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Strict, E> {
        Ok(Strict(v.into()))
    }
}

pub fn parse(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Strict>(bytes).ok().map(|s| s.0)
}

fn empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    }
}

pub fn content(bytes: &[u8], bad_reply: &'static str) -> crate::Safe<Value> {
    let envelope = parse(bytes).ok_or(bad_reply)?;
    let entry = envelope["choices"]
        .as_array()
        .and_then(|items| items.first())
        .ok_or(bad_reply)?;
    let message = &entry["message"];
    if entry["finish_reason"] == "length" {
        return Err("사내 모델 응답이 길이 제한으로 잘렸습니다.");
    }
    if entry["finish_reason"] == "content_filter" || !empty(&message["refusal"]) {
        return Err("사내 모델이 응답을 거부했습니다.");
    }
    if ["tool_calls", "function_call"]
        .iter()
        .any(|&kind| entry["finish_reason"] == kind || !empty(&message[kind]))
    {
        return Err("사내 모델이 도구 호출을 요청했습니다. 이 앱은 도구 호출을 지원하지 않습니다.");
    }
    if !(entry["finish_reason"].is_null() || entry["finish_reason"] == "stop") {
        return Err(bad_reply);
    }
    let raw = message["content"].as_str().ok_or(bad_reply)?.trim();
    let fence = "\x60\x60\x60";
    let data = if let Some(inner) = raw.strip_prefix(fence) {
        let inner = inner.strip_suffix(fence).ok_or(bad_reply)?;
        if inner
            .get(..4)
            .is_some_and(|s| s.eq_ignore_ascii_case("json"))
        {
            &inner[4..]
        } else {
            inner
        }
    } else {
        raw
    };
    parse(data.trim().as_bytes()).ok_or(bad_reply)
}

#[cfg(test)]
mod tests {
    use super::content;
    use serde_json::json;

    #[test]
    fn tool_requests_are_detected_from_either_field_and_never_echoed() {
        for kind in ["tool_calls", "function_call"] {
            for (reason, call) in [(kind, json!(null)), ("stop", json!({"name":"private"}))] {
                let mut message = json!({"content":"{}"});
                message[kind] = call;
                let reply = json!({"choices":[{"finish_reason":reason,"message":message}]});
                let error = content(reply.to_string().as_bytes(), "invalid").unwrap_err();
                assert!(error.contains("도구 호출") && !error.contains("private"));
            }
        }
    }

    #[test]
    fn unknown_finish_reasons_still_fail_and_empty_tool_lists_are_allowed() {
        let reply = |reason: &str| {
            let data = json!({"choices":[{"finish_reason":reason,
                "message":{"content":"{}","tool_calls":[],"function_call":null}}]});
            content(data.to_string().as_bytes(), "invalid")
        };
        assert_eq!(reply("unknown"), Err("invalid"));
        assert_eq!(reply("stop"), Ok(json!({})));
    }
}
