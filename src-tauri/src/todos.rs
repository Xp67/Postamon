//! I da fare di una casella, nell'archivio (`todos`).
//!
//! Nascono a mano (sezione «Da fare» o pulsante sul messaggio aperto) oppure da
//! Jev, quando una risposta sicura dice di aggiungere la mail ai da fare. Da una
//! mail il da fare prende l'oggetto come titolo (senza «R:», «I:»…), l'inizio
//! del testo nuovo come note e, se Jev l'ha data, la scadenza contata dal giorno
//! d'arrivo. Il Message-ID ritrova la mail anche dopo che è stata spostata.

use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{Days, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

use crate::AppState;
use crate::commands::MsgRef;
use crate::rules::{self, Incoming};
use crate::store::{Todo, TodoChange};
use crate::{commands as cmd, jev};

const MAX_TITLE: usize = 200;
const MAX_NOTES: usize = 4000;
/// Note prese dal testo della mail.
const NOTES_FROM_MAIL: usize = 600;

/// Oggi, come lo scrive l'archivio: "2026-11-29".
pub fn today() -> String {
    Local::now().date_naive().format("%Y-%m-%d").to_string()
}

/// L'oggetto senza «R:», «RE:», «I:», «FW:», «Fwd:», «Rif:» in testa.
pub fn clean_subject(subject: &str) -> String {
    let mut s = subject.trim();
    loop {
        let lower = s.to_lowercase();
        let Some(p) = ["re:", "r:", "i:", "fw:", "fwd:", "rif:", "aw:", "tr:", "wg:"].iter().find(|p| lower.starts_with(**p)) else {
            break;
        };
        s = s[p.len()..].trim_start();
    }
    s.trim().to_string()
}

fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", text[..i].trim_end()),
        None => text.to_string(),
    }
}

/// Titolo del da fare per una mail: «Rispondere: Preventivo divano».
pub fn title_for(prefix: Option<&str>, subject: &str, from: &(String, String)) -> String {
    let s = clean_subject(subject);
    let base = if s.is_empty() {
        let who = if from.0.trim().is_empty() { from.1.as_str() } else { from.0.trim() };
        format!("Mail di {who}")
    } else {
        s
    };
    let t = match prefix.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => format!("{p}: {base}"),
        None => base,
    };
    cut(&t, MAX_TITLE)
}

/// Il giorno di scadenza: `days` dopo l'arrivo della mail (o da oggi).
pub fn due_from(arrived: i64, days: u32) -> String {
    let now = Local::now();
    let start = if arrived > 0 && arrived <= now.timestamp() {
        Local.timestamp_opt(arrived, 0).single().map(|d| d.date_naive()).unwrap_or(now.date_naive())
    } else {
        now.date_naive()
    };
    start.checked_add_days(Days::new(u64::from(days))).unwrap_or(start).format("%Y-%m-%d").to_string()
}

/// "2026-12-02" → "02/12".
pub fn short_date(day: &str) -> String {
    NaiveDate::parse_from_str(day, "%Y-%m-%d").map(|d| d.format("%d/%m").to_string()).unwrap_or_else(|_| day.to_string())
}

/// Aggiunge ai da fare una mail. `None` se per quella mail ce n'è già uno aperto.
#[allow(clippy::too_many_arguments)]
pub fn from_mail(
    state: &AppState,
    account: &str,
    m: &Incoming,
    folder: &str,
    uid: u32,
    prefix: Option<&str>,
    due_days: Option<u32>,
    source: &str,
) -> Result<Option<Todo>> {
    let message_id = m.message_id.clone().unwrap_or_default();
    if state.store.open_todo_for(account, &message_id)?.is_some() {
        return Ok(None);
    }
    let mut t = Todo {
        title: title_for(prefix, &m.subject, &m.from),
        notes: cut(&jev::body_text(&m.text), NOTES_FROM_MAIL),
        due: due_days.map(|d| due_from(m.date, d)),
        created_at: Local::now().timestamp(),
        source: source.into(),
        message_id,
        folder: folder.into(),
        uid,
        from_name: m.from.0.clone(),
        from_addr: m.from.1.clone(),
        subject: m.subject.clone(),
        ..Default::default()
    };
    t.id = state.store.add_todo(account, &t)?;
    Ok(Some(t))
}

/// Avvisa l'interfaccia: elenco e numero nella barra laterale.
pub fn changed(app: &AppHandle, account: &str) {
    let _ = app.emit("todos-changed", serde_json::json!({ "accountId": account }));
}

// ---- comandi ----

type Res<T> = std::result::Result<T, String>;
type St<'a> = State<'a, Arc<AppState>>;

