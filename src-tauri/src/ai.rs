//! Talking to the user's own LLM endpoint. Two wire formats are supported:
//! OpenAI-compatible chat completions and Anthropic-compatible messages.

use crate::config::Config;
use serde_json::{json, Value};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// A bubble is a sentence, not a paragraph; anything longer gets cut.
const MAX_CHARS: usize = 90;

#[derive(Debug)]
pub enum AiError {
    MissingKey,
    Network(String),
    Status(u16, String),
    BadBody(String),
    Empty,
}

impl std::fmt::Display for AiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AiError::MissingKey => write!(f, "还没有填 API Key"),
            AiError::Network(msg) => write!(f, "网络请求失败：{msg}"),
            AiError::Status(code, msg) => write!(f, "接口返回 {code}：{msg}"),
            AiError::BadBody(msg) => write!(f, "看不懂接口返回：{msg}"),
            AiError::Empty => write!(f, "接口返回了空内容"),
        }
    }
}

/// Anthropic clients expect the full `/v1/messages` path, but people paste the
/// base URL; both forms must work.
pub fn build_url(cfg: &Config) -> String {
    let base = cfg.endpoint.trim().trim_end_matches('/');
    if cfg.protocol == "anthropic" && !base.ends_with("/v1/messages") {
        format!("{base}/v1/messages")
    } else {
        base.to_string()
    }
}

pub fn build_body(cfg: &Config, prompt: &str) -> Value {
    if cfg.protocol == "anthropic" {
        json!({
            "model": cfg.model,
            "max_tokens": 160,
            "temperature": 1.0,
            "system": cfg.persona,
            "messages": [{ "role": "user", "content": prompt }]
        })
    } else {
        json!({
            "model": cfg.model,
            "max_tokens": 160,
            "temperature": 1.0,
            "messages": [
                { "role": "system", "content": cfg.persona },
                { "role": "user", "content": prompt }
            ]
        })
    }
}

fn text_of(content: &Value) -> Option<String> {
    if let Some(text) = content.as_str() {
        return Some(text.to_string());
    }
    let parts: Vec<&str> = content
        .as_array()?
        .iter()
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(""))
    }
}

