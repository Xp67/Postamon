//! Comandi chiamati dall'interfaccia. Gli errori arrivano all'interfaccia
//! come testo già pronto da mostrare.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use base64::Engine;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

use crate::AppState;
use crate::accounts::{self, Account};
use crate::render::{self, Attachment, Rendered, format_person};
use crate::store::{
    Company, CompanyInput, Contact, ContactInput, Flag, Folder, ImportReport, RuleLog, SavedCompany, SavedContact,
    Summary,
};
use crate::signatures::{self, Signature};
use crate::outlook::{self, OutlookBook, OutlookRules};
use crate::rules::{self, MailRules};
use crate::{addons, claude, craft, imap, interno, mailto, share, smtp, sync, update};

type Res<T> = std::result::Result<T, String>;
type St<'a> = State<'a, Arc<AppState>>;

fn fail(e: anyhow::Error) -> String {
    format!("{e:#}")
}

/// Limite del server di invio (500 MB) con un margine per la codifica degli allegati.
const MAX_ATTACHMENTS: u64 = 360 * 1024 * 1024;

/// Tipi di file che non si aprono direttamente da un allegato: si salvano.
const DANGEROUS: &[&str] = &[
    "exe", "com", "bat", "cmd", "msi", "msp", "scr", "pif", "cpl", "js", "jse", "vbs", "vbe", "wsf", "wsh", "ps1",
    "psm1", "hta", "jar", "lnk", "reg", "dll", "appx", "msix", "iso", "img", "vhd", "vhdx", "url", "chm", "inf",
    "scf", "application", "gadget",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MsgRef {
    pub folder: String,
    pub uid: u32,
}

// ---- caselle ----

#[tauri::command]
pub fn accounts_list(state: St<'_>) -> Vec<Account> {
    state.accounts.all()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewAccount {
    name: String,
    email: String,
    password: String,
    imap_host: String,
    imap_port: u16,
    smtp_host: String,
    smtp_port: u16,
    #[serde(default)]
    accept_invalid_certs: bool,
}

#[tauri::command]
pub async fn account_add(state: St<'_>, input: NewAccount) -> Res<Account> {
    add_account(&state, input).await.map_err(fail)
}

async fn add_account(state: &AppState, input: NewAccount) -> Result<Account> {
    let email = input.email.trim().to_string();
    if !email.contains('@') {
        bail!("Indirizzo email non valido");
    }
    let id = accounts::account_id(&email);
    if state.accounts.contains(&id) {
        bail!("La casella {email} c'è già");
    }
    let signature = signatures::for_new_account(&state.signatures, &email);
    let acc = Account {
        id,
        email: email.clone(),
        name: input.name.trim().to_string(),
        imap_host: input.imap_host.trim().to_string(),
        imap_port: input.imap_port,
        smtp_host: input.smtp_host.trim().to_string(),
        smtp_port: input.smtp_port,
        signature_new: signature.clone(),
        signature_reply: signature,
        signature: String::new(),
        accept_invalid_certs: input.accept_invalid_certs,
    };
    // L'accesso al server verifica indirizzo e password prima di salvare qualcosa.
    let mut conn = imap::connect(&acc, &input.password).await?;
    let folders = imap::list_folders(&mut conn).await?;
    let _ = conn.session.logout().await;
    accounts::set_password(&acc.email, &input.password)?;
    state.accounts.upsert(acc.clone())?;
    state.store.replace_folders(&acc.id, &folders)?;
    Ok(acc)
}

#[tauri::command]
pub async fn account_remove(state: St<'_>, account_id: String) -> Res<()> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        // Con la casella se ne va anche il suo spazio nella chat.
        state.interno.logout(&acc.id).await;
        state.accounts.remove(&acc.id)?;
        state.store.drop_account(&acc.id)?;
        state.imap.forget(&acc.id);
        accounts::delete_password(&acc.email);
        Ok(())
    };
    run.await.map_err(fail)
}

/// Firma dei messaggi nuovi e di risposte e inoltri della casella.
#[tauri::command]
pub fn account_set_signatures(
    state: St<'_>,
    account_id: String,
    signature_new: Option<String>,
    signature_reply: Option<String>,
) -> Res<Account> {
    let run = || -> Result<Account> {
        let mut acc = state.accounts.get(&account_id)?;
        for id in signature_new.iter().chain(signature_reply.iter()) {
            if state.signatures.get(id).is_none() {
                bail!("La firma scelta non c'è più: è stata eliminata");
            }
        }
        acc.signature_new = signature_new;
        acc.signature_reply = signature_reply;
        state.accounts.upsert(acc.clone())?;
        Ok(acc)
    };
    run().map_err(fail)
}

// ---- firme ----

#[tauri::command]
pub fn signatures_list(state: St<'_>) -> Vec<Signature> {
    state.signatures.all()
}

/// Crea (senza `id`) o aggiorna una firma; restituisce l'HTML ripulito.
#[tauri::command]
pub fn signature_save(state: St<'_>, id: Option<String>, name: String, html: String) -> Res<Signature> {
    state.signatures.save(id.as_deref(), &name, &html).map_err(fail)
}

/// Toglie la firma dall'elenco e dalle caselle che la usavano.
#[tauri::command]
pub fn signature_delete(state: St<'_>, id: String) -> Res<Vec<Account>> {
    let run = || -> Result<Vec<Account>> {
        state.signatures.remove(&id)?;
        for mut acc in state.accounts.all() {
            let mut changed = false;
            for slot in [&mut acc.signature_new, &mut acc.signature_reply] {
                if slot.as_deref() == Some(id.as_str()) {
                    *slot = None;
                    changed = true;
                }
            }
            if changed {
                state.accounts.upsert(acc)?;
            }
        }
        Ok(state.accounts.all())
    };
    run().map_err(fail)
}

/// HTML scritto a mano nell'editor, ripulito prima di mostrarlo.
#[tauri::command]
pub fn signature_clean(html: String) -> String {
    signatures::clean(&html)
}

/// Immagine scelta dal PC, pronta da inserire nella firma.
#[tauri::command]
pub fn signature_image(path: String) -> Res<String> {
    signatures::image(Path::new(&path)).map_err(fail)
}

/// Nomi delle firme di Outlook di questo PC che non sono ancora nell'elenco.
#[tauri::command]
pub fn signatures_outlook(state: St<'_>) -> Vec<String> {
    let have: Vec<String> = state.signatures.all().into_iter().map(|s| s.name).collect();
    signatures::outlook().into_iter().map(|o| o.name).filter(|n| !have.contains(n)).collect()
}

#[tauri::command]
pub fn signatures_import_outlook(state: St<'_>, names: Vec<String>) -> Res<Vec<Signature>> {
    let picked = signatures::outlook().into_iter().filter(|o| names.contains(&o.name)).map(|o| (o.name, o.html));
    state.signatures.add(picked.collect()).map_err(fail)
}

// ---- cartelle e sincronizzazione ----

#[tauri::command]
pub fn folders_list(state: St<'_>, account_id: String) -> Res<Vec<Folder>> {
    state.store.folders(&account_id).map_err(fail)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreadBadge {
    /// Da leggere in Posta in arrivo, di tutte le caselle, da chi è nella loro rubrica.
    contacts: u32,
    /// Tutti gli altri da leggere, anche quelli che l'archivio non ha ancora.
    others: u32,
}

/// Conteggi per l'icona di Postamon nella barra delle applicazioni.
#[tauri::command]
pub fn unread_badge(state: St<'_>) -> Res<UnreadBadge> {
    let run = || -> Result<UnreadBadge> {
        let mut badge = UnreadBadge { contacts: 0, others: 0 };
        for acc in state.accounts.all() {
            let folders = state.store.folders(&acc.id)?;
            let Some(inbox) = folders.iter().find(|f| f.role.as_deref() == Some("inbox")) else {
                continue;
            };
            let (from_contacts, from_others) = state.store.unread_by_contact(&acc.id, &inbox.name)?;
            badge.contacts += from_contacts;
            // Il server ne può contare di più (più vecchi di quelli in archivio): mittente sconosciuto.
            badge.others += from_others + inbox.unseen.saturating_sub(from_contacts + from_others);
        }
        Ok(badge)
    };
    run().map_err(fail)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    new_messages: usize,
}

#[tauri::command]
pub async fn sync(
    app: AppHandle,
    state: St<'_>,
    account_id: String,
    folder: String,
    refresh_folders: bool,
) -> Res<SyncReport> {
    run_sync(&app, state.inner(), &account_id, &folder, refresh_folders).await.map_err(fail)
}

async fn run_sync(
    app: &AppHandle,
    state: &Arc<AppState>,
    account_id: &str,
    folder: &str,
    refresh_folders: bool,
) -> Result<SyncReport> {
    let acc = state.accounts.get(account_id)?;
    let outcome = with_imap!(state, acc, |c| async {
        if refresh_folders {
            let list = imap::list_folders(c).await?;
            state.store.replace_folders(&acc.id, &list)?;
        }
        let outcome = imap::sync_folder(c, &state.store, &acc.id, folder).await?;
        if refresh_folders {
            imap::refresh_counts(c, &state.store, &acc.id, folder).await?;
        }
        Ok::<_, anyhow::Error>(outcome)
    })?;
    if folder == "INBOX"
        && let Err(e) = rules::apply_new(app, state, &acc).await
    {
        eprintln!("regole di {}: {e:#}", acc.email);
    }
    // Anteprime dei messaggi recenti in sottofondo.
    let (app, state, acc, folder) = (app.clone(), state.clone(), acc.clone(), folder.to_string());
    tauri::async_runtime::spawn(async move {
        if let Ok(n) = sync::prefetch(&state, &acc, &folder).await
            && n > 0
        {
            sync::emit_updated(&app, &acc.id, &folder);
        }
    });
    Ok(SyncReport { new_messages: outcome.new_uids.len() })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedFolder {
    /// Nome sul server.
    name: String,
    folders: Vec<Folder>,
}

#[tauri::command]
pub async fn folder_create(state: St<'_>, account_id: String, name: String) -> Res<CreatedFolder> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        let created = with_imap!(state, acc, |c| async {
            let created = imap::create_folder(c, &name).await?;
            let list = imap::list_folders(c).await?;
            state.store.replace_folders(&acc.id, &list)?;
            Ok::<_, anyhow::Error>(created)
        })?;
        Ok::<_, anyhow::Error>(CreatedFolder { name: created, folders: state.store.folders(&acc.id)? })
    };
    run.await.map_err(fail)
}

