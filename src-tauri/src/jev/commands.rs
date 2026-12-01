//! I comandi di Jev chiamati dall'interfaccia (sezione «Jev» della casella).

use std::sync::Arc;

use anyhow::Result;
use tauri::{AppHandle, State};

use super::{JevConfig, KeyStatus, KeyTest, Question};
use crate::AppState;
use crate::store::JevLog;

type Res<T> = std::result::Result<T, String>;
type St<'a> = State<'a, Arc<AppState>>;

fn fail(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[tauri::command]
pub fn jev_get(state: St<'_>, account_id: String) -> JevConfig {
    state.jev.get(&account_id)
}

/// Salva le domande della casella; restituisce quelle ripulite.
#[tauri::command]
pub fn jev_save(state: St<'_>, account_id: String, config: JevConfig) -> Res<JevConfig> {
    let run = || -> Result<JevConfig> {
        let acc = state.accounts.get(&account_id)?;
        let clean = super::normalize(config, &state.store.folders(&acc.id)?)?;
        state.jev.set(&acc.id, clean.clone())?;
        Ok(clean)
    };
    run().map_err(fail)
}

#[tauri::command]
pub fn jev_log(state: St<'_>, account_id: String) -> Res<Vec<JevLog>> {
    state.store.jev_log(&account_id).map_err(fail)
}

#[tauri::command]
pub fn jev_log_clear(state: St<'_>, account_id: String) -> Res<()> {
    state.store.clear_jev_log(&account_id).map_err(fail)
}

/// Le domande (anche non salvate) sugli ultimi messaggi di Posta in arrivo,
/// senza spostare niente.
#[tauri::command]
pub async fn jev_try(
    app: AppHandle,
    state: St<'_>,
    account_id: String,
    questions: Vec<Question>,
    limit: u32,
) -> Res<Vec<JevLog>> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        let clean = super::normalize(JevConfig { questions }, &state.store.folders(&acc.id)?)?;
        super::try_inbox(&app, &state, &acc, &clean.questions, limit).await
    };
    run.await.map_err(fail)
}

/// Applica i risultati di una prova (numeri dei risultati).
#[tauri::command]
pub async fn jev_apply(app: AppHandle, state: St<'_>, account_id: String, ids: Vec<i64>) -> Res<Vec<JevLog>> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        super::apply(&app, &state, &acc, &ids).await
    };
    run.await.map_err(fail)
}

#[tauri::command]
pub fn jev_key_status() -> Res<KeyStatus> {
    super::key_status().map_err(fail)
}

#[tauri::command]
pub fn jev_key_save(key: String) -> Res<KeyStatus> {
    super::set_key(&key).and_then(|()| super::key_status()).map_err(fail)
}

#[tauri::command]
pub fn jev_key_delete() -> Res<KeyStatus> {
    super::delete_key().and_then(|()| super::key_status()).map_err(fail)
}

/// Una domanda di prova a TypeSafe con la chiave salvata.
#[tauri::command]
pub async fn jev_key_test(state: St<'_>) -> Res<KeyTest> {
    super::test_key(&state).await.map_err(fail)
}
