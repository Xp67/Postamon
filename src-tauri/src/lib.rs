//! Postamon: client di posta IMAP/SMTP per le caselle aziendali.
//!
//! - `accounts`: caselle configurate (`accounts.json`) e password nella
//!   Gestione credenziali di Windows.
//! - `store`: archivio locale SQLite (cartelle, intestazioni, messaggi scaricati).
//! - `imap`: connessione, sincronizzazione e operazioni sul server di posta.
//! - `signatures`: elenco delle firme (HTML con immagini), import da Outlook.
//! - `smtp`: composizione e invio dei messaggi.
//! - `render`: lettura MIME e preparazione dell'HTML da mostrare, ripulito.
//! - `sync`: controllo periodico della posta in arrivo e notifiche.
//! - `rules`: regole della posta in arrivo e risposte automatiche.
//! - `jev`: domande a Jev di TypeSafe AI sulla posta in arrivo (smistamento).
//! - `todos`: i da fare della casella, a mano, dal messaggio aperto o da Jev.
//! - `craft`: anteprima degli allegati con le app ArtCraft e loro installazione.
//! - `interno`: chat interna con il server Postamon interno.
//! - `update`: aggiornamenti automatici dal server interno.
//! - `addons`: add-on installati dal catalogo firmato, serviti isolati.
//! - `mailto`: Postamon come programma per i link email.
//! - `share`: "Condividi con Postamon" nel menu dei file di Esplora risorse.
//! - `claude`: gli strumenti di Postamon per Claude (MCP) e il pannello Claude.
//! - `commands`: i comandi chiamati dall'interfaccia.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{Emitter, Manager};

/// Esegue un'operazione IMAP sulla connessione della casella. Se l'operazione
/// fallisce o va oltre il tempo massimo la connessione viene scartata, così
/// la volta dopo se ne apre una nuova.
macro_rules! with_imap {
    ($state:expr, $acc:expr, |$c:ident| $body:expr) => {{
        let mut lease = $state.imap.lease(&$acc).await?;
        let result = {
            let $c: &mut $crate::imap::Conn = lease.conn();
            match tokio::time::timeout(std::time::Duration::from_secs(300), $body).await {
                Ok(r) => r,
                Err(_) => Err(anyhow::anyhow!("Il server di posta non risponde")),
            }
        };
        if result.is_err() {
            lease.poison();
        }
        result
    }};
}

mod accounts;
mod addons;
#[cfg(windows)]
mod chrome;
mod claude;
mod commands;
mod craft;
mod imap;
mod interno;
mod jev;
mod mailto;
mod outlook;
mod render;
mod rules;
mod share;
mod signatures;
mod smtp;
mod store;
mod sync;
mod todos;
mod update;

pub struct AppState {
    pub accounts: accounts::Accounts,
    pub signatures: signatures::Signatures,
    pub rules: rules::Rules,
    pub jev: jev::Jev,
    pub store: store::Store,
    pub imap: imap::Pool,
    pub craft: craft::Craft,
    pub interno: Arc<interno::Interno>,
    pub updates: update::Updates,
    pub addons: addons::Addons,
    pub claude: claude::Claude,
    /// Link email con cui è stato aperto Postamon, finché l'interfaccia non lo prende.
    pub mailto: Mutex<Option<mailto::Mailto>>,
    /// Avvii con file da condividere arrivati finora: l'evento `share` parte
    /// quando smettono di arrivare.
    pub share_signal: AtomicU64,
    /// Cartella dove si scrivono gli allegati aperti con un altro programma.
    pub temp_dir: PathBuf,
}