// ---- regole e risposte automatiche ----

#[tauri::command]
pub fn rules_get(state: St<'_>, account_id: String) -> MailRules {
    state.rules.get(&account_id)
}

/// Salva regole e risposte della casella; restituisce quelle ripulite.
#[tauri::command]
pub fn rules_save(state: St<'_>, account_id: String, rules: MailRules) -> Res<MailRules> {
    let run = || -> Result<MailRules> {
        let acc = state.accounts.get(&account_id)?;
        let clean = rules::normalize(rules, &state.store.folders(&acc.id)?, &acc.email)?;
        state.rules.set(&acc.id, clean.clone())?;
        Ok(clean)
    };
    run().map_err(fail)
}

/// Come regole e Jev trattano un messaggio (finestra «Smistamento» del
/// messaggio), senza chiedere niente a Jev.
#[tauri::command]
pub async fn sorting_report(state: St<'_>, account_id: String, folder: String, uid: u32) -> Res<claude::SortingReport> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        claude::sorting_report(&state, &acc, &folder, uid, None, None).await
    };
    run.await.map_err(fail)
}

#[tauri::command]
pub fn rules_log(state: St<'_>, account_id: String) -> Res<Vec<RuleLog>> {
    state.store.rule_log(&account_id).map_err(fail)
}

/// Una regola salvata sui messaggi già in Posta in arrivo; con `dry_run`
/// conta soltanto quelli che corrispondono.
#[tauri::command]
pub async fn rule_apply_existing(
    app: AppHandle,
    state: St<'_>,
    account_id: String,
    rule_id: String,
    dry_run: bool,
) -> Res<rules::Existing> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        rules::apply_existing(&app, &state, &acc, &rule_id, dry_run).await
    };
    run.await.map_err(fail)
}

/// Regole di Outlook su questo PC, tradotte per le cartelle della casella.
#[tauri::command]
pub async fn outlook_rules(state: St<'_>, account_id: String) -> Res<OutlookRules> {
    let run = async {
        let folders = state.store.folders(&account_id)?;
        outlook::read_rules(&state.temp_dir, &folders).await
    };
    run.await.map_err(fail)
}

// ---- messaggi ----

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePage {
    items: Vec<Summary>,
    /// Messaggi in archivio per questa cartella.
    cached: u32,
    /// Messaggi sul server, all'ultima sincronizzazione.
    total: u32,
}

#[tauri::command]
pub fn messages_list(state: St<'_>, account_id: String, folder: String, limit: u32) -> Res<MessagePage> {
    let run = || -> Result<MessagePage> {
        let items = state.store.list(&account_id, &folder, limit, 0)?;
        let cached = state.store.count(&account_id, &folder)?;
        let total = state
            .store
            .folders(&account_id)?
            .into_iter()
            .find(|f| f.name == folder)
            .map(|f| f.total)
            .unwrap_or(0);
        Ok(MessagePage { items, cached, total })
    };
    run().map_err(fail)
}

#[tauri::command]
pub async fn messages_load_older(state: St<'_>, account_id: String, folder: String) -> Res<u32> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        with_imap!(state, acc, |c| imap::load_older(c, &state.store, &acc.id, &folder))
    };
    run.await.map_err(fail)
}

pub(crate) async fn load_raw(state: &AppState, acc: &Account, folder: &str, uid: u32) -> Result<Vec<u8>> {
    if let Some(raw) = state.store.body(&acc.id, folder, uid)? {
        return Ok(raw);
    }
    let raw = with_imap!(state, acc, |c| imap::fetch_body(c, folder, uid))?;
    let (preview, has_attachments) = render::digest(&raw);
    state.store.put_body(&acc.id, folder, uid, &raw, &preview, has_attachments)?;
    Ok(raw)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    #[serde(flatten)]
    rendered: Rendered,
    /// Il mittente è fra quelli di cui si mostrano sempre le immagini.
    trusted: bool,
}

#[tauri::command]
pub async fn message_open(
    state: St<'_>,
    account_id: String,
    folder: String,
    uid: u32,
    allow_remote: bool,
) -> Res<Opened> {
    open_message(state.inner(), &account_id, &folder, uid, allow_remote).await.map_err(fail)
}

async fn open_message(state: &Arc<AppState>, account_id: &str, folder: &str, uid: u32, allow_remote: bool) -> Result<Opened> {
    let acc = state.accounts.get(account_id)?;
    let raw = load_raw(state, &acc, folder, uid).await?;
    let summary = state.store.summary(&acc.id, folder, uid)?;
    let trusted = match &summary {
        Some(s) if !s.from_addr.is_empty() => state.store.is_trusted(&s.from_addr)?,
        _ => false,
    };
    let rendered = render::render(&raw, allow_remote || trusted)?;
    if summary.is_some_and(|s| !s.seen) {
        // Letto subito in archivio; il server si aggiorna in sottofondo.
        state.store.set_flag(&acc.id, folder, uid, Flag::Seen, true)?;
        state.store.adjust_unseen(&acc.id, folder, -1)?;
        let (state, folder) = (state.clone(), folder.to_string());
        tauri::async_runtime::spawn(async move {
            let _: Result<()> = async { with_imap!(state, acc, |c| imap::set_flag(c, &folder, uid, "\\Seen", true)) }.await;
        });
    }
    Ok(Opened { rendered, trusted })
}

#[tauri::command]
pub async fn message_set_seen(state: St<'_>, account_id: String, folder: String, uid: u32, seen: bool) -> Res<()> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        with_imap!(state, acc, |c| imap::set_flag(c, &folder, uid, "\\Seen", seen))?;
        if state.store.set_flag(&acc.id, &folder, uid, Flag::Seen, seen)? {
            state.store.adjust_unseen(&acc.id, &folder, if seen { -1 } else { 1 })?;
        }
        Ok(())
    };
    run.await.map_err(fail)
}

#[tauri::command]
pub async fn message_set_flagged(state: St<'_>, account_id: String, folder: String, uid: u32, flagged: bool) -> Res<()> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        with_imap!(state, acc, |c| imap::set_flag(c, &folder, uid, "\\Flagged", flagged))?;
        state.store.set_flag(&acc.id, &folder, uid, Flag::Flagged, flagged)?;
        Ok(())
    };
    run.await.map_err(fail)
}

#[tauri::command]
pub async fn message_delete(state: St<'_>, account_id: String, folder: String, uid: u32) -> Res<()> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        delete_message(&state, &acc, &folder, uid).await
    };
    run.await.map_err(fail)
}

/// Nel cestino; dal cestino (o se non c'è) per sempre.
pub(crate) async fn delete_message(state: &AppState, acc: &Account, folder: &str, uid: u32) -> Result<()> {
    let trash = state.store.folder_with_role(&acc.id, "trash")?;
    let unseen = state.store.summary(&acc.id, folder, uid)?.is_some_and(|s| !s.seen);
    with_imap!(state, acc, |c| imap::delete(c, folder, uid, trash.as_deref()))?;
    state.store.remove_message(&acc.id, folder, uid)?;
    if unseen {
        state.store.adjust_unseen(&acc.id, folder, -1)?;
    }
    Ok(())
}

// ---- allegati ----

#[tauri::command]
pub async fn attachment_save(
    state: St<'_>,
    account_id: String,
    folder: String,
    uid: u32,
    index: u32,
    path: String,
) -> Res<()> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        let raw = load_raw(&state, &acc, &folder, uid).await?;
        let (_, _, data) = render::attachment_data(&raw, index)?;
        std::fs::write(&path, data).with_context(|| format!("Salvataggio in {path} non riuscito"))?;
        Ok(())
    };
    run.await.map_err(fail)
}

/// Salva tutti gli allegati del messaggio nella cartella scelta. Non sovrascrive
/// niente: un nome già presente diventa "nome (2).pdf". Restituisce quanti ne ha salvati.
#[tauri::command]
pub async fn attachments_save_all(
    state: St<'_>,
    account_id: String,
    folder: String,
    uid: u32,
    dir: String,
) -> Res<usize> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        let raw = load_raw(&state, &acc, &folder, uid).await?;
        let all = render::all_attachments(&raw)?;
        let dir = Path::new(&dir);
        for (name, _, data) in &all {
            save_new(dir, name, data)?;
        }
        Ok(all.len())
    };
    run.await.map_err(fail)
}

