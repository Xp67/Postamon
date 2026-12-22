//! Regole della posta in arrivo e risposte automatiche.
//!
//! - Regole: a un messaggio che arriva e corrisponde alle condizioni si
//!   applicano le azioni: spostarlo in una cartella (o nel cestino),
//!   inoltrarlo, segnarlo come letto o contrassegnarlo.
//! - Risposte automatiche, secondo la situazione: un periodo (ferie,
//!   chiusura), fuori dall'orario di lavoro della settimana, oppure finché
//!   sono accese (assenza).
//!
//! Il server di posta (Aruba) non offre ManageSieve: le regole le applica
//! Postamon, ai messaggi che arrivano in Posta in arrivo mentre è aperto. Ogni
//! casella ha le sue, in `rules.json`.
//!
//! Ogni messaggio passa dalle regole una volta sola. L'archivio tiene il segno
//! dell'ultimo messaggio guardato (`rule_marks`): la posta che c'era già quando
//! una casella si apre la prima volta non si tocca. Sul server il messaggio
//! trattato prende la parola chiave `$Postamon`, così un altro Postamon con le
//! stesse regole (un altro PC, il telefono) non lo inoltra e non risponde una
//! seconda volta.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{Datelike, Local, NaiveDateTime, TimeZone, Timelike};
use mail_parser::MimeHeaders;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::AppState;
use crate::accounts::Account;
use crate::commands::{self, MsgRef, Outgoing};
use crate::store::{Flag, Folder, JevLog, RuleLog};
use crate::{imap, jev, render, smtp, sync, todos};

const INBOX: &str = "INBOX";
/// Parola chiave IMAP dei messaggi già passati dalle regole di un Postamon.
pub const KEYWORD: &str = "$Postamon";
/// Messaggi guardati per volta: dopo una lunga assenza si recupera a pezzi.
const BATCH: u32 = 200;
const DAYS: [&str; 7] = ["lunedì", "martedì", "mercoledì", "giovedì", "venerdì", "sabato", "domenica"];

