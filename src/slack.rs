//! Posting a message to a Slack channel.
//!
//! Takes either a user token (`xoxp-…`, user scope `chat:write`), which posts as you in the
//! channel named in the config (`"slack": {"channel": "C0123ABCD", "name": "my-team"}`), or an
//! incoming webhook URL (`https://hooks.slack.com/services/…`), which posts as its app in the
//! channel picked when the webhook was made. From `VAGLIO_SLACK_TOKEN`, or from the macOS Keychain
//! item `vaglio-slack` (any account, password = the token or the URL).

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::config;

const KEYCHAIN_SERVICE: &str = "vaglio-slack";
const POST_MESSAGE: &str = "https://slack.com/api/chat.postMessage";
const AUTH_TEST: &str = "https://slack.com/api/auth.test";

enum Credential {
    Token(String),
    Webhook(String),
}

fn credential() -> Option<Credential> {
    let secret = std::env::var("VAGLIO_SLACK_TOKEN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| crate::pr::keychain(KEYCHAIN_SERVICE).map(|item| item.secret))?;
    let secret = secret.trim().to_string();
    Some(if secret.starts_with("https://") { Credential::Webhook(secret) } else { Credential::Token(secret) })
}

/// Whether a message can go out: a webhook, or a token and a channel to post it in.
pub fn configured() -> bool {
    match credential() {
        Some(Credential::Webhook(_)) => true,
        Some(Credential::Token(_)) => config::get().slack_channel.is_some(),
        None => false,
    }
}

/// `#my-team`: the channel's name from the config, else its id, else just Slack.
pub fn channel_label() -> String {
    let c = config::get();
    match c.slack_name.as_deref().or(c.slack_channel.as_deref()) {
        Some(name) => format!("#{}", name.trim_start_matches('#')),
        None => "Slack".into(),
    }
}

/// Slack reads `&`, `<` and `>` as markup in a message's text.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

struct Reply {
    code: String,
    headers: String,
    body: String,
}

/// One JSON POST. `secret` is a line of curl's config (the auth header, or the webhook URL
/// itself), fed on stdin, never on its command line, where `ps` would show it.
fn post(secret: &str, url: Option<&str>, body: &Value) -> Result<Reply, String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--max-time", "15", "-D", "-", "-w", "\n%{http_code}", "--config", "-", "-X", "POST"])
        .args(["-H", "Content-Type: application/json; charset=utf-8", "--data-binary", &body.to_string()]);
    if let Some(url) = url {
        cmd.arg(url);
    }
    let child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let Ok(mut child) = child else { return Err("curl non trovato".into()) };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{secret}");
    }
    let Ok(out) = child.wait_with_output() else { return Err("curl interrotto".into()) };
    if !out.status.success() {
        return Err(format!("Slack: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (rest, code) = text.rsplit_once('\n').unwrap_or(("", &text));
    let (headers, body) = rest.split_once("\r\n\r\n").unwrap_or(("", rest));
    Ok(Reply { code: code.trim().to_string(), headers: headers.to_string(), body: body.to_string() })
}

/// Posts `text`. Returns why it did not go out.
pub fn send(text: &str) -> Result<(), String> {
    let text = escape(text);
    match credential() {
        None => Err(format!("Slack: manca il token (elemento {KEYCHAIN_SERVICE} nel portachiavi, vedi README)")),
        Some(Credential::Webhook(url)) => {
            let reply = post(&format!("url = \"{url}\""), None, &serde_json::json!({ "text": text }))?;
            match reply.code.as_str() {
                "200" => Ok(()),
                code => Err(format!("Slack webhook {code}: {}", reply.body.trim())),
            }
        }
        Some(Credential::Token(token)) => {
            let Some(channel) = config::get().slack_channel.clone() else {
                return Err("Slack: manca il canale nel config (slack.channel)".into());
            };
            let body = serde_json::json!({ "channel": channel, "text": text });
            let reply = post(&format!("header = \"Authorization: Bearer {token}\""), Some(POST_MESSAGE), &body)?;
            let json: Value = serde_json::from_str(&reply.body).unwrap_or(Value::Null);
            match json["ok"].as_bool() {
                Some(true) => Ok(()),
                _ => Err(api_error(&reply.code, &json)),
            }
        }
    }
}

/// What a refused Web API call says, for the popup.
fn api_error(code: &str, json: &Value) -> String {
    let Some(error) = json["error"].as_str() else { return format!("Slack {code}: risposta inattesa") };
    let channel = channel_label();
    match error {
        "missing_scope" => format!("Slack: al token manca lo scope {}", json["needed"].as_str().unwrap_or("chat:write")),
        "invalid_auth" | "not_authed" | "token_revoked" | "token_expired" | "account_inactive" => {
            "Slack: token sbagliato, scaduto o revocato".into()
        }
        "channel_not_found" => format!("Slack: canale {channel} non trovato (se è privato serve il suo id)"),
        "not_in_channel" => format!("Slack: non sei nel canale {channel}"),
        "is_archived" => format!("Slack: il canale {channel} è archiviato"),
        "ratelimited" => "Slack: troppe richieste, riprova tra poco".into(),
        other => format!("Slack: {other}"),
    }
}

/// `vaglio --check-slack`: whether a message would go out, without posting one. A token is asked
/// who it is and which scopes it has; a webhook gets an empty message, which Slack refuses with
/// `no_text` when the URL is good.
pub fn check() -> (bool, String) {
    match credential() {
        None => (false, format!("nessun token: manca l'elemento {KEYCHAIN_SERVICE} nel portachiavi (o VAGLIO_SLACK_TOKEN)")),
        Some(Credential::Webhook(url)) => match post(&format!("url = \"{url}\""), None, &serde_json::json!({})) {
            Err(e) => (false, e),
            Ok(reply) if reply.code == "400" && reply.body.contains("no_text") => {
                (true, format!("webhook ok: i messaggi vanno nel canale scelto alla sua creazione ({})", channel_label()))
            }
            Ok(reply) => (false, format!("webhook {}: {}", reply.code, reply.body.trim())),
        },
        Some(Credential::Token(token)) => {
            let reply = match post(&format!("header = \"Authorization: Bearer {token}\""), Some(AUTH_TEST), &serde_json::json!({})) {
                Ok(reply) => reply,
                Err(e) => return (false, e),
            };
            let json: Value = serde_json::from_str(&reply.body).unwrap_or(Value::Null);
            if json["ok"].as_bool() != Some(true) {
                return (false, api_error(&reply.code, &json));
            }
            let who = format!("{} su {}", json["user"].as_str().unwrap_or("?"), json["team"].as_str().unwrap_or("?"));
            if let Some(scopes) = header(&reply.headers, "x-oauth-scopes")
                && !scopes.split(',').any(|s| s.trim() == "chat:write")
            {
                return (false, format!("token di {who}, ma senza lo scope chat:write (ha: {scopes})"));
            }
            match config::get().slack_channel {
                None => (false, format!("token ok ({who}), ma manca il canale nel config (slack.channel)")),
                Some(_) => (true, format!("token ok: scrive come {who} in {}", channel_label())),
            }
        }
    }
}

fn header(headers: &str, name: &str) -> Option<String> {
    headers.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_the_characters_slack_reads_as_markup() {
        assert_eq!(escape("a < b && c > d"), "a &lt; b &amp;&amp; c &gt; d");
        assert_eq!(escape("https://example.com/x?a=1"), "https://example.com/x?a=1");
    }

    #[test]
    fn finds_a_header_whatever_its_case() {
        let headers = "HTTP/2 200\r\ncontent-type: application/json\r\nX-OAuth-Scopes: chat:write,users:read";
        assert_eq!(header(headers, "x-oauth-scopes").as_deref(), Some("chat:write,users:read"));
        assert_eq!(header(headers, "x-accepted-oauth-scopes"), None);
    }
}