/// Scrive `data` in `dir` con un nome libero, aggiungendo " (2)", " (3)"… se serve.
fn save_new(dir: &Path, name: &str, data: &[u8]) -> Result<PathBuf> {
    use std::io::{ErrorKind, Write};
    let name = safe_name(name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (name.clone(), String::new()),
    };
    for n in 1..1000 {
        let path = if n == 1 { dir.join(&name) } else { dir.join(format!("{stem} ({n}){ext}")) };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(data)
                    .with_context(|| format!("Salvataggio di {} non riuscito", path.display()))?;
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("Salvataggio di {name} non riuscito")),
        }
    }
    bail!("Nella cartella ci sono già troppi file chiamati {name}")
}

#[tauri::command]
pub async fn attachment_open(
    app: AppHandle,
    state: St<'_>,
    account_id: String,
    folder: String,
    uid: u32,
    index: u32,
) -> Res<()> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        let raw = load_raw(&state, &acc, &folder, uid).await?;
        let (name, _, data) = render::attachment_data(&raw, index)?;
        let ext = Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if DANGEROUS.contains(&ext.as_str()) {
            bail!("Per sicurezza i file .{ext} non si aprono da qui: salvali e controllali prima di aprirli");
        }
        let path = write_temp(&state, &acc, uid, &name, &data)?;
        app.opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .context("Nessun programma per aprire questo file")?;
        Ok(())
    };
    run.await.map_err(fail)
}

/// Copia dell'allegato in una cartella temporanea, per aprirlo con un programma.
fn write_temp(state: &AppState, acc: &Account, uid: u32, name: &str, data: &[u8]) -> Result<std::path::PathBuf> {
    let dir = state.temp_dir.join(format!("{}-{uid}", safe_name(&acc.id)));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(safe_name(name));
    std::fs::write(&path, data).context("Preparazione dell'allegato non riuscita")?;
    Ok(path)
}

// ---- ArtCraft ----

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CraftStatus {
    /// Programmi della suite che mancano sul PC.
    missing: Vec<String>,
    total: usize,
}

#[tauri::command]
pub fn craft_status() -> CraftStatus {
    CraftStatus {
        missing: craft::missing_suite().iter().map(|a| a.name.to_string()).collect(),
        total: craft::SUITE.len(),
    }
}

#[tauri::command]
pub async fn craft_install(app: AppHandle, state: St<'_>) -> Res<craft::SetupReport> {
    state
        .craft
        .install_suite(|step| {
            let _ = app.emit("craft-setup", step);
        })
        .await
        .map_err(fail)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    app_id: String,
    app_name: String,
    url: String,
    token: String,
    /// Origine del server delle anteprime, per riconoscere i suoi messaggi.
    origin: String,
    /// L'app è installata anche sul PC e può aprire il file a finestra piena.
    native: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct WebProgress {
    app_name: String,
    received: u64,
    total: u64,
}

/// Prepara l'anteprima di un allegato con l'app ArtCraft adatta. `None` se
/// nessuna app ArtCraft apre quel tipo di file.
#[tauri::command]
pub async fn attachment_preview(
    app: AppHandle,
    state: St<'_>,
    account_id: String,
    folder: String,
    uid: u32,
    index: u32,
) -> Res<Option<Preview>> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        let raw = load_raw(&state, &acc, &folder, uid).await?;
        let (name, mime, data) = render::attachment_data(&raw, index)?;
        craft_preview(&app, state.inner(), &name, &mime, data).await
    };
    run.await.map_err(fail)
}

/// Prepara l'anteprima ArtCraft di un file (scaricando l'app web la prima
/// volta). `None` se nessuna app ArtCraft apre quel tipo di file.
async fn craft_preview(
    app: &AppHandle,
    state: &Arc<AppState>,
    name: &str,
    mime: &str,
    data: Vec<u8>,
) -> Result<Option<Preview>> {
    let Some(viewer) = craft::viewer_for(name) else {
        return Ok(None);
    };
    if !state.craft.web_installed(viewer) {
        state
            .craft
            .install_web(viewer, |received, total| {
                let _ = app.emit("craft-progress", WebProgress { app_name: viewer.name.into(), received, total });
            })
            .await?;
    } else if state.craft.web_needs_check(viewer) {
        // Nuova versione in sottofondo: vale dalla prossima apertura.
        let state = state.clone();
        tauri::async_runtime::spawn(async move {
            let _ = state.craft.install_web(viewer, |_, _| {}).await;
        });
    }
    let (url, token) = state.craft.open(viewer, name, mime, data);
    Ok(Some(Preview {
        app_id: viewer.id.into(),
        app_name: viewer.name.into(),
        url,
        token,
        origin: state.craft.origin(),
        native: craft::native_viewer(viewer).is_some(),
    }))
}

#[tauri::command]
pub fn preview_close(state: St<'_>, token: String) {
    state.craft.close(&token);
}

/// Apre l'allegato nell'app ArtCraft installata sul PC, a finestra piena.
#[tauri::command]
pub async fn attachment_open_native(
    state: St<'_>,
    account_id: String,
    folder: String,
    uid: u32,
    index: u32,
) -> Res<()> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        let raw = load_raw(&state, &acc, &folder, uid).await?;
        let (name, _, data) = render::attachment_data(&raw, index)?;
        let viewer = craft::viewer_for(&name).context("Nessuna app ArtCraft apre questo tipo di file")?;
        let exe = craft::native_viewer(viewer).with_context(|| format!("{} non è installato sul PC", viewer.name))?;
        let path = write_temp(&state, &acc, uid, &name, &data)?;
        std::process::Command::new(exe)
            .arg(path)
            .spawn()
            .with_context(|| format!("Avvio di {} non riuscito", viewer.name))?;
        Ok(())
    };
    run.await.map_err(fail)
}

fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    let cleaned: String = cleaned.chars().take(150).collect();
    if cleaned.is_empty() { "allegato".to_string() } else { cleaned }
}

#[tauri::command]
pub fn sender_trust(state: St<'_>, address: String) -> Res<()> {
    state.store.trust(&address).map_err(fail)
}

#[tauri::command]
pub fn contacts_suggest(state: St<'_>, query: String) -> Res<Vec<String>> {
    let query = query.trim();
    if query.len() < 2 {
        return Ok(Vec::new());
    }
    state
        .store
        .contacts(query, 8)
        .map(|list| list.iter().map(format_person).collect())
        .map_err(fail)
}

// ---- rubrica ----

#[tauri::command]
pub fn address_book_list(state: St<'_>, account_id: String) -> Res<Vec<Contact>> {
    state.store.address_book(&account_id).map_err(fail)
}

#[tauri::command]
pub fn address_book_save(state: St<'_>, account_id: String, contact: ContactInput) -> Res<SavedContact> {
    state.store.save_contact(&account_id, &contact).map_err(fail)
}

/// Azienda da proporre a un contatto nuovo, dai colleghi con lo stesso dominio.
#[tauri::command]
pub fn address_book_company(state: St<'_>, account_id: String, address: String) -> Res<Option<String>> {
    state.store.company_for(&account_id, &address).map_err(fail)
}

#[tauri::command]
pub fn address_book_delete(state: St<'_>, account_id: String, id: i64) -> Res<()> {
    state.store.delete_contact(&account_id, id).map_err(fail)
}

#[tauri::command]
pub fn address_book_companies(state: St<'_>, account_id: String) -> Res<Vec<Company>> {
    state.store.companies(&account_id).map_err(fail)
}

#[tauri::command]
pub fn address_book_company_save(state: St<'_>, account_id: String, company: CompanyInput) -> Res<SavedCompany> {
    state.store.save_company(&account_id, &company).map_err(fail)
}

/// Contatti di Outlook classico su questo PC, da scegliere prima di importarli.
#[tauri::command]
pub async fn outlook_contacts(state: St<'_>) -> Res<OutlookBook> {
    outlook::read(&state.temp_dir).await.map_err(fail)
}

#[tauri::command]
pub fn address_book_import(state: St<'_>, account_id: String, contacts: Vec<ContactInput>) -> Res<ImportReport> {
    state.store.import_contacts(&account_id, &contacts).map_err(fail)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    path: String,
    name: String,
    size: u64,
}

#[tauri::command]
pub fn files_info(paths: Vec<String>) -> Res<Vec<FileInfo>> {
    paths
        .into_iter()
        .map(|path| {
            let meta = std::fs::metadata(&path).map_err(|e| format!("{path}: {e}"))?;
            let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            Ok(FileInfo { path, name, size: meta.len() })
        })
        .collect()
}

// ---- scrittura ----

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Compose {
    pub(crate) account_id: String,
    pub(crate) to: String,
    pub(crate) cc: String,
    pub(crate) bcc: String,
    pub(crate) subject: String,
    /// Testo nuovo: in una risposta parte vuoto.
    pub(crate) body: String,
    /// Citazione o messaggio inoltrato: va sotto la firma.
    pub(crate) quote: String,
    /// Firma proposta (quella di risposte e inoltri della casella).
    pub(crate) signature_id: Option<String>,
    pub(crate) in_reply_to: Option<String>,
    pub(crate) references: Option<String>,
    pub(crate) reply: Option<MsgRef>,
    pub(crate) forward: Option<MsgRef>,
    pub(crate) forward_attachments: Vec<Attachment>,
}