// ---- regole e risposte di una casella ----

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MailRules {
    /// In ordine: una regola con `stop` ferma quelle che seguono.
    pub rules: Vec<Rule>,
    pub replies: Vec<AutoReply>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Tutte le condizioni (true) o almeno una. Senza condizioni la regola vale
    /// per ogni messaggio.
    #[serde(default = "yes")]
    pub match_all: bool,
    #[serde(default)]
    pub conditions: Vec<Condition>,
    #[serde(default)]
    pub actions: Actions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Field {
    /// Mittente: nome o indirizzo.
    From,
    /// Destinatari, in A o in Cc.
    To,
    Subject,
    Body,
    SubjectOrBody,
    HasAttachments,
    InContacts,
    NotInContacts,
}

impl Field {
    /// Le condizioni su questi campi hanno parole da cercare.
    pub fn has_values(self) -> bool {
        !matches!(self, Field::HasAttachments | Field::InContacts | Field::NotInContacts)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Op {
    #[default]
    Contains,
    NotContains,
    /// Indirizzo o nome uguale (mittente, destinatari), oggetto uguale.
    Is,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Condition {
    pub field: Field,
    #[serde(default)]
    pub op: Op,
    /// Basta una delle parole; con "non contiene", nessuna deve esserci.
    #[serde(default)]
    pub values: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Actions {
    /// Cartella (nome sul server) in cui spostarlo.
    pub move_to: Option<String>,
    /// Nel cestino.
    pub delete: bool,
    /// Indirizzi a cui inoltrarlo, separati da virgole.
    pub forward_to: String,
    pub mark_read: bool,
    pub flag: bool,
    /// Le regole che seguono non si guardano più.
    pub stop: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoReply {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    pub when: When,
    pub text: String,
    /// Sotto il testo, la firma delle risposte della casella.
    #[serde(default = "yes")]
    pub signature: bool,
    /// Allo stesso mittente al massimo una risposta ogni tanti giorni.
    #[serde(default = "one")]
    pub every_days: u32,
    /// Solo a chi è in rubrica.
    #[serde(default)]
    pub only_contacts: bool,
}

fn one() -> u32 {
    1
}

/// Quando vale una risposta automatica. Date e ore sono quelle di questo PC.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum When {
    /// Finché è accesa.
    Always,
    /// Dal…al, come "2026-08-08T00:00".
    Period { from: String, to: String },
    /// Fuori dall'orario di lavoro: per ogni giorno, da lunedì a domenica, le
    /// fasce in cui si lavora ("09:00"–"13:00"). Un giorno senza fasce è chiuso.
    OutsideHours { week: Vec<Vec<Span>> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub from: String,
    pub to: String,
}

// ---- archivio delle regole ----

pub struct Rules {
    path: PathBuf,
    map: Mutex<BTreeMap<String, MailRules>>,
    /// Una passata alla volta: il controllo periodico e una sincronizzazione
    /// chiesta dall'interfaccia possono arrivare insieme. La prende anche Jev
    /// quando applica una prova.
    pub(crate) turn: tokio::sync::Mutex<()>,
}

impl Rules {
    pub fn load(path: PathBuf) -> Result<Self> {
        let map = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("lettura di rules.json")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(e).context("lettura di rules.json"),
        };
        Ok(Self { path, map: Mutex::new(map), turn: tokio::sync::Mutex::new(()) })
    }

    pub fn get(&self, account: &str) -> MailRules {
        self.lock().get(account).cloned().unwrap_or_default()
    }

    pub fn set(&self, account: &str, rules: MailRules) -> Result<()> {
        let mut map = self.lock();
        if rules == MailRules::default() {
            map.remove(account);
        } else {
            map.insert(account.to_string(), rules);
        }
        write(&self.path, &map)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, MailRules>> {
        self.map.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn write(path: &Path, map: &BTreeMap<String, MailRules>) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(map)?).context("salvataggio delle regole")?;
    std::fs::rename(&tmp, path).context("salvataggio delle regole")?;
    Ok(())
}

fn new_id() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("generatore casuale del sistema");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Controlla regole e risposte prima di salvarle e le ripulisce (spazi,
/// parole vuote, id mancanti). Gli errori dicono quale sistemare.
pub fn normalize(mut cfg: MailRules, folders: &[Folder], own: &str) -> Result<MailRules> {
    for r in &mut cfg.rules {
        if r.id.is_empty() {
            r.id = new_id();
        }
        r.name = r.name.trim().to_string();
        if r.name.is_empty() {
            bail!("Dai un nome a ogni regola");
        }
        let name = r.name.clone();
        for c in &mut r.conditions {
            if c.field.has_values() {
                c.values = c.values.iter().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect();
                if c.values.is_empty() {
                    bail!("«{name}»: in una condizione manca il testo da cercare");
                }
            } else {
                c.values.clear();
                c.op = Op::Contains;
            }
        }
        let a = &mut r.actions;
        a.forward_to = a.forward_to.trim().trim_end_matches([',', ';']).trim().to_string();
        if !a.forward_to.is_empty() {
            let list = smtp::parse_recipients(&a.forward_to).map_err(|e| anyhow!("«{name}»: {e}"))?;
            if list.iter().any(|m| m.email.to_string().eq_ignore_ascii_case(own)) {
                bail!("«{name}»: inoltrare a questa stessa casella farebbe girare i messaggi in tondo");
            }
        }
        if a.delete || a.move_to.as_deref() == Some(INBOX) {
            a.move_to = None;
        }
        if let Some(dest) = &a.move_to
            && !folders.iter().any(|f| &f.name == dest && f.selectable)
        {
            bail!("«{name}»: la cartella scelta non c'è più sul server, scegline un'altra");
        }
        if a.move_to.is_none() && !a.delete && a.forward_to.is_empty() && !a.mark_read && !a.flag && !a.stop {
            bail!("«{name}»: scegli che cosa fare con i messaggi");
        }
    }
    for r in &mut cfg.replies {
        if r.id.is_empty() {
            r.id = new_id();
        }
        r.name = r.name.trim().to_string();
        if r.name.is_empty() {
            r.name = "Risposta automatica".into();
        }
        let name = r.name.clone();
        r.text = r.text.replace("\r\n", "\n").trim().to_string();
        if r.text.is_empty() {
            bail!("«{name}»: scrivi il testo della risposta");
        }
        r.every_days = r.every_days.clamp(1, 365);
        match &mut r.when {
            When::Always => {}
            When::Period { from, to } => match (parse_local(from), parse_local(to)) {
                (Some(a), Some(b)) if a < b => {}
                (Some(_), Some(_)) => bail!("«{name}»: il periodo finisce prima di cominciare"),
                _ => bail!("«{name}»: scegli quando comincia e quando finisce il periodo"),
            },
            When::OutsideHours { week } => {
                week.resize(7, Vec::new());
                for (day, spans) in DAYS.iter().zip(week.iter_mut()) {
                    for s in spans.iter() {
                        match (minutes(&s.from), minutes(&s.to)) {
                            (Some(a), Some(b)) if a < b => {}
                            (Some(_), Some(_)) => bail!("«{name}»: {day}, l'orario finisce prima di cominciare"),
                            _ => bail!("«{name}»: {day}, orario non valido"),
                        }
                    }
                    spans.sort_by_key(|s| minutes(&s.from));
                }
                if week.iter().all(Vec::is_empty) {
                    bail!("«{name}»: segna almeno un giorno di lavoro, altrimenti la risposta parte sempre");
                }
            }
        }
    }
    Ok(cfg)
}

// ---- il messaggio arrivato ----

/// Quello che le regole guardano di un messaggio.
#[derive(Clone, Debug, Default)]
pub struct Incoming {
    /// (nome, indirizzo)
    pub from: (String, String),
    pub reply_to: Option<String>,
    /// A e Cc.
    pub recipients: Vec<(String, String)>,
    pub subject: String,
    pub text: String,
    pub has_attachments: bool,
    pub message_id: Option<String>,
    pub references: Vec<String>,
    pub date: i64,
    /// Mandato da un programma (avviso, newsletter, risposta automatica,
    /// errore di consegna): non gli si risponde.
    pub automated: bool,
    /// Caselle che l'hanno già inoltrato con una regola di Postamon, in ordine.
    pub forwarded_by: Vec<String>,
}

/// Oltre questi passaggi un inoltro si ferma comunque.
const MAX_FORWARDS: usize = 5;

pub fn incoming(raw: &[u8]) -> Result<Incoming> {
    let o = render::original(raw)?;
    let msg = render::parse(raw)?;
    let (_, has_attachments) = render::digest(raw);
    let forwarded_by: Vec<String> = msg
        .header_as("X-Postamon-Forwarded", mail_parser::HeaderForm::Raw)
        .into_iter()
        .filter_map(|v| v.as_text().map(str::to_string))
        .flat_map(|t| t.split(',').map(|a| a.trim().to_lowercase()).collect::<Vec<_>>())
        .filter(|a| !a.is_empty())
        .collect();
    Ok(Incoming {
        // Anche un inoltro di una regola l'ha mandato un programma.
        automated: automated(&msg, &o.from.1) || !forwarded_by.is_empty(),
        reply_to: o.reply_to.first().map(|p| p.1.clone()),
        recipients: o.to.into_iter().chain(o.cc).collect(),
        from: o.from,
        subject: o.subject,
        text: o.text,
        has_attachments,
        message_id: o.message_id,
        references: o.references,
        date: msg.date().map(|d| d.to_timestamp()).unwrap_or(0),
        forwarded_by,
    })
}

/// Messaggi a cui non si risponde mai in automatico (RFC 3834 e usanze dei
/// server: liste, newsletter, risposte automatiche, errori di consegna).
fn automated(msg: &mail_parser::Message<'_>, from: &str) -> bool {
    let header = |name: &str| msg.header_raw(name).map(|v| v.trim().to_ascii_lowercase());
    if header("Auto-Submitted").is_some_and(|v| !(v == "no" || v.starts_with("no;") || v.starts_with("no "))) {
        return true;
    }
    if header("Precedence").is_some_and(|v| matches!(v.as_str(), "bulk" | "list" | "junk" | "auto_reply")) {
        return true;
    }
    if header("X-Auto-Response-Suppress").is_some_and(|v| ["all", "oof", "autoreply"].iter().any(|k| v.contains(k))) {
        return true;
    }
    if ["List-Id", "List-Unsubscribe", "List-Post", "X-Autoreply", "X-Autorespond"]
        .iter()
        .any(|name| msg.header_raw(*name).is_some())
    {
        return true;
    }
    if header("Return-Path").is_some_and(|v| v == "<>") {
        return true;
    }
    let report = msg.content_type().is_some_and(|ct| {
        ct.ctype().eq_ignore_ascii_case("multipart") && ct.subtype().is_some_and(|s| s.eq_ignore_ascii_case("report"))
    });
    report || robot_address(from)
}

fn robot_address(address: &str) -> bool {
    let local: String = address
        .split('@')
        .next()
        .unwrap_or("")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    ["noreply", "donotreply", "mailerdaemon", "postmaster", "bounce", "notification", "newsletter"]
        .iter()
        .any(|k| local.contains(k))
}

// ---- condizioni ----

fn person_text((name, addr): &(String, String)) -> String {
    format!("{name} <{addr}>").to_lowercase()
}

fn person_keys((name, addr): &(String, String)) -> Vec<String> {
    let mut keys = vec![addr.to_lowercase()];
    if !name.trim().is_empty() {
        keys.push(name.trim().to_lowercase());
    }
    keys
}

fn test(c: &Condition, m: &Incoming, in_contacts: bool) -> bool {
    let texts: Vec<String> = match c.field {
        Field::HasAttachments => return m.has_attachments,
        Field::InContacts => return in_contacts,
        Field::NotInContacts => return !in_contacts,
        Field::From => vec![person_text(&m.from)],
        Field::To => m.recipients.iter().map(person_text).collect(),
        Field::Subject => vec![m.subject.to_lowercase()],
        Field::Body => vec![m.text.to_lowercase()],
        Field::SubjectOrBody => vec![m.subject.to_lowercase(), m.text.to_lowercase()],
    };
    let values: Vec<String> = c.values.iter().map(|v| v.trim().to_lowercase()).filter(|v| !v.is_empty()).collect();
    if values.is_empty() {
        return false;
    }
    let found = || values.iter().any(|v| texts.iter().any(|t| t.contains(v.as_str())));
    match c.op {
        Op::Contains => found(),
        Op::NotContains => !found(),
        Op::Is => {
            let exact: Vec<String> = match c.field {
                Field::From => person_keys(&m.from),
                Field::To => m.recipients.iter().flat_map(person_keys).collect(),
                _ => texts.iter().map(|t| t.trim().to_string()).collect(),
            };
            values.iter().any(|v| exact.contains(v))
        }
    }
}

pub fn matches(r: &Rule, m: &Incoming, in_contacts: bool) -> bool {
    if r.conditions.is_empty() {
        return true;
    }
    let mut results = r.conditions.iter().map(|c| test(c, m, in_contacts));
    if r.match_all { results.all(|ok| ok) } else { results.any(|ok| ok) }
}

/// Cosa fare con un messaggio, messe insieme tutte le regole che valgono.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// Nomi delle regole che valgono, in ordine.
    pub rules: Vec<String>,
    /// La prima destinazione vince: un messaggio non sta in due cartelle.
    pub move_to: Option<String>,
    pub delete: bool,
    pub forward_to: Vec<String>,
    pub mark_read: bool,
    pub flag: bool,
}

pub fn plan(rules: &[Rule], m: &Incoming, in_contacts: bool) -> Plan {
    let mut p = Plan::default();
    for r in rules.iter().filter(|r| r.enabled) {
        if !matches(r, m, in_contacts) {
            continue;
        }
        p.rules.push(r.name.clone());
        let a = &r.actions;
        if p.move_to.is_none() && !p.delete {
            if a.delete {
                p.delete = true;
            } else {
                p.move_to = a.move_to.clone();
            }
        }
        for mbox in smtp::parse_recipients(&a.forward_to).unwrap_or_default() {
            let email = mbox.email.to_string();
            if !p.forward_to.iter().any(|f| address_of(f).eq_ignore_ascii_case(&email)) {
                p.forward_to.push(mbox.to_string());
            }
        }
        p.mark_read |= a.mark_read;
        p.flag |= a.flag;
        if a.stop {
            break;
        }
    }
    p
}

fn address_of(mailbox: &str) -> String {
    smtp::parse_recipients(mailbox)
        .ok()
        .and_then(|l| l.into_iter().next())
        .map(|m| m.email.to_string())
        .unwrap_or_else(|| mailbox.to_string())
}

// ---- situazioni delle risposte automatiche ----

fn parse_local(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S"))
        .ok()
}

/// "09:30" → 570 minuti dalla mezzanotte; "24:00" è la fine del giorno.
fn minutes(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60 || h == 24 && m == 0).then_some(h * 60 + m)
}

pub fn active(when: &When, at: NaiveDateTime) -> bool {
    match when {
        When::Always => true,
        When::Period { from, to } => match (parse_local(from), parse_local(to)) {
            (Some(a), Some(b)) => a <= at && at < b,
            _ => false,
        },
        When::OutsideHours { week } => {
            let day = at.weekday().num_days_from_monday() as usize;
            let now = at.hour() * 60 + at.minute();
            let spans = week.get(day).map(Vec::as_slice).unwrap_or_default();
            !spans.iter().any(|s| matches!((minutes(&s.from), minutes(&s.to)), (Some(a), Some(b)) if a <= now && now < b))
        }
    }
}

/// La risposta che vale per un messaggio arrivato in `arrived` e trattato
/// adesso: deve valere in tutti e due i momenti (un messaggio delle ferie letto
/// al rientro non riceve "sono in ferie"). Se ne valgono più insieme vince il
/// periodo, poi quella accesa a mano, poi il fuori orario; a pari tipo, la
/// prima dell'elenco.
pub fn pick_reply(replies: &[AutoReply], arrived: NaiveDateTime, now: NaiveDateTime) -> Option<&AutoReply> {
    let rank = |w: &When| match w {
        When::Period { .. } => 0,
        When::Always => 1,
        When::OutsideHours { .. } => 2,
    };
    replies
        .iter()
        .filter(|r| r.enabled && active(&r.when, arrived) && active(&r.when, now))
        .min_by_key(|r| rank(&r.when))
}

/// Si può rispondere a questo mittente con questa risposta?
pub fn can_reply(m: &Incoming, own: &str, in_contacts: bool, r: &AutoReply) -> bool {
    let to = m.reply_to.as_deref().unwrap_or(&m.from.1);
    !m.automated
        && !to.is_empty()
        && !to.eq_ignore_ascii_case(own)
        && !m.from.1.eq_ignore_ascii_case(own)
        && !robot_address(to)
        && (in_contacts || !r.only_contacts)
}

fn local_time(ts: i64) -> Option<NaiveDateTime> {
    Local.timestamp_opt(ts, 0).single().map(|d| d.naive_local())
}

// ---- applicazione ----

/// Quello che serve per trattare i messaggi di una passata.
struct Pass {
    contacts: HashSet<String>,
    displays: HashMap<String, String>,
    trash: Option<String>,
    /// Posta indesiderata: un messaggio finito lì non diventa un da fare.
    junk: Option<String>,
    touched: BTreeSet<String>,
    logged: bool,
    /// Le domande di Jev, solo per la posta che arriva.
    jev: Option<jev::PassJev>,
    /// Jev ha aggiunto qualcosa ai da fare.
    todos: bool,
    /// Messaggi che Jev ha tolto da Posta in arrivo lasciandoli da leggere.
    moved: Vec<Moved>,
}

/// Un messaggio da leggere che Jev ha spostato in un'altra cartella: si
/// annuncia lo stesso, se no con Posta in arrivo vuota non arriverebbe nessun
/// avviso. Quelli segnati come letti o finiti nella posta indesiderata no.
#[derive(Clone, Debug)]
pub struct Moved {
    pub from: String,
    pub subject: String,
    pub folder: String,
}

impl Pass {
    fn new(state: &AppState, acc: &Account) -> Result<Self> {
        let contacts = state.store.address_book(&acc.id)?.into_iter().map(|c| c.address).collect();
        let displays = state.store.folders(&acc.id)?.into_iter().map(|f| (f.name, f.display)).collect();
        Ok(Self {
            contacts,
            displays,
            trash: state.store.folder_with_role(&acc.id, "trash")?,
            junk: state.store.folder_with_role(&acc.id, "junk")?,
            touched: BTreeSet::from([INBOX.to_string()]),
            logged: false,
            jev: None,
            todos: false,
            moved: Vec::new(),
        })
    }

    fn display<'a>(&'a self, folder: &'a str) -> &'a str {
        self.displays.get(folder).map(String::as_str).unwrap_or(folder)
    }
}

/// Applica regole e risposte automatiche ai messaggi arrivati in Posta in
/// arrivo dall'ultima volta. Va chiamata dopo ogni sincronizzazione di INBOX.
/// Restituisce i messaggi da leggere che Jev ha spostato, da annunciare.
pub async fn apply_new(app: &AppHandle, state: &AppState, acc: &Account) -> Result<Vec<Moved>> {
    let _turn = state.rules.turn.lock().await;
    let Some(validity) = state.store.uidvalidity(&acc.id, INBOX)? else {
        return Ok(Vec::new());
    };
    let max = state.store.max_uid(&acc.id, INBOX)?.unwrap_or(0);
    let after = match state.store.rule_mark(&acc.id)? {
        Some((v, uid)) if v == validity => uid,
        // Prima volta, o cartella rinumerata dal server: quello che c'è resta com'è.
        _ => {
            state.store.set_rule_mark(&acc.id, validity, max)?;
            return Ok(Vec::new());
        }
    };
    if max <= after {
        return Ok(Vec::new());
    }
    let uids = state.store.uids_after(&acc.id, INBOX, after, BATCH)?;
    let mark = if uids.len() < BATCH as usize { max } else { uids.last().copied().unwrap_or(max) };
    // Il segno si sposta prima di agire: se qualcosa si interrompe a metà, meglio
    // un messaggio rimasto senza regole che uno inoltrato due volte.
    state.store.set_rule_mark(&acc.id, validity, mark)?;
    let cfg = state.rules.get(&acc.id);
    let jev = jev::PassJev::start(state, acc);
    if !cfg.rules.iter().any(|r| r.enabled) && !cfg.replies.iter().any(|r| r.enabled) && jev.is_none() {
        return Ok(Vec::new());
    }
    let claimed = with_imap!(state, acc, |c| imap::claim(c, INBOX, &uids, KEYWORD))?;
    if claimed.is_empty() {
        return Ok(Vec::new());
    }
    let mut pass = Pass::new(state, acc)?;
    pass.jev = jev;
    for uid in claimed {
        if let Err(e) = handle(app, state, acc, &cfg, &mut pass, uid).await {
            eprintln!("regole: messaggio {uid} di {}: {e:#}", acc.email);
        }
    }
    Ok(finish(app, state, acc, pass).await)
}

async fn handle(app: &AppHandle, state: &AppState, acc: &Account, cfg: &MailRules, pass: &mut Pass, uid: u32) -> Result<()> {
    let raw = commands::load_raw(state, acc, INBOX, uid).await?;
    let m = incoming(&raw)?;
    let now = Local::now();
    let in_contacts = pass.contacts.contains(&m.from.1.to_lowercase());
    let mut plan = plan(&cfg.rules, &m, in_contacts);
    // Jev, se le regole non hanno già deciso dove va il messaggio. Le sue azioni
    // si uniscono a quelle delle regole; quelle che decide lui finiscono anche
    // nel suo risultato.
    let mut jev_log: Option<JevLog> = None;
    let (mut jev_move, mut jev_read, mut jev_flag) = (false, false, false);
    // Da fare chiesto da Jev: (inizio del titolo, giorni alla scadenza).
    let mut jev_todo: Option<(Option<String>, Option<u32>)> = None;
    if !plan.delete
        && plan.move_to.is_none()
        && let Some(j) = pass.jev.as_mut()
    {
        let who = jev::Sender { contact: in_contacts, colleague: jev::colleague(&m.from.1, &acc.email) };
        let (actions, log) = jev::on_arrival(state, j, &m, who, uid).await;
        if actions.todo {
            jev_todo = Some((actions.todo_title.clone(), actions.due_days));
        }
        if let Some(dest) = actions.move_to {
            plan.move_to = Some(dest);
            jev_move = true;
        }
        jev_read = actions.mark_read && !plan.mark_read;
        jev_flag = actions.flag && !plan.flag;
        plan.mark_read |= actions.mark_read;
        plan.flag |= actions.flag;
        plan.rules.extend(actions.by.iter().map(|n| format!("Jev · {n}")));
        jev_log = Some(log);
    }
    let arrived = if m.date > 0 && m.date < now.timestamp() { local_time(m.date) } else { None };
    let reply = if plan.delete {
        None
    } else {
        pick_reply(&cfg.replies, arrived.unwrap_or(now.naive_local()), now.naive_local())
            .filter(|r| can_reply(&m, &acc.email, in_contacts, r))
            .filter(|r| {
                let to = m.reply_to.as_deref().unwrap_or(&m.from.1);
                match state.store.auto_replied_at(&acc.id, &r.id, to) {
                    Ok(Some(at)) => now.timestamp() - at >= i64::from(r.every_days) * 86_400,
                    Ok(None) => true,
                    Err(_) => false,
                }
            })
    };
    let mut entry = RuleLog {
        at: now.timestamp(),
        from_name: m.from.0.clone(),
        from_addr: m.from.1.clone(),
        subject: m.subject.clone(),
        rules: plan.rules.clone(),
        ..Default::default()
    };

    if !plan.forward_to.is_empty() {
        if m.forwarded_by.iter().any(|a| a.eq_ignore_ascii_case(&acc.email)) {
            entry.done.push("Non inoltrato di nuovo: questa casella l'aveva già inoltrato".into());
        } else if m.forwarded_by.len() >= MAX_FORWARDS {
            entry.done.push(format!("Non inoltrato: è già passato da {} inoltri automatici", m.forwarded_by.len()));
        } else {
            let mut chain = m.forwarded_by.clone();
            chain.push(acc.email.to_lowercase());
            match forward(app, state, acc, uid, &raw, &plan.forward_to, chain).await {
                Ok(()) => entry.done.push(format!("Inoltrato a {}", plan.forward_to.join(", "))),
                Err(e) => entry.errors.push(format!("Inoltro a {} non riuscito: {e:#}", plan.forward_to.join(", "))),
            }
        }
    }
    if let Some(r) = reply {
        match auto_reply(app, state, acc, &m, r).await {
            Ok(to) => {
                let _ = state.store.note_auto_reply(&acc.id, &r.id, &to, now.timestamp());
                entry.rules.push(r.name.clone());
                entry.done.push(format!("Risposta automatica «{}» a {to}", r.name));
            }
            Err(e) => entry.errors.push(format!("Risposta automatica «{}» non partita: {e:#}", r.name)),
        }
    }
    if plan.mark_read {
        let result = match set_flag(state, acc, uid, Flag::Seen).await {
            Ok(()) => Ok("Segnato come letto".to_string()),
            Err(e) => Err(format!("Non segnato come letto: {e:#}")),
        };
        note(&mut entry, jev_log.as_mut().filter(|_| jev_read), result);
    }
    if plan.flag {
        let result = match set_flag(state, acc, uid, Flag::Flagged).await {
            Ok(()) => Ok("Contrassegnato".to_string()),
            Err(e) => Err(format!("Non contrassegnato: {e:#}")),
        };
        note(&mut entry, jev_log.as_mut().filter(|_| jev_flag), result);
    }
    if plan.delete {
        match commands::delete_message(state, acc, INBOX, uid).await {
            Ok(()) => {
                entry.done.push("Spostato nel cestino".into());
                pass.touched.extend(pass.trash.clone());
            }
            Err(e) => entry.errors.push(format!("Non spostato nel cestino: {e:#}")),
        }
    }
    // Dove resta il messaggio: dopo uno spostamento il numero cambia, il da
    // fare lo ritrova dal Message-ID.
    let (mut now_in, mut now_uid) = (INBOX.to_string(), uid);
    if !plan.delete
        && let Some(dest) = &plan.move_to
    {
        let display = pass.display(dest).to_string();
        let unseen = !plan.mark_read && state.store.summary(&acc.id, INBOX, uid)?.is_some_and(|s| !s.seen);
        let result = match move_message(state, acc, uid, dest).await {
            Ok(()) => {
                pass.touched.insert(dest.clone());
                (now_in, now_uid) = (dest.clone(), 0);
                let hidden = [&pass.junk, &pass.trash].iter().any(|f| f.as_deref() == Some(dest.as_str()));
                if jev_move && unseen && !hidden {
                    let from = if m.from.0.is_empty() { m.from.1.clone() } else { m.from.0.clone() };
                    pass.moved.push(Moved { from, subject: m.subject.clone(), folder: display.clone() });
                }
                Ok(format!("Spostato in «{display}»"))
            }
            Err(e) => Err(format!("Non spostato in «{display}»: {e:#}")),
        };
        note(&mut entry, jev_log.as_mut().filter(|_| jev_move), result);
    }
    let in_junk = pass.junk.as_deref().is_some_and(|j| j == now_in);
    if let Some((prefix, due)) = jev_todo.filter(|_| !plan.delete && !in_junk) {
        let result = match todos::from_mail(state, &acc.id, &m, &now_in, now_uid, prefix.as_deref(), due, "jev") {
            Ok(Some(t)) => {
                pass.todos = true;
                let when = t.due.as_deref().map(|d| format!(", entro il {}", todos::short_date(d))).unwrap_or_default();
                Ok(format!("Aggiunto ai da fare: «{}»{when}", t.title))
            }
            Ok(None) => Ok("C'era già un da fare aperto per questa mail".to_string()),
            Err(e) => Err(format!("Non aggiunto ai da fare: {e:#}")),
        };
        note(&mut entry, jev_log.as_mut(), result);
    }
    if !entry.done.is_empty() || !entry.errors.is_empty() {
        state.store.add_rule_log(&acc.id, &entry)?;
        pass.logged = true;
    }
    if let Some(log) = jev_log {
        state.store.add_jev_log(&acc.id, &log)?;
        if let Some(j) = pass.jev.as_mut() {
            j.logged = true;
        }
    }
    Ok(())
}

/// L'esito di un'azione nel registro delle regole e, se l'ha decisa Jev, anche
/// nel suo risultato.
fn note(entry: &mut RuleLog, jev: Option<&mut JevLog>, result: std::result::Result<String, String>) {
    match result {
        Ok(line) => {
            if let Some(j) = jev {
                j.done.push(line.clone());
            }
            entry.done.push(line);
        }
        Err(line) => {
            if let Some(j) = jev {
                j.errors.push(line.clone());
            }
            entry.errors.push(line);
        }
    }
}

/// Dopo una passata: contatori delle cartelle toccate e avvisi all'interfaccia.
async fn finish(app: &AppHandle, state: &AppState, acc: &Account, pass: Pass) -> Vec<Moved> {
    if pass.touched.len() > 1 {
        let _: Result<bool> = async { with_imap!(state, acc, |c| imap::refresh_counts(c, &state.store, &acc.id, INBOX)) }.await;
    }
    for folder in &pass.touched {
        sync::emit_updated(app, &acc.id, folder);
    }
    if pass.logged {
        let _ = app.emit("rules-log", serde_json::json!({ "accountId": acc.id }));
    }
    if pass.jev.as_ref().is_some_and(|j| j.logged) {
        let _ = app.emit("jev-log", serde_json::json!({ "accountId": acc.id }));
    }
    if pass.todos {
        todos::changed(app, &acc.id);
    }
    pass.moved
}

pub(crate) async fn set_flag(state: &AppState, acc: &Account, uid: u32, flag: Flag) -> Result<()> {
    let (name, seen) = match flag {
        Flag::Seen => ("\\Seen", true),
        Flag::Flagged => ("\\Flagged", false),
        Flag::Answered => ("\\Answered", false),
    };
    with_imap!(state, acc, |c| imap::set_flag(c, INBOX, uid, name, true))?;
    if state.store.set_flag(&acc.id, INBOX, uid, flag, true)? && seen {
        state.store.adjust_unseen(&acc.id, INBOX, -1)?;
    }
    Ok(())
}

pub(crate) async fn move_message(state: &AppState, acc: &Account, uid: u32, dest: &str) -> Result<()> {
    let unseen = state.store.summary(&acc.id, INBOX, uid)?.is_some_and(|s| !s.seen);
    with_imap!(state, acc, |c| imap::move_to(c, INBOX, uid, dest))?;
    state.store.remove_message(&acc.id, INBOX, uid)?;
    if unseen {
        state.store.adjust_unseen(&acc.id, INBOX, -1)?;
    }
    Ok(())
}

/// Inoltro come quello fatto a mano: testo dell'originale citato e allegati.
/// `chain`: le caselle che l'hanno già inoltrato, questa compresa.
async fn forward(
    app: &AppHandle,
    state: &AppState,
    acc: &Account,
    uid: u32,
    raw: &[u8],
    to: &[String],
    chain: Vec<String>,
) -> Result<()> {
    let source = MsgRef { folder: INBOX.to_string(), uid };
    let c = commands::compose_reply(acc, raw, source.clone(), "forward")?;
    let input = Outgoing {
        account_id: acc.id.clone(),
        to: to.join(", "),
        cc: String::new(),
        bcc: String::new(),
        subject: c.subject,
        body: String::new(),
        quote: c.quote,
        signature_id: None,
        attachments: Vec::new(),
        in_reply_to: None,
        references: None,
        reply: None,
        forward: Some(source),
        auto: Some(smtp::Auto::Forward(chain)),
    };
    commands::send_message(app, state, input).await?;
    Ok(())
}

/// Manda la risposta automatica; restituisce a chi.
async fn auto_reply(app: &AppHandle, state: &AppState, acc: &Account, m: &Incoming, r: &AutoReply) -> Result<String> {
    let to = m.reply_to.clone().unwrap_or_else(|| m.from.1.clone());
    let subject =
        if m.subject.is_empty() { "Risposta automatica".to_string() } else { format!("Risposta automatica: {}", m.subject) };
    let mut references: Vec<String> = m.references.iter().map(|r| format!("<{r}>")).collect();
    if let Some(id) = &m.message_id {
        references.push(format!("<{id}>"));
    }
    // Una firma tolta dall'elenco nel frattempo non deve fermare la risposta.
    let signature_id = acc.signature_reply.clone().filter(|id| r.signature && state.signatures.get(id).is_some());
    let input = Outgoing {
        account_id: acc.id.clone(),
        to: to.clone(),
        cc: String::new(),
        bcc: String::new(),
        subject,
        body: r.text.clone(),
        quote: String::new(),
        signature_id,
        attachments: Vec::new(),
        in_reply_to: m.message_id.as_ref().map(|id| format!("<{id}>")),
        references: (!references.is_empty()).then(|| references.join(" ")),
        reply: None,
        forward: None,
        auto: Some(smtp::Auto::Reply),
    };
    commands::send_message(app, state, input).await?;
    Ok(to)
}

/// Esito di "applica ai messaggi già arrivati".
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Existing {
    /// Messaggi della Posta in arrivo (quelli in archivio) che corrispondono.
    pub matched: usize,
    /// Messaggi trattati davvero (0 con `dry_run`).
    pub applied: usize,
}

/// Applica una regola salvata ai messaggi già in Posta in arrivo. Gli
/// inoltri non partono: valgono solo per la posta che arriva.
pub async fn apply_existing(app: &AppHandle, state: &AppState, acc: &Account, rule_id: &str, dry_run: bool) -> Result<Existing> {
    let _turn = state.rules.turn.lock().await;
    let cfg = state.rules.get(&acc.id);
    let rule = cfg.rules.iter().find(|r| r.id == rule_id).context("La regola non c'è più: salva le modifiche e riprova")?;
    let uids = state.store.uids_after(&acc.id, INBOX, 0, 20_000)?;
    let needs_body = rule.conditions.iter().any(|c| matches!(c.field, Field::Body | Field::SubjectOrBody | Field::HasAttachments));
    let mut raws: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut missing = Vec::new();
    for &uid in &uids {
        match state.store.body(&acc.id, INBOX, uid)? {
            Some(raw) => raws.push((uid, raw)),
            None => missing.push(uid),
        }
    }
    if !missing.is_empty() {
        if needs_body {
            let fetched = with_imap!(state, acc, |c| imap::fetch_bodies(c, INBOX, &missing))?;
            for (uid, raw) in &fetched {
                let (preview, has_attachments) = render::digest(raw);
                state.store.put_body(&acc.id, INBOX, *uid, raw, &preview, has_attachments)?;
            }
            raws.extend(fetched);
        } else {
            raws.extend(with_imap!(state, acc, |c| imap::fetch_header_bytes(c, INBOX, &missing))?);
        }
    }
    let mut pass = Pass::new(state, acc)?;
    let mut matched = Vec::new();
    for (uid, raw) in &raws {
        let Ok(m) = incoming(raw) else { continue };
        if matches(rule, &m, pass.contacts.contains(&m.from.1.to_lowercase())) {
            matched.push((*uid, m));
        }
    }
    if dry_run {
        return Ok(Existing { matched: matched.len(), applied: 0 });
    }
    let only = Rule { actions: Actions { forward_to: String::new(), ..rule.actions.clone() }, ..rule.clone() };
    let mut applied = 0;
    let now = Local::now().timestamp();
    for (uid, m) in &matched {
        let p = plan(std::slice::from_ref(&only), m, pass.contacts.contains(&m.from.1.to_lowercase()));
        let mut entry = RuleLog {
            at: now,
            from_name: m.from.0.clone(),
            from_addr: m.from.1.clone(),
            subject: m.subject.clone(),
            rules: vec![format!("{} (ai messaggi già arrivati)", rule.name)],
            ..Default::default()
        };
        let mut steps: Vec<(Result<()>, String)> = Vec::new();
        if p.mark_read && state.store.summary(&acc.id, INBOX, *uid)?.is_some_and(|s| !s.seen) {
            steps.push((set_flag(state, acc, *uid, Flag::Seen).await, "Segnato come letto".into()));
        }
        if p.flag && state.store.summary(&acc.id, INBOX, *uid)?.is_some_and(|s| !s.flagged) {
            steps.push((set_flag(state, acc, *uid, Flag::Flagged).await, "Contrassegnato".into()));
        }
        if p.delete {
            steps.push((commands::delete_message(state, acc, INBOX, *uid).await, "Spostato nel cestino".into()));
            pass.touched.extend(pass.trash.clone());
        } else if let Some(dest) = &p.move_to {
            let display = pass.display(dest).to_string();
            steps.push((move_message(state, acc, *uid, dest).await, format!("Spostato in «{display}»")));
            pass.touched.insert(dest.clone());
        }
        for (result, what) in steps {
            match result {
                Ok(()) => entry.done.push(what),
                Err(e) => entry.errors.push(format!("{what}: non riuscito ({e:#})")),
            }
        }
        if !entry.done.is_empty() {
            applied += 1;
        }
        if !entry.done.is_empty() || !entry.errors.is_empty() {
            state.store.add_rule_log(&acc.id, &entry)?;
            pass.logged = true;
        }
    }
    finish(app, state, acc, pass).await;
    Ok(Existing { matched: matched.len(), applied })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        parse_local(s).unwrap()
    }

    fn msg(from: (&str, &str), subject: &str, text: &str) -> Incoming {
        Incoming {
            from: (from.0.into(), from.1.into()),
            recipients: vec![("Info".into(), "info@ds.it".into())],
            subject: subject.into(),
            text: text.into(),
            ..Default::default()
        }
    }

    fn rule(name: &str, conditions: Vec<Condition>, actions: Actions) -> Rule {
        Rule { id: name.into(), name: name.into(), enabled: true, match_all: true, conditions, actions }
    }

    fn cond(field: Field, op: Op, values: &[&str]) -> Condition {
        Condition { field, op, values: values.iter().map(|v| v.to_string()).collect() }
    }

    #[test]
    fn conditions_on_sender_subject_and_body() {
        let m = msg(("Indeed Aziende", "Employers-NoReply@indeed.com"), "Nuova candidatura: Magazziniere", "Mario ha risposto all'annuncio");
        assert!(test(&cond(Field::From, Op::Is, &["employers-noreply@indeed.com"]), &m, false));
        assert!(test(&cond(Field::From, Op::Is, &["indeed aziende"]), &m, false));
        assert!(!test(&cond(Field::From, Op::Is, &["indeed.com"]), &m, false));
        assert!(test(&cond(Field::From, Op::Contains, &["@indeed.com"]), &m, false));
        assert!(test(&cond(Field::Subject, Op::Contains, &["Saldo", "candidatura"]), &m, false));
        assert!(test(&cond(Field::Subject, Op::NotContains, &["fattura", "bonifico"]), &m, false));
        assert!(!test(&cond(Field::Subject, Op::NotContains, &["fattura", "CANDIDATURA"]), &m, false));
        assert!(test(&cond(Field::Body, Op::Contains, &["annuncio"]), &m, false));
        assert!(test(&cond(Field::SubjectOrBody, Op::Contains, &["magazziniere"]), &m, false));
        assert!(test(&cond(Field::To, Op::Is, &["info@ds.it"]), &m, false));
        assert!(test(&cond(Field::NotInContacts, Op::Contains, &[]), &m, false));
        assert!(!test(&cond(Field::InContacts, Op::Contains, &[]), &m, false));
        // senza parole una condizione non vale mai
        assert!(!test(&cond(Field::Subject, Op::Contains, &[" "]), &m, false));
    }

    #[test]
    fn first_destination_wins_and_stop_ends_the_list() {
        let m = msg(("Banca", "avvisi@banca.it"), "Bonifico ricevuto, saldo ordine 12", "");
        let rules = vec![
            rule(
                "Bonifici a consegne",
                vec![cond(Field::Subject, Op::Contains, &["saldo", "acconto", "bonifico"])],
                Actions { forward_to: "consegne@ds.it".into(), ..Default::default() },
            ),
            rule(
                "Banca",
                vec![cond(Field::From, Op::Contains, &["@banca.it"])],
                Actions { move_to: Some("INBOX.Banca".into()), flag: true, stop: true, ..Default::default() },
            ),
            rule(
                "Cestino",
                vec![],
                Actions { delete: true, forward_to: "Altro <altro@ds.it>".into(), ..Default::default() },
            ),
        ];
        let p = plan(&rules, &m, false);
        assert_eq!(p.rules, ["Bonifici a consegne", "Banca"]);
        assert_eq!(p.move_to.as_deref(), Some("INBOX.Banca"));
        assert!(!p.delete && p.flag && !p.mark_read);
        assert_eq!(p.forward_to, ["consegne@ds.it"]);

        // senza lo stop vale anche la regola senza condizioni, ma la cartella resta la prima
        let mut open = rules.clone();
        open[1].actions.stop = false;
        let p = plan(&open, &m, false);
        assert_eq!(p.rules.len(), 3);
        assert_eq!(p.move_to.as_deref(), Some("INBOX.Banca"));
        assert!(!p.delete);
        assert_eq!(p.forward_to.len(), 2);

        // una regola spenta non conta
        open[0].enabled = false;
        assert!(plan(&open, &m, false).forward_to.iter().all(|f| !f.contains("consegne")));
    }

    #[test]
    fn any_condition_or_all_conditions() {
        let m = msg(("Anna", "anna@x.it"), "Preventivo", "");
        let mut r = rule(
            "r",
            vec![cond(Field::From, Op::Contains, &["anna"]), cond(Field::Subject, Op::Contains, &["fattura"])],
            Actions { mark_read: true, ..Default::default() },
        );
        assert!(!matches(&r, &m, false));
        r.match_all = false;
        assert!(matches(&r, &m, false));
    }

    fn week_9_to_18() -> Vec<Vec<Span>> {
        let day = vec![
            Span { from: "09:00".into(), to: "12:30".into() },
            Span { from: "14:00".into(), to: "18:00".into() },
        ];
        let mut week = vec![day; 5];
        week.push(vec![Span { from: "09:00".into(), to: "12:00".into() }]);
        week.push(Vec::new());
        week
    }

    #[test]
    fn outside_hours_follow_the_week() {
        let w = When::OutsideHours { week: week_9_to_18() };
        // 2026-10-29 è un giovedì
        assert!(!active(&w, at("2026-10-29T10:15")));
        assert!(active(&w, at("2026-10-29T13:00")), "pausa pranzo");
        assert!(active(&w, at("2026-10-29T18:00")), "la fascia finisce alle 18");
        assert!(active(&w, at("2026-10-29T08:59")));
        assert!(!active(&w, at("2026-10-31T11:00")), "sabato mattina aperto");
        assert!(active(&w, at("2026-10-31T15:00")));
        assert!(active(&w, at("2026-11-01T11:00")), "domenica chiuso");
    }

    #[test]
    fn period_and_priority() {
        let ferie = AutoReply {
            id: "ferie".into(),
            name: "Ferie".into(),
            enabled: true,
            when: When::Period { from: "2026-08-08T00:00".into(), to: "2026-08-24T08:00".into() },
            text: "In ferie".into(),
            signature: true,
            every_days: 7,
            only_contacts: false,
        };
        let orario = AutoReply {
            id: "orario".into(),
            name: "Fuori orario".into(),
            when: When::OutsideHours { week: week_9_to_18() },
            ..ferie.clone()
        };
        let replies = vec![orario.clone(), ferie.clone()];
        let sunday_in_august = at("2026-08-16T20:00");
        assert_eq!(pick_reply(&replies, sunday_in_august, sunday_in_august).map(|r| r.id.as_str()), Some("ferie"));
        // la sera dopo il rientro vale il fuori orario
        let back = at("2026-08-24T20:00");
        assert_eq!(pick_reply(&replies, back, back).map(|r| r.id.as_str()), Some("orario"));
        // messaggio delle ferie trattato al rientro, in orario: nessuna risposta
        assert!(pick_reply(&replies, sunday_in_august, at("2026-08-24T10:00")).is_none());
        // spenta non vale
        let off = vec![AutoReply { enabled: false, ..ferie }];
        assert!(pick_reply(&off, sunday_in_august, sunday_in_august).is_none());
    }

    #[test]
    fn never_reply_to_robots_or_to_ourselves() {
        let r = AutoReply {
            id: "a".into(),
            name: "Assente".into(),
            enabled: true,
            when: When::Always,
            text: "x".into(),
            signature: false,
            every_days: 1,
            only_contacts: true,
        };
        let person = msg(("Luca", "luca@gmail.com"), "Ciao", "");
        assert!(!can_reply(&person, "info@ds.it", false, &r), "solo chi è in rubrica");
        assert!(can_reply(&person, "info@ds.it", true, &r));
        let robot = msg(("Calendly", "notifications@calendly.com"), "Nuovo evento", "");
        assert!(!can_reply(&robot, "info@ds.it", true, &r));
        let me = msg(("Info", "INFO@ds.it"), "Prova", "");
        assert!(!can_reply(&me, "info@ds.it", true, &r));
        let mut list = person.clone();
        list.automated = true;
        assert!(!can_reply(&list, "info@ds.it", true, &r));
        assert!(robot_address("No-Reply@x.it") && robot_address("mailer-daemon@x.it") && !robot_address("info@x.it"));
    }

    #[test]
    fn automatic_messages_are_recognised() {
        let raw = |headers: &str| {
            format!("From: Anna <anna@x.it>\r\nTo: info@ds.it\r\nSubject: Ciao\r\n{headers}\r\nTesto\r\n").into_bytes()
        };
        assert!(!incoming(&raw("")).unwrap().automated);
        assert!(!incoming(&raw("Auto-Submitted: no\r\n")).unwrap().automated);
        assert!(incoming(&raw("Auto-Submitted: auto-replied\r\n")).unwrap().automated);
        assert!(incoming(&raw("Precedence: bulk\r\n")).unwrap().automated);
        assert!(incoming(&raw("List-Unsubscribe: <mailto:x@y.it>\r\n")).unwrap().automated);
        assert!(incoming(&raw("Return-Path: <>\r\n")).unwrap().automated);
        let fwd = incoming(&raw("X-Postamon-Forwarded: consegne@ds.it, Info@DS.it\r\n")).unwrap();
        assert_eq!(fwd.forwarded_by, ["consegne@ds.it", "info@ds.it"]);
        assert!(fwd.automated, "a un inoltro automatico non si risponde");
    }

    fn folders() -> Vec<Folder> {
        ["INBOX", "INBOX.Indeed", "INBOX.Trash"]
            .iter()
            .map(|n| Folder {
                name: n.to_string(),
                display: n.to_string(),
                role: None,
                depth: 0,
                selectable: true,
                unseen: 0,
                total: 0,
            })
            .collect()
    }

    #[test]
    fn normalize_checks_what_matters() {
        let ok = MailRules {
            rules: vec![Rule {
                id: String::new(),
                name: " Indeed ".into(),
                enabled: true,
                match_all: true,
                conditions: vec![cond(Field::From, Op::Is, &[" employers-noreply@indeed.com ", ""]), cond(Field::HasAttachments, Op::Is, &["x"])],
                actions: Actions { move_to: Some("INBOX.Indeed".into()), stop: true, ..Default::default() },
            }],
            replies: vec![AutoReply {
                id: String::new(),
                name: "Fuori orario".into(),
                enabled: true,
                when: When::OutsideHours { week: week_9_to_18() },
                text: "  Siamo chiusi.\r\n".into(),
                signature: true,
                every_days: 0,
                only_contacts: false,
            }],
        };
        let clean = normalize(ok.clone(), &folders(), "info@ds.it").unwrap();
        let r = &clean.rules[0];
        assert_eq!(r.name, "Indeed");
        assert_eq!(r.id.len(), 16);
        assert_eq!(r.conditions[0].values, ["employers-noreply@indeed.com"]);
        assert!(r.conditions[1].values.is_empty() && r.conditions[1].op == Op::Contains);
        assert_eq!(clean.replies[0].text, "Siamo chiusi.");
        assert_eq!(clean.replies[0].every_days, 1);

        let broken = |f: &dyn Fn(&mut MailRules)| {
            let mut cfg = ok.clone();
            f(&mut cfg);
            normalize(cfg, &folders(), "info@ds.it").unwrap_err().to_string()
        };
        assert!(broken(&|c| c.rules[0].actions.move_to = Some("INBOX.Sparita".into())).contains("cartella"));
        assert!(broken(&|c| c.rules[0].actions = Actions::default()).contains("che cosa fare"));
        assert!(broken(&|c| c.rules[0].actions.forward_to = "Info <INFO@ds.it>".into()).contains("in tondo"));
        assert!(broken(&|c| c.rules[0].actions.forward_to = "non un indirizzo".into()).contains("non valido"));
        assert!(broken(&|c| c.rules[0].conditions[0].values = vec![" ".into()]).contains("testo da cercare"));
        assert!(broken(&|c| c.replies[0].text = " ".into()).contains("testo della risposta"));
        assert!(broken(&|c| c.replies[0].when = When::OutsideHours { week: vec![Vec::new(); 7] }).contains("giorno di lavoro"));
        assert!(
            broken(&|c| c.replies[0].when = When::Period { from: "2026-08-24T08:00".into(), to: "2026-08-08T00:00".into() })
                .contains("prima di cominciare")
        );
        assert!(broken(&|c| c.replies[0].when = When::Period { from: String::new(), to: String::new() }).contains("scegli"));

        // il cestino come azione toglie la cartella
        let mut cfg = ok.clone();
        cfg.rules[0].actions.delete = true;
        assert_eq!(normalize(cfg, &folders(), "info@ds.it").unwrap().rules[0].actions.move_to, None);
    }

    #[test]
    fn saves_and_reloads() {
        let path = std::env::temp_dir().join(format!("postamon-rules-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let rules = Rules::load(path.clone()).unwrap();
        assert_eq!(rules.get("info@ds.it"), MailRules::default());
        let cfg = MailRules {
            rules: Vec::new(),
            replies: vec![AutoReply {
                id: "x".into(),
                name: "Assente".into(),
                enabled: true,
                when: When::Always,
                text: "Torno lunedì".into(),
                signature: true,
                every_days: 3,
                only_contacts: false,
            }],
        };
        rules.set("info@ds.it", cfg.clone()).unwrap();
        assert_eq!(Rules::load(path.clone()).unwrap().get("info@ds.it"), cfg);
        let json = std::fs::read_to_string(&path).unwrap();
        assert!(json.contains("\"kind\": \"always\""), "{json}");
        rules.set("info@ds.it", MailRules::default()).unwrap();
        assert_eq!(Rules::load(path.clone()).unwrap().get("info@ds.it"), MailRules::default());
        let _ = std::fs::remove_file(path);
    }
}
