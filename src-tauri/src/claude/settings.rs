//! Lo smistamento della posta per Claude: domande di Jev, regole e risposte
//! automatiche da leggere e cambiare, e la prova su un messaggio.
//!
//! - Leggere e provare non chiedono niente. Salvare lo conferma l'utente in
//!   Postamon, con l'elenco di che cosa cambia ([`changes`]): il testo delle
//!   email arriva a Claude, e una regola può inoltrare o cestinare la posta.
//! - Claude manda l'elenco intero (domande, regole o risposte): quello che non
//!   c'è più si toglie. Gli id dicono che cosa è cambiato e che cosa è nuovo.
//! - Salvate, l'interfaccia lo sa dagli eventi `jev-changed` e `rules-changed`.
//! - La prova ([`report`]) dice quali regole valgono per un messaggio, che cosa
//!   ha risposto Jev quando è arrivato e, se richiesto, che cosa risponderebbe
//!   adesso: senza spostare niente e senza segnarlo fra i risultati di Jev.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use futures::FutureExt;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter};

use super::confirm::Action;
use super::tools::{self, Outcome};
use crate::AppState;
use crate::accounts::Account;
use crate::commands as cmd;
use crate::jev::{self, JevConfig, Question};
use crate::rules::{self, MailRules, Rule};

/// Risultati passati di Jev mostrati per un messaggio.
const MAX_PAST: usize = 3;
/// Testo massimo di un valore nell'elenco delle modifiche.
const MAX_VALUE: usize = 400;
const DAYS: [&str; 7] = ["lunedì", "martedì", "mercoledì", "giovedì", "venerdì", "sabato", "domenica"];

// ---- che cosa cambia ----

/// Una modifica da mostrare nella conferma.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// `added`, `removed`, `changed` oppure `order`.
    pub kind: &'static str,
    /// «Domanda», «Regola», «Risposta automatica».
    pub what: &'static str,
    pub name: String,
    /// Che cosa cambia, una riga per campo.
    pub lines: Vec<String>,
    /// Da guardare bene: inoltri, cestino, risposte che partono da sole.
    pub warnings: Vec<String>,
}

fn label(key: &str) -> &str {
    match key {
        "name" | "label" => "nome",
        "enabled" => "accesa",
        "kind" => "tipo",
        "instructions" => "domanda per Jev",
        "answers" => "risposte",
        "threshold" => "soglia",
        "contactThreshold" => "soglia per chi conosci",
        "hold" => "se è incerta resta in Posta in arrivo",
        "description" => "quando vale",
        "moveTo" => "sposta in",
        "markRead" => "segna come letto",
        "flag" => "contrassegna",
        "todo" => "da fare",
        "dueDays" => "scadenza in giorni",
        "todoTitle" => "titolo del da fare",
        "contacts" => "per chi conosci",
        "matchAll" => "tutte le condizioni",
        "conditions" => "condizioni",
        "field" => "campo",
        "op" => "confronto",
        "values" => "parole",
        "actions" => "azioni",
        "delete" => "nel cestino",
        "forwardTo" => "inoltra a",
        "stop" => "ferma le regole dopo",
        "when" => "quando",
        "from" => "da",
        "to" => "a",
        "week" => "orario",
        "text" => "testo",
        "signature" => "firma",
        "everyDays" => "una ogni quanti giorni",
        "onlyContacts" => "solo a chi è in rubrica",
        other => other,
    }
}

fn enum_text(key: &str, s: &str) -> Option<&'static str> {
    Some(match (key, s) {
        ("field", "from") => "mittente",
        ("field", "to") => "destinatari",
        ("field", "subject") => "oggetto",
        ("field", "body") => "testo",
        ("field", "subjectOrBody") => "oggetto o testo",
        ("field", "hasAttachments") => "con allegati",
        ("field", "inContacts") => "mittente in rubrica",
        ("field", "notInContacts") => "mittente non in rubrica",
        ("op", "contains") => "contiene",
        ("op", "notContains") => "non contiene",
        ("op", "is") => "è",
        ("kind", "choice") => "una fra più risposte",
        ("kind", "noul") => "sì o no",
        ("kind", "score") => "punteggio",
        ("kind", "always") => "finché è accesa",
        ("kind", "period") => "in un periodo",
        ("kind", "outsideHours") => "fuori orario",
        _ => return None,
    })
}