#[tauri::command]
pub async fn compose_from(state: St<'_>, account_id: String, folder: String, uid: u32, mode: String) -> Res<Compose> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        let raw = load_raw(&state, &acc, &folder, uid).await?;
        compose_reply(&acc, &raw, MsgRef { folder: folder.clone(), uid }, &mode)
    };
    run.await.map_err(fail)
}

/// Risposta o inoltro di un messaggio. `mode`:
/// - `reply`: al mittente, tenendo le persone in Cc (e in Ccn, se il messaggio le dice);
/// - `replySender`: solo al mittente, senza Cc né Ccn;
/// - `replyAll`: al mittente, con gli altri destinatari e le persone in Cc (e in Ccn);
/// - `forward`: inoltro con gli allegati.
pub(crate) fn compose_reply(acc: &Account, raw: &[u8], source: MsgRef, mode: &str) -> Result<Compose> {
    let o = render::original(raw)?;
    let is_me = |p: &(String, String)| p.1.eq_ignore_ascii_case(&acc.email);
    if mode == "forward" {
        let mut header = format!(
            "---------- Messaggio inoltrato ----------\nDa: {}\nData: {}\nOggetto: {}\nA: {}\n",
            format_person(&o.from),
            o.date,
            o.subject,
            o.to.iter().map(format_person).collect::<Vec<_>>().join(", ")
        );
        if !o.cc.is_empty() {
            header.push_str(&format!("Cc: {}\n", o.cc.iter().map(format_person).collect::<Vec<_>>().join(", ")));
        }
        return Ok(Compose {
            account_id: acc.id.clone(),
            to: String::new(),
            cc: String::new(),
            bcc: String::new(),
            subject: with_prefix("I: ", &o.subject, &["i:", "fw:", "fwd:", "inoltro:"]),
            body: String::new(),
            quote: format!("{header}\n{}", o.text.trim_end()),
            signature_id: acc.signature_reply.clone(),
            in_reply_to: None,
            references: None,
            reply: None,
            forward: Some(source),
            forward_attachments: render::attachment_list(raw)?,
        });
    }
    let mut to: Vec<(String, String)> = if o.reply_to.is_empty() { vec![o.from.clone()] } else { o.reply_to.clone() };
    // Risposta a un messaggio mandato da me: si scrive di nuovo ai destinatari originali.
    if to.iter().all(is_me) {
        to = o.to.clone();
    }
    let mut cc: Vec<(String, String)> = Vec::new();
    let mut bcc: Vec<(String, String)> = Vec::new();
    // Ognuno una volta sola, e mai la casella stessa.
    let add = |list: &mut Vec<(String, String)>, from: &[(String, String)], taken: &[&[(String, String)]]| {
        for p in from {
            let seen = taken.iter().any(|t| t.iter().any(|q| q.1.eq_ignore_ascii_case(&p.1)))
                || list.iter().any(|q| q.1.eq_ignore_ascii_case(&p.1));
            if !is_me(p) && !seen {
                list.push(p.clone());
            }
        }
    };
    if mode == "replyAll" {
        add(&mut cc, &o.to, &[to.as_slice()]);
    }
    if mode == "reply" || mode == "replyAll" {
        add(&mut cc, &o.cc, &[to.as_slice()]);
        add(&mut bcc, &o.bcc, &[to.as_slice(), cc.as_slice()]);
    }
    let quoted = o
        .text
        .trim_end()
        .lines()
        .map(|l| if l.is_empty() { ">".to_string() } else { format!("> {l}") })
        .collect::<Vec<_>>()
        .join("\n");
    let intro = if o.date.is_empty() {
        format!("{} ha scritto:", format_person(&o.from))
    } else {
        format!("Il {}, {} ha scritto:", o.date, format_person(&o.from))
    };
    let mut references = o.references.iter().map(|r| format!("<{r}>")).collect::<Vec<_>>();
    if let Some(id) = &o.message_id {
        references.push(format!("<{id}>"));
    }
    Ok(Compose {
        account_id: acc.id.clone(),
        to: to.iter().map(format_person).collect::<Vec<_>>().join(", "),
        cc: cc.iter().map(format_person).collect::<Vec<_>>().join(", "),
        bcc: bcc.iter().map(format_person).collect::<Vec<_>>().join(", "),
        subject: with_prefix("R: ", &o.subject, &["r:", "re:", "ris:"]),
        body: String::new(),
        quote: format!("{intro}\n{quoted}"),
        signature_id: acc.signature_reply.clone(),
        in_reply_to: o.message_id.as_ref().map(|id| format!("<{id}>")),
        references: (!references.is_empty()).then(|| references.join(" ")),
        reply: Some(source),
        forward: None,
        forward_attachments: Vec::new(),
    })
}

fn with_prefix(prefix: &str, subject: &str, known: &[&str]) -> String {
    let lower = subject.trim_start().to_lowercase();
    if known.iter().any(|k| lower.starts_with(k)) { subject.to_string() } else { format!("{prefix}{subject}") }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Outgoing {
    pub(crate) account_id: String,
    pub(crate) to: String,
    pub(crate) cc: String,
    pub(crate) bcc: String,
    pub(crate) subject: String,
    pub(crate) body: String,
    /// Citazione o messaggio inoltrato, sotto la firma.
    #[serde(default)]
    pub(crate) quote: String,
    /// Firma dell'elenco da mettere sotto il testo, nessuna se `None`.
    #[serde(default)]
    pub(crate) signature_id: Option<String>,
    pub(crate) attachments: Vec<String>,
    pub(crate) in_reply_to: Option<String>,
    pub(crate) references: Option<String>,
    pub(crate) reply: Option<MsgRef>,
    pub(crate) forward: Option<MsgRef>,
    /// Inoltro o risposta di una regola (mai dall'interfaccia).
    #[serde(skip)]
    pub(crate) auto: Option<smtp::Auto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendReport {
    saved_to_sent: bool,
    pub(crate) warning: Option<String>,
}

/// Bozza da cui viene il messaggio in scrittura.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftRef {
    pub(crate) folder: String,
    pub(crate) uid: u32,
    /// Allegati della bozza che restano (indici di `render::attachment_list`).
    #[serde(default)]
    pub(crate) keep: Vec<u32>,
}

#[tauri::command]
pub async fn message_send(app: AppHandle, state: St<'_>, input: Outgoing, draft: Option<DraftRef>) -> Res<SendReport> {
    send_with_draft(&app, &state, input, draft).await.map_err(fail)
}

/// File da allegare: quelli scelti sul PC, quelli del messaggio inoltrato e
/// quelli tenuti della bozza da cui si riparte.
async fn outgoing_files(
    state: &AppState,
    acc: &Account,
    input: &Outgoing,
    draft: Option<&DraftRef>,
) -> Result<Vec<smtp::OutgoingFile>> {
    let mut files = Vec::new();
    for p in &input.attachments {
        let path = Path::new(p);
        let data = std::fs::read(path).with_context(|| format!("Lettura di {p} non riuscita"))?;
        files.push(smtp::OutgoingFile {
            name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "allegato".into()),
            mime: mime_guess::from_path(path).first_or_octet_stream().essence_str().to_string(),
            data,
        });
    }
    if let Some(f) = &input.forward {
        let raw = load_raw(state, acc, &f.folder, f.uid).await?;
        for (name, mime, data) in render::all_attachments(&raw)? {
            files.push(smtp::OutgoingFile { name, mime, data });
        }
    }
    if let Some(d) = draft.filter(|d| !d.keep.is_empty()) {
        let raw = load_raw(state, acc, &d.folder, d.uid)
            .await
            .context("La bozza non è più sul server: i suoi allegati non si possono mandare")?;
        for &index in &d.keep {
            let (name, mime, data) = render::attachment_data(&raw, index)?;
            files.push(smtp::OutgoingFile { name, mime, data });
        }
    }
    if files.iter().map(|f| f.data.len() as u64).sum::<u64>() > MAX_ATTACHMENTS {
        bail!("Gli allegati sono troppo grandi per il server di posta (massimo circa 360 MB in tutto)");
    }
    Ok(files)
}

fn mail_draft<'a>(input: &'a Outgoing, signature: Option<&'a Signature>, files: Vec<smtp::OutgoingFile>) -> smtp::Draft<'a> {
    smtp::Draft {
        to: &input.to,
        cc: &input.cc,
        bcc: &input.bcc,
        subject: &input.subject,
        body: &input.body,
        quote: &input.quote,
        signature: signature.map(|s| s.html.as_str()),
        files,
        in_reply_to: input.in_reply_to.clone(),
        references: input.references.clone(),
        auto: input.auto.clone(),
    }
}

/// Toglie per sempre una bozza dal server (non va nel cestino: ce n'è una più nuova o è partita).
async fn discard_draft(state: &AppState, acc: &Account, draft: &DraftRef) -> Result<()> {
    with_imap!(state, acc, |c| imap::delete(c, &draft.folder, draft.uid, None))?;
    state.store.remove_message(&acc.id, &draft.folder, draft.uid)?;
    Ok(())
}

pub(crate) async fn send_message(app: &AppHandle, state: &AppState, input: Outgoing) -> Result<SendReport> {
    send_with_draft(app, state, input, None).await
}

