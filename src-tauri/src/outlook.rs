//! Rubrica e regole di Outlook classico, per importarle in Postamon.
//!
//! Outlook si legge via COM con `outlook.ps1` e `outlook-rules.ps1`
//! (PowerShell c'è su ogni Windows, niente dipendenze in più). Se Outlook non era aperto lo script lo avvia
//! senza finestre; alla fine va richiuso da qui con Restart Manager, perché
//! `Quit()` lascia vivo un Outlook avviato in background, e un Outlook nascosto
//! continuerebbe a scaricare posta e ad applicare le sue regole.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer, Serialize};

use crate::rules::{Actions, Condition, Field, Op, Rule};
use crate::store::Folder;

const SCRIPT: &str = include_str!("outlook.ps1");
/// Outlook può fermarsi su una domanda (profilo, password, permesso di
/// accedere ai contatti): si aspetta che l'utente risponda.
const TIMEOUT: Duration = Duration::from_secs(180);

/// Cartelle di contatti di Outlook, già pronte da importare.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlookBook {
    pub folders: Vec<OutlookFolder>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlookFolder {
    /// Casella di Outlook che contiene la cartella (di solito il suo indirizzo).
    pub store: String,
    pub name: String,
    /// Una persona per indirizzo email.
    pub people: Vec<OutlookPerson>,
    /// Contatti senza email: la rubrica di Postamon non li può tenere.
    pub without_email: usize,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlookPerson {
    pub name: String,
    pub address: String,
    pub company: String,
    pub phone: String,
    pub notes: String,
    /// Gruppo di Outlook da cui arriva, se non è anche un contatto.
    pub group: Option<String>,
}

// ---- risultato dello script ----

fn or_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Raw {
    #[serde(deserialize_with = "or_default")]
    folders: Vec<RawFolder>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawFolder {
    #[serde(deserialize_with = "or_default")]
    store: String,
    #[serde(deserialize_with = "or_default")]
    name: String,
    #[serde(deserialize_with = "or_default")]
    contacts: Vec<RawContact>,
    #[serde(deserialize_with = "or_default")]
    groups: Vec<RawGroup>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawContact {
    #[serde(deserialize_with = "or_default")]
    full_name: String,
    #[serde(deserialize_with = "or_default")]
    file_as: String,
    #[serde(deserialize_with = "or_default")]
    company: String,
    #[serde(deserialize_with = "or_default")]
    emails: Vec<RawEmail>,
    #[serde(deserialize_with = "or_default")]
    phones: Vec<String>,
    #[serde(deserialize_with = "or_default")]
    notes: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawEmail {
    #[serde(deserialize_with = "or_default")]
    address: String,
    #[serde(deserialize_with = "or_default")]
    display: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawGroup {
    #[serde(deserialize_with = "or_default")]
    name: String,
    #[serde(deserialize_with = "or_default")]
    members: Vec<RawMember>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawMember {
    #[serde(deserialize_with = "or_default")]
    name: String,
    #[serde(deserialize_with = "or_default")]
    address: String,
}

fn valid_address(address: &str) -> bool {
    address.contains('@') && !address.contains(char::is_whitespace)
}

/// Nome da mostrare: Outlook mette spesso l'indirizzo fra parentesi
/// ("Anna Ferrari (anna@x.it)"), o l'indirizzo stesso al posto del nome.
fn clean_name(name: &str, address: &str) -> String {
    let mut name = name.trim();
    if let Some(open) = name.rfind('(')
        && name.ends_with(')')
        && name[open + 1..name.len() - 1].trim().eq_ignore_ascii_case(address)
    {
        name = name[..open].trim_end();
    }
    if name.eq_ignore_ascii_case(address) { String::new() } else { name.to_string() }
}

fn convert(raw: Vec<RawFolder>) -> Vec<OutlookFolder> {
    raw.into_iter()
        .map(|f| {
            let mut people: Vec<OutlookPerson> = Vec::new();
            let mut seen = HashSet::new();
            let mut without_email = 0;
            for c in f.contacts {
                let mut phones: Vec<&str> = Vec::new();
                for p in c.phones.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
                    if !phones.contains(&p) {
                        phones.push(p);
                    }
                }
                let mut any = false;
                for e in &c.emails {
                    let address = e.address.trim().to_lowercase();
                    if !valid_address(&address) || !seen.insert(address.clone()) {
                        continue;
                    }
                    any = true;
                    let name = [&c.full_name, &c.file_as, &e.display]
                        .into_iter()
                        .map(|n| clean_name(n, &address))
                        .find(|n| !n.is_empty())
                        .unwrap_or_default();
                    people.push(OutlookPerson {
                        name,
                        address,
                        company: c.company.trim().to_string(),
                        phone: phones.join(" · "),
                        notes: c.notes.trim().to_string(),
                        group: None,
                    });
                }
                if !any && c.emails.is_empty() {
                    without_email += 1;
                }
            }
            // Chi è solo in un gruppo arriva con il nome che ha lì.
            for g in f.groups {
                for m in g.members {
                    let address = m.address.trim().to_lowercase();
                    if !valid_address(&address) || !seen.insert(address.clone()) {
                        continue;
                    }
                    people.push(OutlookPerson {
                        name: clean_name(&m.name, &address),
                        address,
                        company: String::new(),
                        phone: String::new(),
                        notes: String::new(),
                        group: Some(g.name.trim().to_string()),
                    });
                }
            }
            people.sort_by_cached_key(|p| {
                if p.name.is_empty() { p.address.clone() } else { p.name.to_lowercase() }
            });
            OutlookFolder { store: f.store.trim().to_string(), name: f.name.trim().to_string(), people, without_email }
        })
        .filter(|f| !f.people.is_empty() || f.without_email > 0)
        .collect()
}

/// Legge la rubrica di Outlook. `work` è una cartella temporanea di Postamon.
pub async fn read(work: &Path) -> Result<OutlookBook> {
    let text = run(work, SCRIPT, "outlook-rubrica", "la rubrica").await?;
    let raw: Raw = serde_json::from_str(&text).context("Risposta di Outlook non comprensibile")?;
    Ok(OutlookBook { folders: convert(raw.folders) })
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Outcome {
    close_pid: u32,
    #[serde(deserialize_with = "or_default")]
    error: String,
}

/// Esegue uno script su Outlook e restituisce il JSON che ha scritto. Se lo
/// script ha avviato Outlook, Outlook si richiude.
async fn run(work: &Path, source: &str, name: &str, what: &str) -> Result<String> {
    if !cfg!(windows) {
        bail!("Importare da Outlook si può solo su Windows");
    }
    std::fs::create_dir_all(work)?;
    let script = work.join(format!("{name}.ps1"));
    let out = work.join(format!("{name}.json"));
    let _ = std::fs::remove_file(&out);
    // Con il BOM PowerShell 5 legge lo script come UTF-8 (lettere accentate nei commenti).
    std::fs::write(&script, format!("\u{feff}{source}"))?;
    let mut cmd = tokio::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-Out")
        .arg(&out)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let run = cmd.output();
    let output = match tokio::time::timeout(TIMEOUT, run).await {
        Ok(output) => output.context("Avvio di PowerShell non riuscito")?,
        Err(_) => bail!(
            "Outlook non ha risposto entro 3 minuti. Se ha aperto una finestra (profilo, password, permesso di \
             accedere ai dati), rispondi e riprova"
        ),
    };
    let _ = std::fs::remove_file(&script);
    if output.status.code() == Some(3) {
        bail!("Su questo PC non c'è Outlook classico: il nuovo Outlook non permette di leggere {what}");
    }
    let text = std::fs::read_to_string(&out);
    let _ = std::fs::remove_file(&out);
    let Ok(text) = text else {
        let err = String::from_utf8_lossy(&output.stderr);
        bail!("Lettura di {what} di Outlook non riuscita: {}", err.trim());
    };
    let text = text.trim_start_matches('\u{feff}').to_string();
    let outcome: Outcome = serde_json::from_str(&text).context("Risposta di Outlook non comprensibile")?;
    if outcome.close_pid != 0 {
        let pid = outcome.close_pid;
        // In sottofondo: i dati servono subito, Outlook può chiudersi con calma.
        tokio::task::spawn_blocking(move || {
            if let Err(e) = close_gracefully(pid) {
                eprintln!("Outlook non richiuso: {e:#}");
            }
        });
    }
    if !outcome.error.is_empty() {
        bail!("Outlook ha dato un errore: {}", outcome.error);
    }
    Ok(text)
}

// ---- regole ----

const RULES_SCRIPT: &str = include_str!("outlook-rules.ps1");

/// Regole di Outlook, casella per casella, già tradotte in regole di Postamon.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlookRules {
    pub stores: Vec<OutlookRuleStore>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlookRuleStore {
    /// Casella di Outlook (di solito il suo indirizzo).
    pub store: String,
    pub rules: Vec<OutlookRule>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlookRule {
    /// La regola per Postamon, accesa o spenta come in Outlook.
    pub rule: Rule,
    /// Cartella che sul server non c'è ancora: va creata e messa come
    /// destinazione prima di salvare la regola.
    pub missing_folder: Option<String>,
    /// Parti della regola che restano fuori: si importa lo stesso.
    pub notes: Vec<String>,
    /// Perché non si può importare: senza una sua condizione la regola
    /// varrebbe per più messaggi di quelli di Outlook.
    pub blocked: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawRules {
    #[serde(deserialize_with = "or_default")]
    stores: Vec<RawRuleStore>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawRuleStore {
    #[serde(deserialize_with = "or_default")]
    store: String,
    #[serde(deserialize_with = "or_default")]
    rules: Vec<RawRule>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawRule {
    #[serde(deserialize_with = "or_default")]
    name: String,
    enabled: bool,
    order: i64,
    /// Regola dei messaggi inviati.
    send: bool,
    #[serde(deserialize_with = "or_default")]
    conditions: Vec<RawCondition>,
    #[serde(deserialize_with = "or_default")]
    exceptions: Vec<RawCondition>,
    #[serde(deserialize_with = "or_default")]
    actions: Vec<RawAction>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawCondition {
    #[serde(deserialize_with = "or_default")]
    kind: String,
    #[serde(deserialize_with = "or_default")]
    texts: Vec<String>,
    #[serde(deserialize_with = "or_default")]
    addresses: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawAction {
    #[serde(deserialize_with = "or_default")]
    kind: String,
    #[serde(deserialize_with = "or_default")]
    folder: String,
    #[serde(deserialize_with = "or_default")]
    addresses: Vec<String>,
}

/// Legge le regole di Outlook e le traduce per una casella di Postamon:
/// `folders` sono le sue cartelle, per ritrovare quelle delle regole.
pub async fn read_rules(work: &Path, folders: &[Folder]) -> Result<OutlookRules> {
    let text = run(work, RULES_SCRIPT, "outlook-regole", "le regole").await?;
    let raw: RawRules = serde_json::from_str(&text).context("Risposta di Outlook non comprensibile")?;
    Ok(convert_rules(raw.stores, folders))
}

fn convert_rules(stores: Vec<RawRuleStore>, folders: &[Folder]) -> OutlookRules {
    let stores = stores
        .into_iter()
        .map(|s| {
            let own = s.store.trim().to_lowercase();
            let own = if valid_address(&own) { own } else { String::new() };
            let mut rules = s.rules;
            rules.sort_by_key(|r| r.order);
            OutlookRuleStore {
                store: s.store.trim().to_string(),
                rules: rules.iter().map(|r| import_rule(r, &own, folders)).collect(),
            }
        })
        .filter(|s| !s.rules.is_empty())
        .collect();
    OutlookRules { stores }
}

fn import_rule(r: &RawRule, own: &str, folders: &[Folder]) -> OutlookRule {
    let name = if r.name.trim().is_empty() { "Regola di Outlook".to_string() } else { r.name.trim().to_string() };
    let mut out = OutlookRule {
        rule: Rule {
            id: String::new(),
            name,
            enabled: r.enabled,
            match_all: true,
            conditions: Vec::new(),
            actions: Actions::default(),
        },
        missing_folder: None,
        notes: Vec::new(),
        blocked: None,
    };
    if r.send {
        out.blocked = Some("È una regola dei messaggi inviati".into());
        return out;
    }
    for (c, except) in r.conditions.iter().map(|c| (c, false)).chain(r.exceptions.iter().map(|c| (c, true))) {
        match condition(c, except, own) {
            Ok(Some(cond)) => {
                if matches!(cond.field, Field::InContacts | Field::NotInContacts) {
                    out.notes.push("«Mittente nella rubrica» guarda la rubrica di Postamon".into());
                }
                out.rule.conditions.push(cond);
            }
            Ok(None) => {}
            Err(why) => {
                out.blocked.get_or_insert(why);
            }
        }
    }
    let a = &mut out.rule.actions;
    let mut forward: Vec<String> = Vec::new();
    for x in &r.actions {
        match x.kind.as_str() {
            "MoveToFolder" => match resolve_folder(&x.folder, folders) {
                Target::Inbox => {}
                Target::Trash => a.delete = true,
                Target::Folder(name) => a.move_to = Some(name),
                Target::Missing { name, local } => {
                    if local {
                        out.notes.push(format!(
                            "In Outlook «{name}» stava solo su quel PC: in Postamon diventa una cartella sul server"
                        ));
                    }
                    out.missing_folder = Some(name);
                }
            },
            "CopyToFolder" => out.notes.push("La copia in un'altra cartella non c'è in Postamon".into()),
            "Delete" => a.delete = true,
            "DeletePermanently" => {
                a.delete = true;
                out.notes.push("Va nel cestino invece di essere eliminato per sempre".into());
            }
            "Forward" | "ForwardAsAttachment" | "Redirect" => {
                if x.kind != "Forward" {
                    out.notes.push("Inoltrato come un messaggio normale".into());
                }
                for addr in &x.addresses {
                    let addr = addr.trim().to_lowercase();
                    if valid_address(&addr) && !forward.contains(&addr) {
                        forward.push(addr);
                    }
                }
            }
            "Stop" => a.stop = true,
            "MarkAsTask" => {
                a.flag = true;
                out.notes.push("Contrassegnato invece di diventare un'attività".into());
            }
            "DesktopAlert" | "NewItemAlert" | "PlaySound" => {
                out.notes.push("Avvisi e suoni restano quelli di Postamon".into());
            }
            "AssignToCategory" | "ClearCategories" => out.notes.push("Le categorie non ci sono in Postamon".into()),
            "NotifyRead" | "NotifyDelivery" => out.notes.push("Le conferme di lettura e consegna non ci sono in Postamon".into()),
            other => out.notes.push(format!("L'azione «{other}» non c'è in Postamon")),
        }
    }
    if !own.is_empty() && forward.iter().any(|f| f == own) {
        out.blocked.get_or_insert("Inoltra a questa stessa casella".into());
    }
    a.forward_to = forward.join(", ");
    if a.delete {
        a.move_to = None;
        out.missing_folder = None;
    }
    let does_something = a.move_to.is_some()
        || out.missing_folder.is_some()
        || a.delete
        || !a.forward_to.is_empty()
        || a.flag
        || a.mark_read
        || a.stop;
    if !does_something {
        out.blocked.get_or_insert("Non fa niente che Postamon sappia fare".into());
    }
    out.notes.dedup();
    out
}

/// Condizione di Outlook in Postamon (`except`: eccezione, cioè "tranne se").
/// `Ok(None)`: non serve in Postamon; `Err`: Postamon non la sa controllare.
fn condition(c: &RawCondition, except: bool, own: &str) -> std::result::Result<Option<Condition>, String> {
    let clean = |list: &[String]| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for v in list.iter().map(|v| v.trim()).filter(|v| !v.is_empty()) {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(v)) {
                out.push(v.to_string());
            }
        }
        out
    };
    let texts = clean(&c.texts);
    let addresses: Vec<String> = clean(&c.addresses).into_iter().map(|a| a.to_lowercase()).collect();
    let own_list = || if own.is_empty() { Vec::new() } else { vec![own.to_string()] };
    let (field, op, values) = match c.kind.as_str() {
        "From" => (Field::From, Op::Is, if addresses.is_empty() { texts } else { addresses }),
        "SenderAddress" => (Field::From, Op::Contains, texts),
        "Subject" => (Field::Subject, Op::Contains, texts),
        "Body" => (Field::Body, Op::Contains, texts),
        "BodyOrSubject" => (Field::SubjectOrBody, Op::Contains, texts),
        "SentTo" => (Field::To, Op::Is, addresses),
        "RecipientAddress" => (Field::To, Op::Contains, texts),
        "ToMe" | "ToOrCc" if !own.is_empty() => (Field::To, Op::Is, own_list()),
        "HasAttachment" if !except => (Field::HasAttachments, Op::Contains, Vec::new()),
        "SenderInAddressList" => {
            (if except { Field::NotInContacts } else { Field::InContacts }, Op::Contains, Vec::new())
        }
        // Le regole di Postamon sono già della casella e di questo PC.
        "Account" | "OnLocalMachine" | "OnOtherMachine" => return Ok(None),
        other => {
            let label = match other {
                "CC" => "«il mio nome è in Cc»",
                "OnlyToMe" => "«inviato solo a me»",
                "NotTo" => "«il mio nome non è in A»",
                "ToMe" | "ToOrCc" => "«il mio nome è fra i destinatari»",
                "MessageHeader" => "«parole nelle intestazioni»",
                "Importance" => "«con priorità»",
                "Sensitivity" => "«con riservatezza»",
                "Category" | "AnyCategory" => "«con una categoria»",
                "FormName" => "«con un modulo»",
                "FromRssFeed" | "FromAnyRSSFeed" => "«da un feed RSS»",
                "MeetingInviteOrUpdate" => "«convocazione di riunione»",
                "HasAttachment" => "«tranne se ha allegati»",
                _ => other,
            };
            return Err(format!("Postamon non ha la condizione {label}"));
        }
    };
    if field.has_values() && values.is_empty() {
        return Err("Una condizione di Outlook è vuota".into());
    }
    let op = match (except, op) {
        (false, op) => op,
        (true, Op::Contains | Op::Is) => Op::NotContains,
        (true, Op::NotContains) => Op::Contains,
    };
    Ok(Some(Condition { field, op, values }))
}

enum Target {
    Inbox,
    Trash,
    Folder(String),
    /// Cartella che sul server non c'è; `local`: in Outlook stava solo su quel PC.
    Missing { name: String, local: bool },
}

/// Cartella di Outlook ("\\info@x.it\Posta in arrivo\Preventivi") fra quelle
/// della casella in Postamon, per nome.
fn resolve_folder(path: &str, folders: &[Folder]) -> Target {
    const LOCAL: [&str; 2] = [" (solo questo computer)", " (this computer only)"];
    let mut local = false;
    let segments: Vec<String> = path
        .trim_start_matches('\\')
        .split('\\')
        .skip(1)
        .map(|s| {
            let s = s.trim();
            match LOCAL.iter().find_map(|suffix| s.strip_suffix(suffix)) {
                Some(rest) => {
                    local = true;
                    rest.trim().to_string()
                }
                None => s.to_string(),
            }
        })
        .filter(|s| !s.is_empty())
        .collect();
    let Some(leaf) = segments.last() else {
        return Target::Inbox;
    };
    let lower = leaf.to_lowercase();
    if segments.len() == 1 {
        let role = match lower.as_str() {
            "posta in arrivo" | "inbox" => return Target::Inbox,
            "posta eliminata" | "elementi eliminati" | "deleted items" | "cestino" | "trash" => return Target::Trash,
            "posta indesiderata" | "junk email" | "junk e-mail" | "spam" => Some("junk"),
            "archivio" | "archive" => Some("archive"),
            "posta inviata" | "elementi inviati" | "sent items" => Some("sent"),
            "bozze" | "drafts" => Some("drafts"),
            _ => None,
        };
        if let Some(f) = role.and_then(|role| folders.iter().find(|f| f.role.as_deref() == Some(role))) {
            return Target::Folder(f.name.clone());
        }
    }
    let leaf_of = |name: &str| crate::imap::decode_utf7(name.rsplit(['.', '/']).next().unwrap_or(name)).to_lowercase();
    match folders
        .iter()
        .filter(|f| f.selectable && f.role.as_deref() != Some("inbox"))
        .find(|f| f.display.to_lowercase() == lower || leaf_of(&f.name) == lower)
    {
        Some(f) => Target::Folder(f.name.clone()),
        None => Target::Missing { name: leaf.clone(), local },
    }
}

/// Chiude un programma come fa Windows prima di un aggiornamento: gli chiede
/// di salvare e uscire, senza mai terminarlo a forza.
#[cfg(windows)]
fn close_gracefully(pid: u32) -> Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, FILETIME};
    use windows_sys::Win32::System::RestartManager::{
        CCH_RM_SESSION_KEY, RM_UNIQUE_PROCESS, RmEndSession, RmRegisterResources, RmShutdown, RmStartSession,
    };
    use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: handle aperto e chiuso qui; i puntatori sono a variabili locali.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Ok(()); // già uscito
        }
        let ok = GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user);
        CloseHandle(process);
        if ok == 0 {
            bail!("ora di avvio del processo {pid} non leggibile");
        }
    }
    let app = RM_UNIQUE_PROCESS { dwProcessId: pid, ProcessStartTime: created };
    let mut session = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: buffer della chiave lungo quanto chiede l'API; un solo processo registrato.
    unsafe {
        let r = RmStartSession(&mut session, 0, key.as_mut_ptr());
        if r != ERROR_SUCCESS {
            bail!("Restart Manager non disponibile ({r})");
        }
        let mut r = RmRegisterResources(session, 0, std::ptr::null(), 1, &app, 0, std::ptr::null());
        if r == ERROR_SUCCESS {
            // 0 = solo chiusura ordinata: se il programma rifiuta, resta aperto.
            r = RmShutdown(session, 0, None);
        }
        RmEndSession(session);
        if r != ERROR_SUCCESS {
            bail!("chiusura rifiutata ({r})");
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn close_gracefully(_pid: u32) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"folders":[{"store":"marco@ds.it","name":"Contatti (solo questo computer)","contacts":[
        {"fullName":"Anna Ferrari","fileAs":"Ferrari, Anna","company":"Arredamenti Ferrari",
         "emails":[{"address":"Anna.Ferrari@AF.it","display":"Anna Ferrari (anna.ferrari@af.it)"},
                   {"address":"anna@gmail.com","display":"anna@gmail.com"}],
         "phones":["339 555 7710","0331 555 200","339 555 7710"],"notes":" Preferisce il mattino \r\n"},
        {"fullName":"","fileAs":"","company":"","emails":[{"address":"ordini@tr.it","display":"Ufficio ordini (ordini@tr.it)"}],
         "phones":[],"notes":""},
        {"fullName":"Mario Bianchi","fileAs":"","company":"","emails":[],"phones":["02 1234"],"notes":""},
        {"fullName":"Doppio","fileAs":"","company":"","emails":[{"address":"anna@gmail.com","display":""}],"phones":null,"notes":null}],
      "groups":[{"name":"Fornitori","members":[{"name":"ordini@tr.it","address":"ordini@tr.it"},
                                                {"name":"Luca Verdi","address":"luca@verdi.it"},
                                                {"name":"Interno","address":"/o=ExchangeLabs/cn=x"}]}]},
      {"store":"info@ds.it","name":"Contatti","contacts":[],"groups":[]}],
      "closePid":0,"error":""}"#;

    #[test]
    fn outlook_contacts_become_people() {
        let raw: Raw = serde_json::from_str(SAMPLE).unwrap();
        let folders = convert(raw.folders);
        assert_eq!(folders.len(), 1, "le cartelle vuote non compaiono");
        let f = &folders[0];
        assert_eq!(f.without_email, 1);
        let rows: Vec<_> = f.people.iter().map(|p| (p.name.as_str(), p.address.as_str())).collect();
        assert_eq!(
            rows,
            [
                ("Anna Ferrari", "anna.ferrari@af.it"),
                ("Anna Ferrari", "anna@gmail.com"),
                ("Luca Verdi", "luca@verdi.it"),
                ("Ufficio ordini", "ordini@tr.it"),
            ]
        );
        let anna = &f.people[0];
        assert_eq!(anna.company, "Arredamenti Ferrari");
        assert_eq!(anna.phone, "339 555 7710 · 0331 555 200");
        assert_eq!(anna.notes, "Preferisce il mattino");
        assert_eq!(anna.group, None);
        assert_eq!(f.people[2].group.as_deref(), Some("Fornitori"));
        assert_eq!(f.people[3].group, None, "chi è anche un contatto non arriva dal gruppo");
    }

    fn folder(name: &str, display: &str, role: Option<&str>) -> Folder {
        Folder {
            name: name.into(),
            display: display.into(),
            role: role.map(str::to_string),
            depth: 0,
            selectable: true,
            unseen: 0,
            total: 0,
        }
    }

    // Come le regole vere di questo PC (29/10), con nomi e indirizzi inventati.
    const RULES: &str = r#"{"stores":[{"store":"info@ds.it","rules":[
        {"name":"Inoltro bonifici","enabled":true,"order":1,"send":false,
         "conditions":[{"kind":"Subject","texts":["Saldo","acconto","fattura","bonifico"],"addresses":[]}],
         "exceptions":[],"actions":[{"kind":"Forward","folder":"","addresses":["Consegne@DS.it"]}]},
        {"name":"Vele","enabled":true,"order":3,"send":false,
         "conditions":[{"kind":"From","texts":[],"addresses":["info@vele.it"]}],"exceptions":[],
         "actions":[{"kind":"MoveToFolder","folder":"\\\\info@ds.it\\Vele (solo questo computer)","addresses":[]},
                    {"kind":"Stop","folder":"","addresses":[]}]},
        {"name":"Preventivi","enabled":false,"order":2,"send":false,
         "conditions":[{"kind":"SentTo","texts":[],"addresses":["info@ds.it"]},{"kind":"Subject","texts":["PREVENTIVO"],"addresses":[]}],
         "exceptions":[{"kind":"SenderAddress","texts":["@spam.it"],"addresses":[]}],
         "actions":[{"kind":"MoveToFolder","folder":"\\\\info@ds.it\\Posta in arrivo\\Preventivi","addresses":[]},
                    {"kind":"PlaySound","folder":"","addresses":[]}]},
        {"name":"Importanti","enabled":true,"order":4,"send":false,
         "conditions":[{"kind":"Importance","texts":[],"addresses":[]}],"exceptions":[],
         "actions":[{"kind":"MoveToFolder","folder":"\\\\info@ds.it\\Posta eliminata","addresses":[]}]},
        {"name":"Solo suono","enabled":true,"order":5,"send":false,
         "conditions":[{"kind":"From","texts":[],"addresses":["a@b.it"]}],"exceptions":[],
         "actions":[{"kind":"PlaySound","folder":"","addresses":[]}]},
        {"name":"Inviati","enabled":true,"order":6,"send":true,"conditions":[],"exceptions":[],"actions":[]}
      ]},{"store":"Archivio","rules":null}],"closePid":0,"error":""}"#;

    #[test]
    fn outlook_rules_become_postamon_rules() {
        let raw: RawRules = serde_json::from_str(RULES).unwrap();
        let folders = [folder("INBOX", "Posta in arrivo", Some("inbox")), folder("INBOX.Preventivi", "Preventivi", None)];
        let out = convert_rules(raw.stores, &folders);
        assert_eq!(out.stores.len(), 1, "le caselle senza regole non compaiono");
        let rules = &out.stores[0].rules;
        let names: Vec<&str> = rules.iter().map(|r| r.rule.name.as_str()).collect();
        assert_eq!(names, ["Inoltro bonifici", "Preventivi", "Vele", "Importanti", "Solo suono", "Inviati"], "in ordine di esecuzione");

        let bonifici = &rules[0];
        assert!(bonifici.blocked.is_none());
        assert_eq!(bonifici.rule.conditions[0].values, ["Saldo", "acconto", "fattura", "bonifico"]);
        assert_eq!(bonifici.rule.actions.forward_to, "consegne@ds.it");

        let preventivi = &rules[1];
        assert!(!preventivi.rule.enabled);
        assert_eq!(preventivi.rule.actions.move_to.as_deref(), Some("INBOX.Preventivi"));
        assert_eq!(preventivi.rule.conditions.len(), 3);
        assert_eq!(preventivi.rule.conditions[0], Condition { field: Field::To, op: Op::Is, values: vec!["info@ds.it".into()] });
        assert_eq!(preventivi.rule.conditions[2].op, Op::NotContains, "l'eccezione diventa «non contiene»");
        assert_eq!(preventivi.notes, ["Avvisi e suoni restano quelli di Postamon"]);

        let vele = &rules[2];
        assert_eq!(vele.missing_folder.as_deref(), Some("Vele"));
        assert!(vele.rule.actions.stop && vele.rule.actions.move_to.is_none());
        assert!(vele.notes[0].contains("solo su quel PC"));

        assert!(rules[3].blocked.as_deref().unwrap().contains("priorità"));
        assert!(rules[3].rule.actions.delete, "Posta eliminata = cestino");
        assert_eq!(rules[4].blocked.as_deref(), Some("Non fa niente che Postamon sappia fare"));
        assert_eq!(rules[5].blocked.as_deref(), Some("È una regola dei messaggi inviati"));
    }

    #[test]
    fn names_without_addresses() {
        assert_eq!(clean_name("Anna (Anna@X.it)", "anna@x.it"), "Anna");
        assert_eq!(clean_name("Anna (ufficio)", "anna@x.it"), "Anna (ufficio)");
        assert_eq!(clean_name("ANNA@X.IT", "anna@x.it"), "");
        assert_eq!(clean_name(" Anna Ferrari ", "anna@x.it"), "Anna Ferrari");
    }
}