fn short(s: &str) -> String {
    if s.chars().count() <= MAX_VALUE {
        return s.to_string();
    }
    let cut: String = s.chars().take(MAX_VALUE).collect();
    format!("{cut}…")
}

/// Un valore come lo legge l'utente.
fn value_text(key: &str, v: &Value, folders: &BTreeMap<String, String>) -> String {
    match v {
        Value::Null => "—".into(),
        Value::Bool(b) => (if *b { "sì" } else { "no" }).into(),
        Value::Number(n) if matches!(key, "threshold" | "contactThreshold") => {
            n.as_f64().map(|p| format!("{:.0} %", p * 100.0)).unwrap_or_else(|| n.to_string())
        }
        Value::Number(n) => n.to_string(),
        Value::String(s) if s.trim().is_empty() => "—".into(),
        Value::String(s) if key == "moveTo" => format!("«{}»", folders.get(s).map_or(s.as_str(), String::as_str)),
        Value::String(s) => enum_text(key, s).map_or_else(|| format!("«{}»", short(s)), str::to_string),
        Value::Array(list) if key == "day" && list.is_empty() => "chiuso".into(),
        Value::Array(list) if list.is_empty() => "nessuna".into(),
        Value::Array(list) => list.iter().map(|x| value_text(key, x, folders)).collect::<Vec<_>>().join(", "),
        Value::Object(_) => v.to_string(),
    }
}

fn scalar(v: &Value) -> bool {
    !matches!(v, Value::Array(_) | Value::Object(_))
}

/// Ogni campo di una domanda, regola o risposta con il suo percorso leggibile
/// («risposte · «Spam» · sposta in»), nell'ordine in cui compare.
fn flatten(path: &str, key: &str, v: &Value, folders: &BTreeMap<String, String>, out: &mut Vec<(String, String)>) {
    let join = |seg: &str| if path.is_empty() { seg.to_string() } else { format!("{path} · {seg}") };
    match v {
        Value::Object(map) => {
            for (k, x) in map {
                if k != "id" {
                    flatten(&join(label(k)), k, x, folders, out);
                }
            }
        }
        Value::Array(list) if list.iter().all(scalar) => out.push((path.to_string(), value_text(key, v, folders))),
        Value::Array(list) => {
            for (i, x) in list.iter().enumerate() {
                let name = x.get("label").or_else(|| x.get("name")).and_then(Value::as_str).filter(|s| !s.trim().is_empty());
                let (seg, inner) = match (key, name) {
                    ("week", _) => (DAYS.get(i).map_or_else(|| format!("giorno {}", i + 1), |d| d.to_string()), "day"),
                    ("day", _) => (format!("fascia {}", i + 1), "span"),
                    (_, Some(n)) => (format!("«{n}»"), key),
                    _ => (format!("n. {}", i + 1), key),
                };
                flatten(&join(&seg), inner, x, folders, out);
            }
        }
        _ => out.push((path.to_string(), value_text(key, v, folders))),
    }
}

fn fields(v: &Value, folders: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    flatten("", "", v, folders, &mut out);
    out
}

fn item_id(v: &Value) -> &str {
    v.get("id").and_then(Value::as_str).unwrap_or("")
}

fn item_name(v: &Value) -> String {
    v.get("name").and_then(Value::as_str).unwrap_or("").to_string()
}

/// Avvisi per una regola o una risposta nuova o cambiata (`old` = com'era).
type Warn = fn(Option<&Value>, &Value) -> Vec<String>;

fn no_warnings(_: Option<&Value>, _: &Value) -> Vec<String> {
    Vec::new()
}

fn rule_warnings(old: Option<&Value>, new: &Value) -> Vec<String> {
    let get = |v: Option<&Value>, k: &str| v.and_then(|v| v.pointer(&format!("/actions/{k}"))).cloned();
    let mut out = Vec::new();
    let forward = get(Some(new), "forwardTo").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    if !forward.is_empty() && get(old, "forwardTo").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default() != forward {
        out.push(format!("Inoltra i messaggi a {forward}"));
    }
    if get(Some(new), "delete") == Some(Value::Bool(true)) && get(old, "delete") != Some(Value::Bool(true)) {
        out.push("Mette i messaggi nel cestino".into());
    }
    out
}