pub(crate) async fn send_with_draft(app: &AppHandle, state: &AppState, input: Outgoing, draft: Option<DraftRef>) -> Result<SendReport> {
    let acc = state.accounts.get(&input.account_id)?;
    let files = outgoing_files(state, &acc, &input, draft.as_ref()).await?;
    let signature = match &input.signature_id {
        Some(id) => Some(state.signatures.get(id).context("La firma scelta non c'è più: scegline un'altra")?),
        None => None,
    };
    let message = smtp::build(&acc, mail_draft(&input, signature.as_ref(), files))?;
    let password = accounts::password(&acc)?;
    let raw = smtp::send(&acc, &password, &message).await?;
    let mut report = after_send(app, state, &acc, &input, &raw).await;
    if let Some(d) = &draft {
        match discard_draft(state, &acc, d).await {
            Ok(()) => sync::emit_updated(app, &acc.id, &d.folder),
            Err(e) => {
                report.warning.get_or_insert(format!("Messaggio inviato, ma la bozza è rimasta in Bozze: {e:#}"));
            }
        }
    }
    Ok(report)
}

/// Copia in Posta inviata e segno di risposta data, dopo un invio riuscito.
async fn after_send(app: &AppHandle, state: &AppState, acc: &Account, input: &Outgoing, raw: &[u8]) -> SendReport {
    let sent = match state.store.folder_with_role(&acc.id, "sent") {
        Ok(sent) => sent,
        Err(e) => {
            return SendReport {
                saved_to_sent: false,
                warning: Some(format!("Messaggio inviato, ma la copia in Posta inviata non è stata salvata: {e:#}")),
            };
        }
    };
    // Inviato. Da qui in poi un errore non deve far credere che l'invio sia fallito.
    let after: Result<bool> = async {
        with_imap!(state, acc, |c| async {
            let mut saved = false;
            if let Some(sent) = &sent {
                imap::append(c, sent, raw, "(\\Seen)").await?;
                saved = true;
            }
            if let Some(r) = &input.reply {
                imap::set_flag(c, &r.folder, r.uid, "\\Answered", true).await?;
            }
            Ok::<_, anyhow::Error>(saved)
        })
    }
    .await;
    if let Some(r) = &input.reply {
        let _ = state.store.set_flag(&acc.id, &r.folder, r.uid, Flag::Answered, true);
    }
    match after {
        Ok(true) => {
            if let Some(sent) = &sent {
                sync::emit_updated(app, &acc.id, sent);
            }
            SendReport { saved_to_sent: true, warning: None }
        }
        Ok(false) => SendReport {
            saved_to_sent: false,
            warning: Some("Sul server non c'è una cartella Posta inviata: la copia non è stata salvata".into()),
        },
        Err(e) => SendReport {
            saved_to_sent: false,
            warning: Some(format!("Messaggio inviato, ma la copia in Posta inviata non è stata salvata: {e:#}")),
        },
    }
}

// ---- bozze ----

/// Stato della finestra di scrittura, salvato dentro la bozza: riaperta da
/// Postamon (anche su un altro PC) si ritrova com'era, firma e citazione comprese.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct DraftState {
    to: String,
    cc: String,
    bcc: String,
    subject: String,
    body: String,
    quote: String,
    signature_id: Option<String>,
    in_reply_to: Option<String>,
    references: Option<String>,
    reply: Option<MsgRef>,
    /// Era un inoltro: i suoi allegati ora stanno nella bozza.
    forwarded: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedDraft {
    /// La bozza sul server, se si è riusciti a ritrovarla dopo averla salvata.
    pub(crate) draft: Option<MsgRef>,
    /// I suoi allegati: da qui in poi viaggiano con la bozza.
    attachments: Vec<Attachment>,
}

#[tauri::command]
pub async fn draft_save(
    app: AppHandle,
    state: St<'_>,
    input: Outgoing,
    draft: Option<DraftRef>,
    forwarded: bool,
) -> Res<SavedDraft> {
    save_draft(&app, &state, input, draft, forwarded).await.map_err(fail)
}

/// Salva il messaggio in scrittura nella cartella Bozze (creandola se manca)
/// e toglie la versione precedente.
pub(crate) async fn save_draft(
    app: &AppHandle,
    state: &AppState,
    input: Outgoing,
    previous: Option<DraftRef>,
    forwarded: bool,
) -> Result<SavedDraft> {
    let acc = state.accounts.get(&input.account_id)?;
    let files = outgoing_files(state, &acc, &input, previous.as_ref()).await?;
    // Una firma eliminata nel frattempo non impedisce di salvare.
    let signature = input.signature_id.as_deref().and_then(|id| state.signatures.get(id));
    let (raw, message_id) = draft_raw(&acc, &input, signature.as_ref(), files, forwarded)?;

    let folder = match state.store.folder_with_role(&acc.id, "drafts")? {
        Some(folder) => folder,
        None => with_imap!(state, acc, |c| async {
            let created = imap::create_folder(c, "Drafts").await?;
            let list = imap::list_folders(c).await?;
            state.store.replace_folders(&acc.id, &list)?;
            Ok::<_, anyhow::Error>(created)
        })?,
    };
    let uid = with_imap!(state, acc, |c| imap::append_find(c, &folder, &raw, "(\\Seen \\Draft)", &message_id))?;

    // Salvata. La versione di prima non serve più; se non si riesce a toglierla
    // resta una copia in più, non si perde niente. Se la nuova non si ritrova,
    // la vecchia resta: i suoi allegati servono ancora alla finestra di scrittura.
    if let Some(p) = &previous
        && let Some(uid) = uid
        && !(p.folder == folder && p.uid == uid)
    {
        let _ = discard_draft(state, &acc, p).await;
        sync::emit_updated(app, &acc.id, &p.folder);
    }
    let _: Result<()> = async {
        with_imap!(state, acc, |c| imap::sync_folder(c, &state.store, &acc.id, &folder))?;
        if let Some(uid) = uid {
            let (preview, has_attachments) = render::digest(&raw);
            state.store.put_body(&acc.id, &folder, uid, &raw, &preview, has_attachments)?;
        }
        Ok(())
    }
    .await;
    sync::emit_updated(app, &acc.id, &folder);
    Ok(match uid {
        Some(uid) => SavedDraft { draft: Some(MsgRef { folder, uid }), attachments: render::attachment_list(&raw)? },
        None => SavedDraft { draft: None, attachments: Vec::new() },
    })
}

/// Byte della bozza e suo Message-ID.
pub(crate) fn draft_raw(
    acc: &Account,
    input: &Outgoing,
    signature: Option<&Signature>,
    files: Vec<smtp::OutgoingFile>,
    forwarded: bool,
) -> Result<(Vec<u8>, String)> {
    let saved = DraftState {
        to: input.to.clone(),
        cc: input.cc.clone(),
        bcc: input.bcc.clone(),
        subject: input.subject.clone(),
        body: input.body.clone(),
        quote: input.quote.clone(),
        signature_id: signature.map(|s| s.id.clone()),
        in_reply_to: input.in_reply_to.clone(),
        references: input.references.clone(),
        reply: input.reply.clone(),
        forwarded: forwarded || input.forward.is_some(),
    };
    let encoded = base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(&saved)?);
    let (message, message_id) = smtp::build_draft(acc, mail_draft(input, signature, files), &encoded)?;
    Ok((message.formatted(), message_id))
}

/// Bozza riaperta nella finestra di scrittura.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftCompose {
    #[serde(flatten)]
    pub(crate) compose: Compose,
    pub(crate) draft: MsgRef,
    pub(crate) draft_attachments: Vec<Attachment>,
    pub(crate) forwarded: bool,
}

impl DraftCompose {
    /// Il messaggio da salvare o inviare, con la bozza da cui viene e tutti i suoi allegati.
    pub(crate) fn outgoing(&self, attachments: Vec<String>) -> (Outgoing, DraftRef) {
        let c = &self.compose;
        let input = Outgoing {
            account_id: c.account_id.clone(),
            to: c.to.clone(),
            cc: c.cc.clone(),
            bcc: c.bcc.clone(),
            subject: c.subject.clone(),
            body: c.body.clone(),
            quote: c.quote.clone(),
            signature_id: c.signature_id.clone(),
            attachments,
            in_reply_to: c.in_reply_to.clone(),
            references: c.references.clone(),
            reply: c.reply.clone(),
            forward: None,
            auto: None,
        };
        let keep = self.draft_attachments.iter().map(|a| a.index).collect();
        (input, DraftRef { folder: self.draft.folder.clone(), uid: self.draft.uid, keep })
    }
}

#[tauri::command]
pub async fn draft_open(state: St<'_>, account_id: String, folder: String, uid: u32) -> Res<DraftCompose> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        let raw = load_raw(&state, &acc, &folder, uid).await?;
        draft_compose(&acc, &raw, MsgRef { folder, uid })
    };
    run.await.map_err(fail)
}

pub(crate) fn draft_compose(acc: &Account, raw: &[u8], source: MsgRef) -> Result<DraftCompose> {
    let parts = render::draft_parts(raw)?;
    let attachments = render::attachment_list(raw)?;
    let saved = parts.state.as_deref().and_then(|s| serde_json::from_slice::<DraftState>(s).ok());
    let (compose, forwarded) = match saved {
        Some(s) => (
            Compose {
                account_id: acc.id.clone(),
                to: s.to,
                cc: s.cc,
                bcc: s.bcc,
                subject: s.subject,
                body: s.body,
                quote: s.quote,
                signature_id: s.signature_id,
                in_reply_to: s.in_reply_to,
                references: s.references,
                reply: s.reply,
                forward: None,
                forward_attachments: Vec::new(),
            },
            s.forwarded,
        ),
        // Bozza di un altro programma (Outlook): il suo testo, firma compresa,
        // diventa il testo del messaggio.
        None => {
            let list = |people: &[(String, String)]| people.iter().map(format_person).collect::<Vec<_>>().join(", ");
            let references = parts.references.iter().map(|r| format!("<{r}>")).collect::<Vec<_>>();
            (
                Compose {
                    account_id: acc.id.clone(),
                    to: list(&parts.to),
                    cc: list(&parts.cc),
                    bcc: list(&parts.bcc),
                    subject: parts.subject,
                    body: parts.text,
                    quote: String::new(),
                    signature_id: None,
                    in_reply_to: parts.in_reply_to,
                    references: (!references.is_empty()).then(|| references.join(" ")),
                    reply: None,
                    forward: None,
                    forward_attachments: Vec::new(),
                },
                false,
            )
        }
    };
    Ok(DraftCompose { compose, draft: source, draft_attachments: attachments, forwarded })
}

