//! Chiamate a Jev di TypeSafe AI: `POST https://api.typesafe.ai/v1/systemone`.
//!
//! Richiesta `{ model, state, questions }`, con `questions` per id:
//! `{ type, instructions, criteria }`. Risposta `{ model, answers, usage }`, con
//! `answers` per lo stesso id. I nomi dei campi vengono dai client della
//! comunità (OpenJev, claude-jev-mod), non dalla specifica di TypeSafe: per
//! questo chi legge le risposte (`super::read_outcome`) tollera i campi che
//! mancano invece di rifiutare tutto.

use std::time::Duration;

use anyhow::Result;
use serde_json::{Map, Value, json};

pub const ENDPOINT: &str = "https://api.typesafe.ai/v1/systemone";
pub const MODEL: &str = "jev-latest";
/// Tentativi in più dopo un errore passeggero: troppe richieste, server, rete.
const RETRIES: u32 = 2;

pub struct Reply {
    pub model: String,
    pub answers: Map<String, Value>,
    /// Token mandati: TypeSafe fa pagare solo quelli.
    pub input_tokens: u64,
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// Chiave rifiutata (401, 403).
    Key,
    /// Credito finito (402).
    Credit,
    /// Il resto, con il testo da mostrare.
    Other(String),
}

impl Failure {
    /// Con la stessa chiave non serve riprovare sugli altri messaggi.
    pub fn fatal(&self) -> bool {
        matches!(self, Failure::Key | Failure::Credit)
    }

    pub fn text(&self) -> String {
        match self {
            Failure::Key => "TypeSafe non accetta la chiave: controllala nella sezione Jev".into(),
            Failure::Credit => "il credito di TypeSafe è finito: ricaricalo su console.typesafe.ai".into(),
            Failure::Other(t) => t.clone(),
        }
    }
}

pub fn http() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("Postamon/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()?)
}

/// Indirizzo da chiamare: nelle copie di sviluppo si può cambiare con
/// `POSTAMON_JEV_URL`, per provare con un server finto.
pub fn endpoint() -> String {
    if cfg!(debug_assertions)
        && let Ok(url) = std::env::var("POSTAMON_JEV_URL")
        && !url.trim().is_empty()
    {
        return url.trim().to_string();
    }
    ENDPOINT.to_string()
}

pub async fn ask(http: &reqwest::Client, endpoint: &str, key: &str, state: &str, questions: &Value) -> Result<Reply, Failure> {
    let body = json!({ "model": MODEL, "state": state, "questions": questions });
    let mut attempt = 0;
    loop {
        let passing = match http.post(endpoint).bearer_auth(key).json(&body).send().await {
            Ok(res) => {
                let status = res.status().as_u16();
                let text = res.text().await.unwrap_or_default();
                match status {
                    200..=299 => return parse(&text),
                    401 | 403 => return Err(Failure::Key),
                    402 => return Err(Failure::Credit),
                    429 => "TypeSafe ha ricevuto troppe richieste: riprova fra poco".to_string(),
                    500..=599 => format!("TypeSafe non è disponibile in questo momento ({status})"),
                    _ => return Err(Failure::Other(format!("TypeSafe ha rifiutato la richiesta ({status}): {}", reason(&text)))),
                }
            }
            Err(e) if e.is_timeout() => "TypeSafe non ha risposto in tempo".to_string(),
            Err(e) if e.is_connect() => "TypeSafe non è raggiungibile: controlla la connessione a internet".to_string(),
            Err(e) => format!("chiamata a TypeSafe non riuscita: {e}"),
        };
        if attempt >= RETRIES {
            return Err(Failure::Other(passing));
        }
        attempt += 1;
        tokio::time::sleep(Duration::from_millis(500 * 3u64.pow(attempt - 1))).await;
    }
}

fn parse(text: &str) -> Result<Reply, Failure> {
    let v: Value = serde_json::from_str(text)
        .map_err(|_| Failure::Other(format!("risposta di TypeSafe non leggibile: {}", short(text))))?;
    let Some(answers) = v.get("answers").and_then(Value::as_object) else {
        return Err(Failure::Other(format!("risposta di TypeSafe senza le risposte: {}", short(text))));
    };
    Ok(Reply {
        model: v.get("model").and_then(Value::as_str).unwrap_or(MODEL).to_string(),
        answers: answers.clone(),
        input_tokens: v.pointer("/usage/input_tokens").and_then(Value::as_u64).unwrap_or(0),
    })
}

/// Il messaggio d'errore di TypeSafe, nelle forme usate dai server di API.
fn reason(text: &str) -> String {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return short(text);
    };
    let found = v
        .pointer("/error/message")
        .or_else(|| v.get("error").filter(|e| e.is_string()))
        .or_else(|| v.pointer("/errors/0/message"))
        .or_else(|| v.get("message"))
        .or_else(|| v.pointer("/detail/0/msg"))
        .or_else(|| v.get("detail").filter(|d| d.is_string()));
    match found.and_then(Value::as_str) {
        Some(s) => short(s),
        None => short(text),
    }
}

fn short(text: &str) -> String {
    let t = text.trim();
    if t.is_empty() {
        return "nessun dettaglio".into();
    }
    match t.char_indices().nth(300) {
        Some((i, _)) => format!("{}…", &t[..i]),
        None => t.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_answers_model_and_tokens() {
        let r = parse(r#"{"model":"jev-1.14","answers":{"q_a":{"type":"choice","choice":"Fatture"}},"usage":{"input_tokens":812}}"#)
            .unwrap();
        assert_eq!(r.model, "jev-1.14");
        assert_eq!(r.input_tokens, 812);
        assert!(r.answers.contains_key("q_a"));
        // Senza modello e consumi vale lo stesso
        let r = parse(r#"{"answers":{}}"#).unwrap();
        assert_eq!((r.model.as_str(), r.input_tokens), (MODEL, 0));
        assert!(parse(r#"{"result":1}"#).is_err());
        assert!(parse("<html>").is_err());
    }

    #[test]
    fn error_messages_in_the_usual_shapes() {
        assert_eq!(reason(r#"{"error":{"message":"state too long"}}"#), "state too long");
        assert_eq!(reason(r#"{"error":"bad model"}"#), "bad model");
        assert_eq!(reason(r#"{"errors":[{"message":"criteria missing"}]}"#), "criteria missing");
        assert_eq!(reason(r#"{"detail":[{"msg":"field required"}]}"#), "field required");
        assert_eq!(reason("Bad Gateway"), "Bad Gateway");
        assert_eq!(reason(""), "nessun dettaglio");
    }
}