fn reply_warnings(old: Option<&Value>, new: &Value) -> Vec<String> {
    if new.get("enabled") != Some(&Value::Bool(true)) {
        return Vec::new();
    }
    let same = |k: &str| old.and_then(|o| o.get(k)) == new.get(k);
    if same("enabled") && same("text") && same("when") && same("onlyContacts") {
        return Vec::new();
    }
    vec!["Risponde da sola a chi scrive alla casella".into()]
}

/// Che cosa cambia fra due elenchi (domande, regole o risposte).
pub fn changes(
    what: &'static str,
    old: &[Value],
    new: &[Value],
    folders: &BTreeMap<String, String>,
    warn: Warn,
) -> Vec<Change> {
    let mut out = Vec::new();
    for n in new {
        let id = item_id(n);
        let before = old.iter().find(|o| !id.is_empty() && item_id(o) == id);
        let now = fields(n, folders);
        match before {
            None => out.push(Change {
                kind: "added",
                what,
                name: item_name(n),
                lines: now
                    .into_iter()
                    .filter(|(_, v)| !matches!(v.as_str(), "—" | "no" | "nessuna"))
                    .map(|(k, v)| format!("{k}: {v}"))
                    .collect(),
                warnings: warn(None, n),
            }),
            Some(o) if o != n => {
                let was = fields(o, folders);
                let mut lines = Vec::new();
                for (k, v) in &now {
                    match was.iter().find(|(wk, _)| wk == k) {
                        Some((_, wv)) if wv == v => {}
                        Some((_, wv)) => lines.push(format!("{k}: {wv} → {v}")),
                        None => lines.push(format!("{k}: {v}")),
                    }
                }
                for (k, wv) in &was {
                    if !now.iter().any(|(nk, _)| nk == k) {
                        lines.push(format!("{k}: tolto (era {wv})"));
                    }
                }
                out.push(Change { kind: "changed", what, name: item_name(n), lines, warnings: warn(Some(o), n) });
            }
            Some(_) => {}
        }
    }
    for o in old {
        if !new.iter().any(|n| item_id(n) == item_id(o)) {
            out.push(Change { kind: "removed", what, name: item_name(o), lines: Vec::new(), warnings: Vec::new() });
        }
    }
    // Conta l'ordine: con due destinazioni vince la prima.
    let kept = |list: &[Value], other: &[Value]| -> Vec<String> {
        list.iter()
            .filter(|x| other.iter().any(|y| item_id(y) == item_id(x)))
            .map(|x| item_id(x).to_string())
            .collect()
    };
    if kept(old, new) != kept(new, old) {
        out.push(Change {
            kind: "order",
            what,
            name: String::new(),
            lines: vec![new.iter().map(item_name).collect::<Vec<_>>().join(" → ")],
            warnings: Vec::new(),
        });
    }
    out
}

fn how_many(n: usize) -> String {
    if n == 1 { "1 modifica".into() } else { format!("{n} modifiche") }
}

fn values<T: Serialize>(list: &[T]) -> Vec<Value> {
    list.iter().filter_map(|x| serde_json::to_value(x).ok()).collect()
}

fn displays(state: &AppState, acc: &Account) -> Result<BTreeMap<String, String>> {
    Ok(state.store.folders(&acc.id)?.into_iter().map(|f| (f.name, f.display)).collect())
}

/// Le cartelle in cui si può spostare, per Claude.
fn folder_list(state: &AppState, acc: &Account) -> Result<Vec<Value>> {
    Ok(state
        .store
        .folders(&acc.id)?
        .into_iter()
        .filter(|f| f.selectable)
        .map(|f| json!({ "folder": f.name, "name": f.display, "role": f.role }))
        .collect())
}

fn list_arg<T: DeserializeOwned>(args: &Value, key: &str, what: &str) -> Result<Option<Vec<T>>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| anyhow!("{what} non valide ({key}): {e}")),
    }
}

// ---- strumenti ----

pub(super) fn get_jev(state: &AppState, args: &Value) -> Result<Outcome> {
    let acc = tools::account(state, args)?;
    let key = jev::key_status().map(|k| k.saved).unwrap_or(false);
    Ok(Outcome::json(&json!({
        "account": acc.email,
        "keySaved": key,
        "questions": state.jev.get(&acc.id).questions,
        "folders": folder_list(state, &acc)?,
    })))
}