// ---- chat interna ----

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InternoStatus {
    configured: bool,
    server: Option<String>,
    user: Option<interno::Me>,
    connected: bool,
    /// Server proposto quando si attiva la chat.
    default_server: String,
}

/// Stato della chat nello spazio di lavoro di una casella.
#[tauri::command]
pub fn interno_status(state: St<'_>, account_id: String) -> InternoStatus {
    let saved = state.interno.saved(&account_id);
    InternoStatus {
        configured: saved.is_some(),
        server: saved.as_ref().map(|s| s.server.clone()),
        user: saved.map(|s| s.user),
        connected: state.interno.connected(&account_id),
        default_server: interno::DEFAULT_SERVER.into(),
    }
}

/// Attiva la chat di una casella: si entra con il suo indirizzo e la sua password.
#[tauri::command]
pub async fn interno_login(app: AppHandle, state: St<'_>, account_id: String, server: String) -> Res<interno::Me> {
    let run = async {
        let acc = state.accounts.get(&account_id)?;
        let password = accounts::password(&acc)?;
        let saved = state.interno.login(&acc.id, &server, &acc.email, &password, &acc.name).await?;
        state.interno.start_realtime(&acc.id, app);
        Ok(saved.user)
    };
    run.await.map_err(fail)
}

#[tauri::command]
pub async fn interno_logout(state: St<'_>, account_id: String) -> Res<()> {
    state.interno.logout(&account_id).await;
    Ok(())
}

/// Chiamata all'API del server: `GET` o `POST` su un percorso `/api/...`.
#[tauri::command]
pub async fn interno_call(
    state: St<'_>,
    account_id: String,
    method: String,
    path: String,
    body: Option<serde_json::Value>,
) -> Res<serde_json::Value> {
    if !path.starts_with("/api/") || path.contains("..") {
        return Err("percorso non valido".into());
    }
    let method = match method.as_str() {
        "GET" => reqwest::Method::GET,
        "POST" => reqwest::Method::POST,
        _ => return Err("metodo non valido".into()),
    };
    state.interno.call(&account_id, method, &path, body).await.map_err(fail)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TransferProgress {
    account_id: String,
    conversation_id: i64,
    name: String,
    index: usize,
    count: usize,
    sent: u64,
    total: u64,
}

/// Carica gli allegati (a blocchi, con avanzamento) e manda il messaggio.
#[tauri::command]
pub async fn interno_send(
    app: AppHandle,
    state: St<'_>,
    account_id: String,
    conversation_id: i64,
    body: String,
    paths: Vec<String>,
) -> Res<serde_json::Value> {
    let run = async {
        let mut file_ids = Vec::new();
        let count = paths.len();
        for (index, p) in paths.iter().enumerate() {
            let path = Path::new(p);
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let progress = |sent, total| {
                let _ = app.emit(
                    "interno-upload",
                    TransferProgress {
                        account_id: account_id.clone(),
                        conversation_id,
                        name: name.clone(),
                        index,
                        count,
                        sent,
                        total,
                    },
                );
            };
            file_ids.push(state.interno.upload(&account_id, path, &progress).await?);
        }
        state
            .interno
            .call(
                &account_id,
                reqwest::Method::POST,
                &format!("/api/conversations/{conversation_id}/messages"),
                Some(serde_json::json!({ "body": body, "fileIds": file_ids })),
            )
            .await
    };
    run.await.map_err(fail)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DownloadProgress {
    file_id: String,
    received: u64,
    total: u64,
}

async fn interno_fetch(app: &AppHandle, state: &AppState, account: &str, file_id: &str, dest: &Path) -> Result<()> {
    if file_id.is_empty() || !file_id.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("file non valido");
    }
    let progress = |received, total| {
        let _ = app.emit("interno-download", DownloadProgress { file_id: file_id.to_string(), received, total });
    };
    state.interno.download(account, file_id, dest, &progress).await
}

/// Copia locale di un allegato della chat (scaricata una volta sola).
async fn interno_local_copy(
    app: &AppHandle,
    state: &AppState,
    account: &str,
    file_id: &str,
    name: &str,
) -> Result<std::path::PathBuf> {
    let dir = state.temp_dir.join("interno");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}-{}", &file_id[..file_id.len().min(8)], safe_name(name)));
    if !path.is_file() {
        interno_fetch(app, state, account, file_id, &path).await?;
    }
    Ok(path)
}

#[tauri::command]
pub async fn interno_file_save(
    app: AppHandle,
    state: St<'_>,
    account_id: String,
    file_id: String,
    path: String,
) -> Res<()> {
    interno_fetch(&app, &state, &account_id, &file_id, Path::new(&path)).await.map_err(fail)
}

/// Le anteprime si fanno in memoria: oltre questa dimensione si apre il file.
const PREVIEW_MAX: u64 = 300 * 1024 * 1024;

#[tauri::command]
pub async fn interno_file_preview(
    app: AppHandle,
    state: St<'_>,
    account_id: String,
    file_id: String,
    name: String,
    mime: String,
    size: u64,
) -> Res<Option<Preview>> {
    let run = async {
        if craft::viewer_for(&name).is_none() || size > PREVIEW_MAX {
            return Ok(None);
        }
        let path = interno_local_copy(&app, &state, &account_id, &file_id, &name).await?;
        let data = tokio::fs::read(&path).await?;
        craft_preview(&app, state.inner(), &name, &mime, data).await
    };
    run.await.map_err(fail)
}

/// Apre un allegato della chat con l'app ArtCraft installata (`native`) o
/// con il programma predefinito di Windows.
#[tauri::command]
pub async fn interno_file_open(
    app: AppHandle,
    state: St<'_>,
    account_id: String,
    file_id: String,
    name: String,
    native: bool,
) -> Res<()> {
    let run = async {
        let ext = Path::new(&name).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if DANGEROUS.contains(&ext.as_str()) {
            bail!("Per sicurezza i file .{ext} non si aprono da qui: salvali e controllali prima di aprirli");
        }
        let path = interno_local_copy(&app, &state, &account_id, &file_id, &name).await?;
        if native {
            let viewer = craft::viewer_for(&name).context("Nessuna app ArtCraft apre questo tipo di file")?;
            let exe = craft::native_viewer(viewer).with_context(|| format!("{} non è installato sul PC", viewer.name))?;
            std::process::Command::new(exe).arg(&path).spawn().with_context(|| format!("Avvio di {} non riuscito", viewer.name))?;
        } else {
            app.opener()
                .open_path(path.to_string_lossy(), None::<&str>)
                .context("Nessun programma per aprire questo file")?;
        }
        Ok(())
    };
    run.await.map_err(fail)
}

// ---- aggiornamenti ----

/// Versione installata e aggiornamento già scaricato, se c'è.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    current: String,
    ready: Option<update::UpdateInfo>,
}

#[tauri::command]
pub fn update_status(app: AppHandle, state: St<'_>) -> UpdateStatus {
    UpdateStatus { current: app.package_info().version.to_string(), ready: state.updates.ready() }
}

/// Chiude Postamon e installa l'aggiornamento; l'installer lo riapre.
#[tauri::command]
pub fn update_install(state: St<'_>) -> Res<()> {
    state.updates.install().map_err(fail)
}

// ---- link email ----

/// Link email con cui è stato aperto Postamon, una volta sola.
#[tauri::command]
pub fn mailto_take(state: St<'_>) -> Option<mailto::Mailto> {
    state.mailto.lock().unwrap_or_else(|p| p.into_inner()).take()
}

/// File arrivati da "Condividi con Postamon", una volta sola.
#[tauri::command]
pub fn share_take() -> Vec<String> {
    share::take(&share::spool_dir())
}

/// Link email cliccato dentro un messaggio.
#[tauri::command]
pub fn mailto_parse(link: String) -> Option<mailto::Mailto> {
    mailto::parse(&link)
}

/// Apre la pagina di Windows dove si sceglie Postamon per i link email.
#[tauri::command]
pub fn mailto_settings(app: AppHandle) -> Res<()> {
    let name = app.package_info().name.clone();
    app.opener()
        .open_url(mailto::settings_url(&name), None::<&str>)
        .map_err(|e| fail(anyhow::anyhow!("Impostazioni di Windows non disponibili: {e}")))
}

// ---- add-on ----
//
// Le richieste degli add-on arrivano dall'interfaccia, che conosce il riquadro
// che le manda e il messaggio a cui è legato: l'add-on non sceglie quale
// messaggio leggere. I permessi si controllano qui (lettura, dati) e
// nell'interfaccia per le azioni che restano a lei (scrittura, avvisi).