fn fail(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoInput {
    /// Assente per uno nuovo.
    pub id: Option<i64>,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    pub due: Option<String>,
    #[serde(default)]
    pub done: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoCount {
    pub open: u32,
    /// Aperti in scadenza oggi o già scaduti.
    pub due: u32,
}

#[tauri::command]
pub fn todos_list(state: St<'_>, account_id: String) -> Res<Vec<Todo>> {
    state.store.todos(&account_id).map_err(fail)
}

#[tauri::command]
pub fn todos_count(state: St<'_>, account_id: String) -> Res<TodoCount> {
    state.store.todo_counts(&account_id, &today()).map(|(open, due)| TodoCount { open, due }).map_err(fail)
}

/// Crea o cambia un da fare; restituisce quello salvato.
#[tauri::command]
pub fn todo_save(app: AppHandle, state: St<'_>, account_id: String, input: TodoInput) -> Res<Todo> {
    let run = || -> Result<Todo> {
        let title = input.title.trim();
        if title.is_empty() {
            bail!("Scrivi che cosa c'è da fare");
        }
        if title.chars().count() > MAX_TITLE {
            bail!("Il titolo è troppo lungo (al massimo {MAX_TITLE} caratteri)");
        }
        let notes = input.notes.replace("\r\n", "\n").trim().to_string();
        if notes.chars().count() > MAX_NOTES {
            bail!("Le note sono troppo lunghe (al massimo {MAX_NOTES} caratteri)");
        }
        let due = input.due.as_deref().map(str::trim).filter(|d| !d.is_empty());
        if let Some(d) = due {
            NaiveDate::parse_from_str(d, "%Y-%m-%d").map_err(|_| anyhow!("Data di scadenza non valida: {d}"))?;
        }
        let now = Local::now().timestamp();
        let id = match input.id {
            Some(id) => {
                let change = TodoChange { title, notes: &notes, due, done: input.done };
                if !state.store.update_todo(&account_id, id, &change, now)? {
                    bail!("Questo da fare non c'è più");
                }
                id
            }
            None => state.store.add_todo(
                &account_id,
                &Todo {
                    title: title.into(),
                    notes,
                    due: due.map(str::to_string),
                    done: input.done,
                    done_at: input.done.then_some(now),
                    created_at: now,
                    source: "manual".into(),
                    ..Default::default()
                },
            )?,
        };
        state.store.todo(&account_id, id)?.context("Il da fare salvato non si trova")
    };
    let saved = run().map_err(fail)?;
    changed(&app, &account_id);
    Ok(saved)
}

#[tauri::command]
pub fn todo_delete(app: AppHandle, state: St<'_>, account_id: String, id: i64) -> Res<()> {
    state.store.delete_todo(&account_id, id).map_err(fail)?;
    changed(&app, &account_id);
    Ok(())
}

/// Il messaggio aperto diventa un da fare (o si ritrova quello che c'è già).
#[tauri::command]
pub async fn todo_from_message(app: AppHandle, state: St<'_>, account_id: String, folder: String, uid: u32) -> Res<Todo> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        let raw = cmd::load_raw(&state, &acc, &folder, uid).await?;
        let m = rules::incoming(&raw)?;
        if let Some(t) = from_mail(&state, &acc.id, &m, &folder, uid, None, None, "manual")? {
            return Ok(t);
        }
        state.store.open_todo_for(&acc.id, m.message_id.as_deref().unwrap_or_default())?.context("Da fare non trovato")
    };
    let todo = run.await.map_err(fail)?;
    changed(&app, &account_id);
    Ok(todo)
}

/// Dove si trova adesso la mail di un da fare, per aprirla.
#[tauri::command]
pub fn todo_locate(state: St<'_>, account_id: String, id: i64) -> Res<Option<MsgRef>> {
    let run = || -> Result<Option<MsgRef>> {
        let t = state.store.todo(&account_id, id)?.context("Questo da fare non c'è più")?;
        if let Some((folder, uid)) = state.store.find_message(&account_id, &t.message_id)? {
            return Ok(Some(MsgRef { folder, uid }));
        }
        if t.uid > 0 && state.store.summary(&account_id, &t.folder, t.uid)?.is_some() {
            return Ok(Some(MsgRef { folder: t.folder, uid: t.uid }));
        }
        Ok(None)
    };
    run().map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subjects_and_titles() {
        assert_eq!(clean_subject("R: I: Re:  Preventivo divano"), "Preventivo divano");
        assert_eq!(clean_subject("Fwd: Rif: ordine 118"), "ordine 118");
        assert_eq!(clean_subject("Riunione di lunedì"), "Riunione di lunedì", "«Ri» non è «Rif:»");
        let from = ("Laura Verdi".to_string(), "laura@esempio.example".to_string());
        assert_eq!(title_for(Some("Rispondere"), "RE: Preventivo divano", &from), "Rispondere: Preventivo divano");
        assert_eq!(title_for(None, "", &from), "Mail di Laura Verdi");
        assert_eq!(title_for(Some("  "), "", &(String::new(), "x@y.example".into())), "Mail di x@y.example");
        assert!(title_for(None, &"a".repeat(300), &from).chars().count() <= MAX_TITLE + 1);
    }

    #[test]
    fn due_dates_count_from_arrival() {
        let arrived = Local.with_ymd_and_hms(2026, 11, 27, 18, 30, 0).unwrap().timestamp();
        assert_eq!(due_from(arrived, 0), "2026-11-27");
        assert_eq!(due_from(arrived, 3), "2026-11-30");
        assert_eq!(due_from(arrived, 7), "2026-12-04");
        // Data assente o nel futuro: da oggi
        assert_eq!(due_from(0, 1), Local::now().date_naive().checked_add_days(Days::new(1)).unwrap().format("%Y-%m-%d").to_string());
        assert_eq!(short_date("2026-12-04"), "04/12");
    }
}