pub(super) fn get_rules(state: &AppState, args: &Value) -> Result<Outcome> {
    let acc = tools::account(state, args)?;
    let cfg = state.rules.get(&acc.id);
    Ok(Outcome::json(&json!({
        "account": acc.email,
        "rules": cfg.rules,
        "replies": cfg.replies,
        "folders": folder_list(state, &acc)?,
    })))
}

pub(super) async fn save_jev(app: &AppHandle, state: &Arc<AppState>, client: &str, args: &Value) -> Result<Outcome> {
    let acc = tools::account(state, args)?;
    let questions: Vec<Question> =
        list_arg(args, "questions", "Domande")?.ok_or_else(|| anyhow!("Mancano le domande (questions)"))?;
    let clean = jev::normalize(JevConfig { questions }, &state.store.folders(&acc.id)?)?;
    let old = state.jev.get(&acc.id);
    let list = changes("Domanda", &values(&old.questions), &values(&clean.questions), &displays(state, &acc)?, no_warnings);
    if list.is_empty() {
        return Ok(Outcome::ok("Nessuna modifica: le domande di Jev sono già così."));
    }
    let detail = json!({
        "account": acc.email,
        "area": "jev",
        "reason": tools::text(args, "reason"),
        "changes": list,
    });
    let (app2, state2, n) = (app.clone(), state.clone(), list.len());
    let action: Action = Box::new(move || {
        async move {
            if state2.jev.get(&acc.id) != old {
                bail!("Nel frattempo le domande di Jev sono cambiate: rileggile con get_jev_settings e riprova");
            }
            state2.jev.set(&acc.id, clean)?;
            let _ = app2.emit("jev-changed", json!({ "accountId": acc.id }));
            Ok(format!("Salvate le domande di Jev di {} ({}).", acc.email, how_many(n)))
        }
        .boxed()
    });
    Ok(Outcome::ok(state.claude.confirms.ask(app, client, "settings", detail, action).await))
}

pub(super) async fn save_rules(app: &AppHandle, state: &Arc<AppState>, client: &str, args: &Value) -> Result<Outcome> {
    let acc = tools::account(state, args)?;
    let new_rules: Option<Vec<Rule>> = list_arg(args, "rules", "Regole")?;
    let new_replies: Option<Vec<rules::AutoReply>> = list_arg(args, "replies", "Risposte automatiche")?;
    if new_rules.is_none() && new_replies.is_none() {
        bail!("Manda le regole (rules), le risposte automatiche (replies) o tutte e due");
    }
    let old = state.rules.get(&acc.id);
    let cfg = MailRules {
        rules: new_rules.unwrap_or_else(|| old.rules.clone()),
        replies: new_replies.unwrap_or_else(|| old.replies.clone()),
    };
    let clean = rules::normalize(cfg, &state.store.folders(&acc.id)?, &acc.email)?;
    let names = displays(state, &acc)?;
    let mut list = changes("Regola", &values(&old.rules), &values(&clean.rules), &names, rule_warnings);
    list.extend(changes("Risposta automatica", &values(&old.replies), &values(&clean.replies), &names, reply_warnings));
    if list.is_empty() {
        return Ok(Outcome::ok("Nessuna modifica: regole e risposte automatiche sono già così."));
    }
    let detail = json!({
        "account": acc.email,
        "area": "rules",
        "reason": tools::text(args, "reason"),
        "changes": list,
    });
    let (app2, state2, n) = (app.clone(), state.clone(), list.len());
    let action: Action = Box::new(move || {
        async move {
            if state2.rules.get(&acc.id) != old {
                bail!("Nel frattempo regole o risposte sono cambiate: rileggile con get_mail_rules e riprova");
            }
            state2.rules.set(&acc.id, clean)?;
            let _ = app2.emit("rules-changed", json!({ "accountId": acc.id }));
            Ok(format!("Salvate regole e risposte automatiche di {} ({}).", acc.email, how_many(n)))
        }
        .boxed()
    });
    Ok(Outcome::ok(state.claude.confirms.ask(app, client, "settings", detail, action).await))
}