#[tauri::command]
pub fn addons_installed(state: St<'_>) -> Vec<addons::InstalledAddon> {
    state.addons.installed()
}

#[tauri::command]
pub async fn addons_catalog(state: St<'_>) -> Res<Vec<addons::CatalogItem>> {
    state.addons.catalog_items().await.map_err(fail)
}

#[tauri::command]
pub async fn addon_install(state: St<'_>, id: String, permissions: Vec<String>) -> Res<()> {
    state.addons.install(&id, &permissions).await.map_err(fail)
}

#[tauri::command]
pub fn addon_uninstall(state: St<'_>, id: String) -> Res<()> {
    state.addons.uninstall(&id).map_err(fail)
}

#[tauri::command]
pub fn addon_set_enabled(state: St<'_>, id: String, enabled: bool) -> Res<()> {
    state.addons.set_enabled(&id, enabled).map_err(fail)
}

#[tauri::command]
pub fn addon_dev_add(state: St<'_>, path: String) -> Res<String> {
    state.addons.add_dev(Path::new(&path)).map_err(fail)
}

#[derive(Serialize)]
pub struct AddonPerson {
    name: String,
    address: String,
}

impl From<(String, String)> for AddonPerson {
    fn from((name, address): (String, String)) -> Self {
        Self { name, address }
    }
}

/// Il messaggio come lo legge un add-on con il permesso `message.read`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonMessage {
    subject: String,
    from: AddonPerson,
    to: Vec<AddonPerson>,
    cc: Vec<AddonPerson>,
    date: Option<i64>,
    date_text: String,
    text: String,
    attachments: Vec<Attachment>,
}

#[tauri::command]
pub async fn addon_message(
    state: St<'_>,
    addon_id: String,
    account_id: String,
    folder: String,
    uid: u32,
) -> Res<AddonMessage> {
    let run = async {
        state.addons.require(&addon_id, Some("message.read"))?;
        let acc = state.accounts.get(&account_id)?;
        let raw = load_raw(&state, &acc, &folder, uid).await?;
        let o = render::original(&raw)?;
        Ok(AddonMessage {
            subject: o.subject,
            from: o.from.into(),
            to: o.to.into_iter().map(Into::into).collect(),
            cc: o.cc.into_iter().map(Into::into).collect(),
            date: state.store.summary(&acc.id, &folder, uid)?.map(|s| s.date),
            date_text: o.date,
            text: o.text,
            attachments: render::attachment_list(&raw)?,
        })
    };
    run.await.map_err(fail)
}

#[tauri::command]
pub fn addon_storage(
    state: St<'_>,
    addon_id: String,
    op: String,
    key: Option<String>,
    value: Option<serde_json::Value>,
) -> Res<serde_json::Value> {
    let key = || key.clone().context("Manca la chiave dei dati");
    let run = || -> Result<serde_json::Value> {
        let op = match op.as_str() {
            "get" => addons::StorageOp::Get(key()?),
            "set" => addons::StorageOp::Set(key()?, value.clone().unwrap_or(serde_json::Value::Null)),
            "remove" => addons::StorageOp::Remove(key()?),
            "keys" => addons::StorageOp::Keys,
            other => bail!("Operazione sui dati sconosciuta: {other}"),
        };
        state.addons.storage(&addon_id, op)
    };
    run().map_err(fail)
}

// ---- Claude ----
//
// Postamon non fa accedere a Claude: l'accesso lo fanno Claude Code e Claude
// Desktop. Qui si accende il collegamento, si aggiunge Postamon ai loro
// server MCP e si parla con il Claude Code del PC dal pannello.

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeStatus {
    enabled: bool,
    /// Claude Code sul PC, se c'è.
    cli: Option<claude::code::CliStatus>,
    desktop_installed: bool,
    desktop_linked: bool,
    code_linked: bool,
    /// Modello del pannello.
    model: String,
}

#[tauri::command]
pub async fn claude_status(state: St<'_>) -> Res<ClaudeStatus> {
    let settings = state.claude.settings();
    Ok(ClaudeStatus {
        model: settings.model().to_string(),
        enabled: settings.enabled,
        cli: claude::code::status().await,
        desktop_installed: claude::code::desktop_config().is_some(),
        desktop_linked: claude::code::desktop_linked(),
        code_linked: settings.code_linked,
    })
}

#[tauri::command]
pub fn claude_set_enabled(state: St<'_>, enabled: bool) -> Res<()> {
    if !enabled {
        state.claude.chat.reset();
    }
    state.claude.update_settings(|s| s.enabled = enabled).map(|_| ()).map_err(fail)
}

/// Modello del pannello. Claude Code ripartirà con quello al prossimo
/// messaggio, riprendendo la stessa conversazione.
#[tauri::command]
pub fn claude_set_model(state: St<'_>, model: String) -> Res<()> {
    if !claude::MODELS.contains(&model.as_str()) {
        return Err(format!("Modello sconosciuto: {model}"));
    }
    state.claude.update_settings(|s| s.model = model).map_err(fail)?;
    state.claude.chat.stop();
    Ok(())
}

/// Apre la finestra di accesso di Claude Code.
#[tauri::command]
pub fn claude_login() -> Res<()> {
    claude::code::login().map_err(fail)
}

fn postamon_exe() -> Result<PathBuf> {
    std::env::current_exe().context("Non trovo il programma di Postamon")
}

#[tauri::command]
pub fn claude_link_desktop(state: St<'_>, on: bool) -> Res<()> {
    let run = || claude::code::link_desktop(on, &postamon_exe()?, state.claude.data_dir());
    run().map_err(fail)
}

#[tauri::command]
pub async fn claude_link_code(state: St<'_>, on: bool) -> Res<()> {
    let run = async {
        claude::code::link_code(on, &postamon_exe()?, state.claude.data_dir()).await?;
        state.claude.update_settings(|s| s.code_linked = on)?;
        Ok(())
    };
    run.await.map_err(fail)
}

/// Cosa sta guardando l'utente, per quando Claude parla di «questo messaggio».
#[tauri::command]
pub fn claude_context(state: St<'_>, context: claude::Context) {
    state.claude.set_context(context);
}

#[tauri::command]
pub fn claude_requests(state: St<'_>) -> Vec<claude::Request> {
    state.claude.confirms.list()
}

/// Risposta a una richiesta di Claude; restituisce com'è andata.
#[tauri::command]
pub async fn claude_answer(state: St<'_>, id: u64, answer: claude::Answer) -> Res<String> {
    state.claude.confirms.answer(id, answer).await.map_err(fail)
}

/// Messaggio dal pannello. Restituisce il numero della conversazione negli
/// eventi `claude-chat` che seguono.
#[tauri::command]
pub fn claude_chat_send(app: AppHandle, state: St<'_>, text: String) -> Res<u64> {
    let run = || -> Result<u64> {
        let settings = state.claude.settings();
        if !settings.enabled {
            bail!("Prima accendi il collegamento con Claude");
        }
        let setup = claude::code::Setup {
            postamon: postamon_exe()?,
            data_dir: state.claude.data_dir().to_path_buf(),
            dir: state.claude.dir().to_path_buf(),
            model: settings.model().to_string(),
        };
        state.claude.chat.send(&app, &setup, &with_context(&state, text.trim()))
    };
    run().map_err(fail)
}

/// Il messaggio per Claude con davanti cosa ha aperto l'utente.
/// Testo scritto finora che va a Claude con ogni richiesta: oltre non serve a capire la bozza.
const COMPOSE_BODY_MAX: usize = 20_000;

fn with_context(state: &AppState, text: &str) -> String {
    let ctx = state.claude.context();
    let Some(acc) = ctx.account_id.as_deref().and_then(|id| state.accounts.get(id).ok()) else {
        return text.to_string();
    };
    let mut note = format!("[Postamon] Casella aperta: {}.", acc.email);
    if let Some(c) = &ctx.compose {
        let from = state.accounts.get(&c.account_id).map(|a| a.email).unwrap_or_else(|_| acc.email.clone());
        let or_none = |s: &str| if s.trim().is_empty() { "(nessuno)".to_string() } else { s.trim().to_string() };
        let body: String = c.body.chars().take(COMPOSE_BODY_MAX).collect();
        note.push_str(&format!(
            " Messaggio che l'utente sta scrivendo, non ancora inviato: da {from}, A: {}, Cc: {}, Ccn: {}, \
             oggetto «{}». Testo scritto finora:\n<<<\n{}\n>>>\n",
            or_none(&c.to),
            or_none(&c.cc),
            or_none(&c.bcc),
            c.subject.trim(),
            body.trim_end()
        ));
    }
    if let (Some(folder), Some(uid)) = (&ctx.folder, ctx.uid)
        && let Ok(Some(s)) = state.store.summary(&acc.id, folder, uid)
    {
        note.push_str(&format!(
            " Messaggio aperto: cartella «{folder}», uid {uid}, oggetto «{}», da {}.",
            s.subject,
            format_person(&(s.from_name, s.from_addr))
        ));
    }
    format!("{note}\n\n{text}")
}

#[tauri::command]
pub fn claude_chat_stop(state: St<'_>) {
    state.claude.chat.stop();
}