/// Pulls the sentence out of either response shape.
pub fn parse_text(protocol: &str, body: &Value) -> Option<String> {
    let raw = if protocol == "anthropic" {
        body.get("content")
            .and_then(Value::as_array)
            .and_then(|items| items.iter().find_map(|item| text_of(item.get("text")?)))
    } else {
        body.get("choices")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .and_then(|choice| choice.get("message"))
            .and_then(|message| message.get("content"))
            .and_then(text_of)
    }?;

    let cleaned = tidy(&raw);
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

/// Best-effort human readable error for the status codes both providers use.
pub fn parse_error(body: &Value) -> Option<String> {
    body.pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| {
            body.pointer("/base_resp/status_msg")
                .and_then(Value::as_str)
        })
        .or_else(|| body.get("message").and_then(Value::as_str))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Bubbles are a single short paragraph: collapse newlines, drop wrapping
/// quotes, and cut over-long answers instead of overflowing the bubble.
fn tidy(raw: &str) -> String {
    let flat = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let unquoted = flat
        .trim_matches(|c| c == '"' || c == '“' || c == '”' || c == '「' || c == '」')
        .trim();
    let mut out: String = unquoted.chars().take(MAX_CHARS).collect();
    if unquoted.chars().count() > MAX_CHARS {
        out.push('…');
    }
    out
}

pub async fn request_line(
    http: &reqwest::Client,
    cfg: &Config,
    prompt: &str,
) -> Result<String, AiError> {
    if !cfg.has_api_key() {
        return Err(AiError::MissingKey);
    }

    let url = build_url(cfg);
    let body = build_body(cfg, prompt);

    let mut last_error = AiError::Network("请求没有发出去".into());
    // One retry covers the common transient failure (flaky Wi-Fi / cold DNS)
    // without pretending to be a resilient queue.
    for attempt in 0..2 {
        let mut req = http.post(&url).json(&body);
        req = if cfg.protocol == "anthropic" {
            req.header("x-api-key", cfg.api_key.trim())
                .header("anthropic-version", "2023-06-01")
        } else {
            req.bearer_auth(cfg.api_key.trim())
        };

        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                let parsed: Value = resp
                    .json()
                    .await
                    .map_err(|e| AiError::BadBody(e.to_string()))?;
                return parse_text(&cfg.protocol, &parsed).ok_or(AiError::Empty);
            }
            Ok(resp) => {
                let status = resp.status().as_u16();
                let text = resp.text().await.unwrap_or_default();
                let detail = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| parse_error(&v))
                    .unwrap_or_else(|| text.chars().take(120).collect());
                // 4xx means "the settings are wrong" — retrying cannot help.
                if status < 500 {
                    return Err(AiError::Status(status, detail));
                }
                last_error = AiError::Status(status, detail);
            }
            Err(err) => {
                last_error = if err.is_timeout() {
                    AiError::Network("超时".into())
                } else {
                    AiError::Network(err.to_string())
                };
            }
        }

        if attempt == 0 {
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
    }
    Err(last_error)
}

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anthropic_url_gets_the_messages_path_once() {
        let cfg = Config {
            protocol: "anthropic".into(),
            endpoint: "https://api.minimaxi.com/anthropic".into(),
            ..Config::default()
        };
        assert_eq!(
            build_url(&cfg),
            "https://api.minimaxi.com/anthropic/v1/messages"
        );

        let already = Config {
            endpoint: "https://api.minimaxi.com/anthropic/v1/messages".into(),
            ..cfg.clone()
        };
        assert_eq!(
            build_url(&already),
            "https://api.minimaxi.com/anthropic/v1/messages"
        );
    }

    #[test]
    fn openai_url_is_left_alone() {
        let cfg = Config::default();
        assert_eq!(build_url(&cfg), cfg.endpoint);
    }

    #[test]
    fn parses_openai_string_content() {
        let body = json!({ "choices": [{ "message": { "content": " 嗷呜，先喝口水。 " } }] });
        assert_eq!(
            parse_text("openai", &body).as_deref(),
            Some("嗷呜，先喝口水。")
        );
    }

    #[test]
    fn parses_openai_array_content() {
        let body = json!({ "choices": [{ "message": { "content": [{ "type": "text", "text": "贴贴" }] } }] });
        assert_eq!(parse_text("openai", &body).as_deref(), Some("贴贴"));
    }

    #[test]
    fn parses_anthropic_content() {
        let body = json!({ "content": [{ "type": "text", "text": "抱抱你。" }] });
        assert_eq!(parse_text("anthropic", &body).as_deref(), Some("抱抱你。"));
    }

    #[test]
    fn empty_payload_is_reported_as_empty() {
        assert!(parse_text("openai", &json!({})).is_none());
        assert!(parse_text("anthropic", &json!({ "content": [] })).is_none());
    }

    #[test]
    fn long_answers_are_shortened() {
        let long = "嗷".repeat(200);
        let body = json!({ "choices": [{ "message": { "content": long } }] });
        let text = parse_text("openai", &body).unwrap();
        assert_eq!(text.chars().count(), MAX_CHARS + 1);
        assert!(text.ends_with('…'));
    }

    #[test]
    fn newlines_collapse_to_one_line() {
        let body = json!({ "choices": [{ "message": { "content": "第一行\n\n第二行" } }] });
        assert_eq!(
            parse_text("openai", &body).as_deref(),
            Some("第一行 第二行")
        );
    }

    #[test]
    fn provider_errors_are_extracted() {
        let openai = json!({ "error": { "message": "Incorrect API key" } });
        assert_eq!(parse_error(&openai).as_deref(), Some("Incorrect API key"));
        let minimax = json!({ "base_resp": { "status_msg": "invalid api key" } });
        assert_eq!(parse_error(&minimax).as_deref(), Some("invalid api key"));
    }

    #[test]
    fn end_to_end_against_a_local_server() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let body = r#"{"choices":[{"message":{"content":"嗷呜，歇会儿。"}}]}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });

        let cfg = Config {
            api_key: "sk-test".into(),
            endpoint: format!("http://127.0.0.1:{port}/v1/chat"),
            ..Config::default()
        };

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let line = runtime
            .block_on(request_line(&http_client(), &cfg, "在吗"))
            .expect("local server answers");
        assert_eq!(line, "嗷呜，歇会儿。");
    }

    #[test]
    fn missing_key_fails_fast() {
        let cfg = Config::default();
        assert!(AiError::MissingKey.to_string().contains("API Key"));
        assert!(!cfg.has_api_key());
    }
}