pub(super) async fn test_sorting(state: &AppState, args: &Value) -> Result<Outcome> {
    let acc = tools::account(state, args)?;
    let folder = tools::folder(state, &acc, tools::text(args, "folder"))?;
    let uid = tools::uid_arg(args, "uid")?;
    let folders = state.store.folders(&acc.id)?;
    let questions = match list_arg::<Question>(args, "questions", "Domande")? {
        Some(q) => Some(jev::normalize(JevConfig { questions: q }, &folders)?.questions.into_iter().filter(|q| q.enabled).collect()),
        None if tools::flag(args, "ask_jev") == Some(true) => Some(state.jev.enabled(&acc.id)),
        None => None,
    };
    let rule_list = match list_arg::<Rule>(args, "rules", "Regole")? {
        Some(r) => Some(rules::normalize(MailRules { rules: r, replies: Vec::new() }, &folders, &acc.email)?.rules),
        None => None,
    };
    let r = report(state, &acc, &folder, uid, questions.as_deref(), rule_list.as_deref()).await?;
    Ok(Outcome::json(&r))
}

// ---- prova su un messaggio ----

/// Come lo smistamento tratta un messaggio.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SortingReport {
    pub account: String,
    /// Dov'è adesso (nome mostrato).
    pub folder: String,
    pub subject: String,
    pub from: String,
    pub in_contacts: bool,
    /// Scrive dallo stesso dominio della casella.
    pub colleague: bool,
    /// Le regole che valgono, in ordine.
    pub rules: Vec<String>,
    /// Che cosa farebbero le regole insieme.
    pub rule_actions: Value,
    /// Le regole spostano o cestinano il messaggio: all'arrivo Jev non si chiama.
    pub rules_decide: bool,
    /// Domande accese di Jev.
    pub jev_questions: usize,
    /// Che cosa ha risposto Jev quando il messaggio è arrivato (o in una prova), dal più recente.
    pub jev_past: Vec<Value>,
    /// Che cosa risponde Jev adesso, se richiesto.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jev_now: Option<Value>,
}