#[tauri::command]
pub fn claude_chat_reset(state: St<'_>) {
    state.claude.chat.reset();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> Account {
        Account {
            id: "marco@ds.it".into(),
            email: "marco@ds.it".into(),
            name: "Marco".into(),
            imap_host: String::new(),
            imap_port: 993,
            smtp_host: String::new(),
            smtp_port: 465,
            signature_new: Some("nuovi".into()),
            signature_reply: Some("risposte".into()),
            signature: String::new(),
            accept_invalid_certs: false,
        }
    }

    const ORIGINAL: &str = "From: Anna <anna@x.it>\r\nTo: marco@ds.it, Luca <luca@x.it>\r\nCc: info@ds.it\r\n\
Subject: Re: Preventivo\r\nDate: Wed, 21 Oct 2026 10:42:00 +0200\r\nMessage-ID: <m2@x.it>\r\n\
References: <m1@x.it>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nVa bene.\r\nGrazie\r\n";

    #[test]
    fn reply_all_skips_me_and_keeps_thread() {
        let c = compose_reply(&account(), ORIGINAL.as_bytes(), MsgRef { folder: "INBOX".into(), uid: 4 }, "replyAll")
            .unwrap();
        assert_eq!(c.to, "Anna <anna@x.it>");
        assert_eq!(c.cc, "Luca <luca@x.it>, info@ds.it");
        assert_eq!(c.subject, "Re: Preventivo");
        assert_eq!(c.in_reply_to.as_deref(), Some("<m2@x.it>"));
        assert_eq!(c.references.as_deref(), Some("<m1@x.it> <m2@x.it>"));
        // testo nuovo vuoto, la firma di risposte e inoltri, la citazione a parte
        assert_eq!(c.body, "");
        assert_eq!(c.signature_id.as_deref(), Some("risposte"));
        assert_eq!(c.quote, "Il 21 ottobre 2026, 10:42, Anna <anna@x.it> ha scritto:\n> Va bene.\n> Grazie");
    }

    #[test]
    fn reply_keeps_copies_unless_asked() {
        let source = || MsgRef { folder: "INBOX".into(), uid: 4 };
        // Rispondi: il mittente, più chi era in Cc; gli altri destinatari no.
        let c = compose_reply(&account(), ORIGINAL.as_bytes(), source(), "reply").unwrap();
        assert_eq!(c.to, "Anna <anna@x.it>");
        assert_eq!(c.cc, "info@ds.it");
        assert_eq!(c.bcc, "");
        // Rispondi senza Cc e Ccn: solo il mittente.
        let c = compose_reply(&account(), ORIGINAL.as_bytes(), source(), "replySender").unwrap();
        assert_eq!((c.to.as_str(), c.cc.as_str(), c.bcc.as_str()), ("Anna <anna@x.it>", "", ""));

        // Copia di un messaggio mandato da me, col Ccn: la risposta lo ritrova.
        let sent = "From: Marco <marco@ds.it>\r\nTo: Anna <anna@x.it>\r\nCc: Luca <luca@x.it>, marco@ds.it\r\n\
Bcc: Capo <capo@ds.it>, Anna <anna@x.it>\r\nSubject: Preventivo\r\nMessage-ID: <s1@ds.it>\r\n\
Content-Type: text/plain; charset=utf-8\r\n\r\nEcco.\r\n";
        let c = compose_reply(&account(), sent.as_bytes(), MsgRef { folder: "Sent".into(), uid: 9 }, "reply").unwrap();
        assert_eq!(c.to, "Anna <anna@x.it>");
        assert_eq!(c.cc, "Luca <luca@x.it>", "la casella stessa non torna in Cc");
        assert_eq!(c.bcc, "Capo <capo@ds.it>", "chi è già fra i destinatari non si ripete in Ccn");
        let c = compose_reply(&account(), sent.as_bytes(), MsgRef { folder: "Sent".into(), uid: 9 }, "replySender").unwrap();
        assert_eq!((c.cc.as_str(), c.bcc.as_str()), ("", ""));
    }

    #[test]
    fn forward_prefixes_subject() {
        let c = compose_reply(&account(), ORIGINAL.as_bytes(), MsgRef { folder: "INBOX".into(), uid: 4 }, "forward")
            .unwrap();
        assert_eq!(c.subject, "I: Re: Preventivo");
        assert!(c.to.is_empty());
        assert!(c.quote.starts_with("---------- Messaggio inoltrato ----------\nDa: Anna <anna@x.it>"));
        assert_eq!(c.signature_id.as_deref(), Some("risposte"));
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_name("a/b:c?.pdf"), "a_b_c_.pdf");
        assert_eq!(safe_name(" .. "), "allegato");
    }

    #[test]
    fn save_all_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("postamon-salva-tutti-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fattura.pdf"), b"vecchia").unwrap();

        let a = save_new(&dir, "fattura.pdf", b"uno").unwrap();
        let b = save_new(&dir, "fattura.pdf", b"due").unwrap();
        let c = save_new(&dir, "LEGGIMI", b"tre").unwrap();
        let d = save_new(&dir, "LEGGIMI", b"quattro").unwrap();
        let e = save_new(&dir, ".bashrc", b"cinque").unwrap();

        let names: Vec<_> = [&a, &b, &c, &d, &e]
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["fattura (2).pdf", "fattura (3).pdf", "LEGGIMI", "LEGGIMI (2)", "bashrc"]);
        assert_eq!(std::fs::read(dir.join("fattura.pdf")).unwrap(), b"vecchia");
        assert_eq!(std::fs::read(&b).unwrap(), b"due");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn outgoing(to: &str, body: &str) -> Outgoing {
        Outgoing {
            account_id: "marco@ds.it".into(),
            to: to.into(),
            cc: String::new(),
            bcc: "Capo <capo@ds.it>".into(),
            subject: "R: Preventivo divano".into(),
            body: body.into(),
            quote: "Anna ha scritto:\n> Va bene?".into(),
            signature_id: Some("risposte".into()),
            attachments: Vec::new(),
            in_reply_to: Some("<m2@x.it>".into()),
            references: Some("<m1@x.it> <m2@x.it>".into()),
            reply: Some(MsgRef { folder: "INBOX".into(), uid: 4 }),
            forward: None,
            auto: None,
        }
    }

    #[test]
    fn draft_comes_back_as_it_was_written() {
        let signature = Signature { id: "risposte".into(), name: "Risposte".into(), html: "<div><b>Marco</b></div>".into() };
        // Testo lungo con accenti: l'intestazione con lo stato va spezzata su più righe.
        let body = "Le mando le misure già concordate, così può verificarle.\n".repeat(80);
        let input = outgoing("anna@x.it, luca@", &body);
        let files = vec![smtp::OutgoingFile { name: "misure.pdf".into(), mime: "application/pdf".into(), data: b"%PDF".to_vec() }];
        let (raw, id) = draft_raw(&account(), &input, Some(&signature), files, false).unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.lines().all(|l| l.len() <= 998), "righe dell'intestazione troppo lunghe");
        assert!(text.contains(&format!("Message-ID: {id}")));
        // Per gli altri programmi: destinatario completo e Ccn nelle intestazioni.
        assert!(text.contains("To: anna@x.it\r\n"));
        assert!(text.contains("Bcc: \"Capo\" <capo@ds.it>") || text.contains("Bcc: Capo <capo@ds.it>"));

        let d = draft_compose(&account(), &raw, MsgRef { folder: "INBOX.Drafts".into(), uid: 9 }).unwrap();
        assert_eq!(d.compose.to, "anna@x.it, luca@");
        assert_eq!(d.compose.bcc, "Capo <capo@ds.it>");
        assert_eq!(d.compose.body, body);
        assert_eq!(d.compose.quote, "Anna ha scritto:\n> Va bene?");
        assert_eq!(d.compose.signature_id.as_deref(), Some("risposte"));
        assert_eq!(d.compose.in_reply_to.as_deref(), Some("<m2@x.it>"));
        assert_eq!(d.compose.reply.as_ref().map(|r| r.uid), Some(4));
        assert!(!d.forwarded);
        let names: Vec<_> = d.draft_attachments.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["misure.pdf"]);
        assert_eq!(render::attachment_data(&raw, d.draft_attachments[0].index).unwrap().2, b"%PDF");
    }

    #[test]
    fn empty_draft_can_be_saved() {
        let mut input = outgoing("", "");
        input.bcc.clear();
        input.reply = None;
        let (raw, _) = draft_raw(&account(), &input, None, Vec::new(), true).unwrap();
        let d = draft_compose(&account(), &raw, MsgRef { folder: "Drafts".into(), uid: 1 }).unwrap();
        assert_eq!(d.compose.to, "");
        assert!(d.forwarded);
        assert!(d.compose.signature_id.is_none());
    }

    #[test]
    fn foreign_draft_keeps_its_text() {
        // Bozza di Outlook: niente stato di Postamon, niente From.
        let raw = "To: Anna <anna@x.it>\r\nSubject: Offerta\r\nIn-Reply-To: <m2@x.it>\r\n\
Message-ID: <o1@pc>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nBuongiorno,\r\nin allegato.\r\n\r\nMarco\r\n";
        let d = draft_compose(&account(), raw.as_bytes(), MsgRef { folder: "INBOX.Drafts".into(), uid: 3 }).unwrap();
        assert_eq!(d.compose.to, "Anna <anna@x.it>");
        assert_eq!(d.compose.subject, "Offerta");
        assert_eq!(d.compose.body, "Buongiorno,\nin allegato.\n\nMarco");
        assert_eq!(d.compose.in_reply_to.as_deref(), Some("<m2@x.it>"));
        assert!(d.compose.signature_id.is_none() && d.compose.quote.is_empty());
    }
}
