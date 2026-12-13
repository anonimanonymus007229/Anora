//! One shared HTTP agent: connection reuse, sane timeouts, a desktop UA.

use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::Value;

pub const CHROME_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36";

pub fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(30))
            .user_agent(CHROME_UA)
            .build()
    })
}

/// Turns a ureq error into one that says what the server answered.
pub fn describe(err: ureq::Error) -> anyhow::Error {
    match err {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let snippet: String = body.chars().take(300).collect();
            anyhow::anyhow!("HTTP {code}: {snippet}")
        }
        other => anyhow::anyhow!(other),
    }
}

pub fn get_json(url: &str, headers: &[(&str, &str)]) -> Result<Value> {
    let mut req = agent().get(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let resp = req.call().map_err(describe).with_context(|| redact(url))?;
    resp.into_json().context("reading JSON")
}

pub fn get_text(url: &str, headers: &[(&str, &str)]) -> Result<String> {
    let mut req = agent().get(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let resp = req.call().map_err(describe).with_context(|| redact(url))?;
    resp.into_string().context("reading body")
}

pub fn post_json(url: &str, headers: &[(&str, &str)], body: &Value) -> Result<Value> {
    let mut req = agent().post(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let resp = req.send_json(body.clone()).map_err(describe).with_context(|| redact(url))?;
    resp.into_json().context("reading JSON")
}

pub fn post_form(url: &str, headers: &[(&str, &str)], form: &[(&str, &str)]) -> Result<Value> {
    let mut req = agent().post(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let resp = req.send_form(form).map_err(describe).with_context(|| redact(url))?;
    let text = resp.into_string()?;
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).with_context(|| format!("not JSON: {}", text.chars().take(200).collect::<String>()))
}

pub fn get_bytes(url: &str, limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let resp = agent().get(url).call().map_err(describe).with_context(|| redact(url))?;
    let mut out = Vec::new();
    resp.into_reader().take(limit).read_to_end(&mut out)?;
    if out.is_empty() {
        bail!("empty response");
    }
    Ok(out)
}

/// A URL with its path and query hidden, for logs: both can carry a private token.
pub fn redact(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(u) => format!("{}://{}/…", u.scheme(), u.host_str().unwrap_or("?")),
        Err(_) => "<url>".into(),
    }
}