/// `postamon.exe --mcp <cartella>`: il server MCP per Claude, senza finestra.
/// Restituisce il codice di uscita, o `None` se è un avvio normale.
pub fn run_mcp() -> Option<i32> {
    claude::bridge::from_args(std::env::args_os()).map(claude::bridge::run)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Prima dell'istanza unica: anche un avvio che passa il turno lascia i suoi file.
    if let Err(e) = share::queue_from_args(&share::spool_dir(), std::env::args().skip(1)) {
        eprintln!("file condivisi non messi in attesa: {e:#}");
    }
    tauri::Builder::default()
        // Un solo Postamon aperto: un secondo avvio porta in primo piano la
        // finestra che c'è già (due copie controllerebbero la posta due volte)
        // e le passa il link email con cui è stato lanciato, se c'è.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(link) = mailto::from_args(&args)
                && let Some(state) = app.try_state::<Arc<AppState>>()
            {
                *state.mailto.lock().unwrap_or_else(|p| p.into_inner()) = Some(link);
                let _ = app.emit("mailto", ());
            }
            if share::has_flag(&args)
                && let Some(state) = app.try_state::<Arc<AppState>>()
            {
                // Esplora risorse avvia Postamon una volta per file: si aspetta
                // che smetta, così i file scelti insieme vanno in un messaggio solo.
                let n = state.share_signal.fetch_add(1, Ordering::SeqCst) + 1;
                let (app, state) = (app.clone(), state.inner().clone());
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(700));
                    if state.share_signal.load(Ordering::SeqCst) == n {
                        let _ = app.emit("share", ());
                    }
                });
            }
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            // POSTAMON_DATA_DIR serve per le prove con un server di test,
            // senza toccare i dati veri.
            let dir = match std::env::var_os("POSTAMON_DATA_DIR") {
                Some(d) => PathBuf::from(d),
                None => app.path().app_data_dir()?,
            };
            std::fs::create_dir_all(&dir)?;
            if cfg!(debug_assertions) && std::env::var_os("POSTAMON_DATA_DIR").is_none() {
                accounts::import_installed(&dir);
            }
            let accounts = accounts::Accounts::load(dir.join("accounts.json"))?;
            let (signatures, fresh) = signatures::Signatures::load(dir.join("signatures.json"))?;
            if fresh && let Err(e) = signatures::first_run(&signatures, &accounts) {
                eprintln!("firme di Outlook e delle versioni precedenti non importate: {e:#}");
            }
            let state = Arc::new(AppState {
                accounts,
                signatures,
                rules: rules::Rules::load(dir.join("rules.json"))?,
                jev: jev::Jev::load(dir.join("jev.json"))?,
                store: store::Store::open(&dir.join("posta.sqlite"))?,
                imap: imap::Pool::default(),
                craft: craft::Craft::start(dir.join("craft"))?,
                interno: Arc::new(interno::Interno::load(dir.join("interno.json"))),
                updates: update::Updates::default(),
                addons: addons::Addons::start(dir.join("addons"))?,
                claude: claude::Claude::start(&dir)?,
                mailto: Mutex::new(mailto::from_args(std::env::args().skip(1))),
                share_signal: AtomicU64::new(0),
                temp_dir: std::env::temp_dir().join("Postamon"),
            });
            app.manage(state.clone());
            #[cfg(windows)]
            if let Some(window) = app.get_webview_window("main") {
                chrome::paint(&window);
            }
            // Solo la versione compilata per l'uso: una copia di sviluppo
            // prenderebbe il posto di quella installata.
            #[cfg(all(windows, not(debug_assertions)))]
            if let Err(e) = mailto::register(&app.package_info().name, "Posta e chat interna") {
                eprintln!("registrazione per i link email non riuscita: {e:#}");
            }
            #[cfg(all(windows, not(debug_assertions)))]
            if let Err(e) = share::register(&app.package_info().name) {
                eprintln!("voce «Condividi con» non aggiunta: {e:#}");
            }
            state.interno.start_all(app.handle());
            state.claude.serve(app.handle().clone(), state.clone());
            update::spawn(app.handle().clone(), state.clone());
            sync::spawn(app.handle().clone(), state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::accounts_list,
            commands::account_add,
            commands::account_remove,
            commands::account_set_signatures,
            commands::signatures_list,
            commands::signature_save,
            commands::signature_delete,
            commands::signature_clean,
            commands::signature_image,
            commands::signatures_outlook,
            commands::signatures_import_outlook,
            commands::folders_list,
            commands::unread_badge,
            commands::sync,
            commands::messages_list,
            commands::messages_load_older,
            commands::message_open,
            commands::message_set_seen,
            commands::message_set_flagged,
            commands::message_delete,
            commands::attachment_save,
            commands::attachments_save_all,
            commands::attachment_open,
            commands::sender_trust,
            commands::contacts_suggest,
            commands::address_book_list,
            commands::address_book_save,
            commands::address_book_company,
            commands::address_book_delete,
            commands::address_book_companies,
            commands::address_book_company_save,
            commands::address_book_import,
            commands::outlook_contacts,
            commands::rules_get,
            commands::rules_save,
            commands::rules_log,
            commands::sorting_report,
            commands::rule_apply_existing,
            commands::outlook_rules,
            jev::commands::jev_get,
            jev::commands::jev_save,
            jev::commands::jev_log,
            jev::commands::jev_log_clear,
            jev::commands::jev_try,
            jev::commands::jev_apply,
            jev::commands::jev_key_status,
            jev::commands::jev_key_save,
            jev::commands::jev_key_delete,
            jev::commands::jev_key_test,
            todos::todos_list,
            todos::todos_count,
            todos::todo_save,
            todos::todo_delete,
            todos::todo_from_message,
            todos::todo_locate,
            commands::folder_create,
            commands::files_info,
            commands::compose_from,
            commands::message_send,
            commands::draft_save,
            commands::draft_open,
            commands::craft_status,
            commands::craft_install,
            commands::attachment_preview,
            commands::preview_close,
            commands::attachment_open_native,
            commands::interno_status,
            commands::interno_login,
            commands::interno_logout,
            commands::interno_call,
            commands::interno_send,
            commands::interno_file_save,
            commands::interno_file_preview,
            commands::interno_file_open,
            commands::update_status,
            commands::update_install,
            commands::addons_installed,
            commands::addons_catalog,
            commands::addon_install,
            commands::addon_uninstall,
            commands::addon_set_enabled,
            commands::addon_dev_add,
            commands::addon_message,
            commands::addon_storage,
            commands::mailto_take,
            commands::mailto_parse,
            commands::mailto_settings,
            commands::share_take,
            commands::claude_status,
            commands::claude_set_enabled,
            commands::claude_set_model,
            commands::claude_login,
            commands::claude_link_desktop,
            commands::claude_link_code,
            commands::claude_context,
            commands::claude_requests,
            commands::claude_answer,
            commands::claude_chat_send,
            commands::claude_chat_stop,
            commands::claude_chat_reset,
        ])
        .run(tauri::generate_context!())
        .expect("avvio di Postamon non riuscito");
}

#[cfg(test)]
mod e2e;