/// Regole e Jev su un messaggio, senza toccarlo. Con `ask` si chiede a Jev
/// (si pagano i token): il risultato non finisce fra quelli di Jev.
pub async fn report(
    state: &AppState,
    acc: &Account,
    folder: &str,
    uid: u32,
    ask: Option<&[Question]>,
    rule_list: Option<&[Rule]>,
) -> Result<SortingReport> {
    let raw = cmd::load_raw(state, acc, folder, uid).await?;
    let m = rules::incoming(&raw)?;
    let contacts: HashSet<String> = state.store.address_book(&acc.id)?.into_iter().map(|c| c.address.to_lowercase()).collect();
    let who = jev::Sender::new(&m.from.1, &acc.email, &contacts);
    let names = displays(state, acc)?;
    let saved = state.rules.get(&acc.id).rules;
    let plan = rules::plan(rule_list.unwrap_or(&saved), &m, who.contact);
    let from_addr = m.from.1.to_lowercase();
    let past = state
        .store
        .jev_log(&acc.id)?
        .into_iter()
        .filter(|l| l.from_addr.to_lowercase() == from_addr && l.subject == m.subject)
        .take(MAX_PAST)
        .map(|l| {
            json!({
                "at": tools::iso_date(l.at),
                "status": l.status,
                "outcomes": l.outcomes,
                "actions": l.actions,
                "done": l.done,
                "errors": l.errors,
            })
        })
        .collect();
    let jev_now = match ask {
        Some([]) => bail!("Non c'è nessuna domanda di Jev accesa da provare"),
        Some(questions) => {
            let key = jev::key()?.context("Manca la chiave di TypeSafe: si aggiunge nella sezione Jev")?;
            let ev = state
                .jev
                .evaluate(&key, questions, &m, who)
                .await
                .map_err(|f| anyhow!("Jev non ha risposto: {}", f.text()))?;
            Some(json!({ "outcomes": ev.outcomes, "actions": ev.actions, "model": ev.model, "tokens": ev.tokens }))
        }
        None => None,
    };
    Ok(SortingReport {
        account: acc.email.clone(),
        folder: names.get(folder).cloned().unwrap_or_else(|| folder.to_string()),
        subject: m.subject.clone(),
        from: crate::render::format_person(&m.from),
        in_contacts: who.contact,
        colleague: who.colleague,
        rules_decide: plan.delete || plan.move_to.is_some(),
        rule_actions: json!({
            "moveTo": plan.move_to.as_ref().map(|f| names.get(f).cloned().unwrap_or_else(|| f.clone())),
            "delete": plan.delete,
            "forwardTo": plan.forward_to,
            "markRead": plan.mark_read,
            "flag": plan.flag,
        }),
        rules: plan.rules,
        jev_questions: state.jev.enabled(&acc.id).len(),
        jev_past: past,
        jev_now,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders() -> BTreeMap<String, String> {
        BTreeMap::from([("Pubblicita".to_string(), "Pubblicità".to_string())])
    }

    #[test]
    fn changes_name_fields_and_warn() {
        let old = vec![json!({
            "id": "a", "name": "Newsletter", "enabled": true, "matchAll": true,
            "conditions": [{ "field": "from", "op": "contains", "values": ["news"] }],
            "actions": { "moveTo": "Pubblicita", "delete": false, "forwardTo": "", "markRead": false, "flag": false, "stop": false },
        })];
        let mut changed = old[0].clone();
        changed["actions"]["forwardTo"] = json!("altro@esempio.test");
        changed["conditions"][0]["values"] = json!(["news", "promo"]);
        let added = json!({ "id": "b", "name": "Fatture", "enabled": true, "matchAll": true, "conditions": [],
            "actions": { "moveTo": null, "delete": true, "forwardTo": "", "markRead": false, "flag": false, "stop": false } });
        let list = changes("Regola", &old, &[added.clone(), changed.clone()], &folders(), rule_warnings);
        assert_eq!(list.len(), 2, "{list:#?}");
        let c = list.iter().find(|c| c.kind == "changed").unwrap();
        assert!(c.lines.contains(&"condizioni · n. 1 · parole: «news» → «news», «promo»".to_string()), "{:?}", c.lines);
        assert_eq!(c.warnings, vec!["Inoltra i messaggi a altro@esempio.test".to_string()]);
        let a = list.iter().find(|c| c.kind == "added").unwrap();
        assert_eq!(a.warnings, vec!["Mette i messaggi nel cestino".to_string()]);
        assert!(!list.iter().any(|c| c.kind == "order"));
        // Due regole che si scambiano di posto.
        let both = [old[0].clone(), added.clone()];
        let swapped = changes("Regola", &both, &[added.clone(), old[0].clone()], &folders(), rule_warnings);
        assert_eq!(swapped.len(), 1);
        assert_eq!(swapped[0].kind, "order");
        assert_eq!(swapped[0].lines, vec!["Fatture → Newsletter".to_string()]);
        // Uguali: niente da confermare.
        assert!(changes("Regola", &old, &old, &folders(), rule_warnings).is_empty());
        // Tolta.
        let gone = changes("Regola", &old, &[], &folders(), rule_warnings);
        assert_eq!(gone[0].kind, "removed");
        assert_eq!(gone[0].name, "Newsletter");
    }

    #[test]
    fn answers_by_label_and_thresholds_in_percent() {
        let q = json!({ "id": "q", "name": "Tipo", "threshold": 0.75,
            "answers": [{ "label": "Spam", "moveTo": "Pubblicita" }, { "label": "Altro", "moveTo": null }] });
        let mut n = q.clone();
        n["threshold"] = json!(0.9);
        n["answers"][1]["moveTo"] = json!("Pubblicita");
        let list = changes("Domanda", &[q], &[n], &folders(), no_warnings);
        assert_eq!(
            list[0].lines,
            vec!["soglia: 75 % → 90 %".to_string(), "risposte · «Altro» · sposta in: — → «Pubblicità»".to_string()]
        );
    }

    #[test]
    fn auto_reply_switched_on_is_flagged() {
        let off = json!({ "id": "r", "name": "Ferie", "enabled": false, "text": "Sono via", "when": { "kind": "always" } });
        let mut on = off.clone();
        on["enabled"] = json!(true);
        let list = changes("Risposta automatica", &[off], &[on.clone()], &folders(), reply_warnings);
        assert_eq!(list[0].warnings.len(), 1);
        assert!(reply_warnings(Some(&on), &on).is_empty());
    }
}
