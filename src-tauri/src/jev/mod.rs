//! Jev di TypeSafe AI: domande a risposta chiusa sui messaggi di Posta in arrivo.
//!
//! - Ogni casella ha le sue domande, in `jev.json`: una scelta fra più
//!   risposte, un sì o no, oppure un punteggio su una scala. Per ogni risposta
//!   si sceglie che cosa fa Postamon: spostare il messaggio, segnarlo come
//!   letto, contrassegnarlo. Jev non cancella e non inoltra mai.
//! - La chiave di TypeSafe sta nella Gestione credenziali di Windows, come le
//!   password delle caselle: all'interfaccia arrivano solo «c'è» e le ultime
//!   cifre.
//! - Le domande accese passano nel giro delle regole (`rules::apply_new`): una
//!   chiamata per messaggio, con tutte le domande insieme. Le regole vengono
//!   prima: se una regola sposta o cestina il messaggio, Jev non si chiama.
//! - L'azione di una risposta parte solo se Jev è sicuro almeno quanto la
//!   soglia della domanda. Sotto la soglia il messaggio resta dov'è; se la
//!   domanda ha `hold`, resta in Posta in arrivo anche se un'altra lo
//!   sposterebbe (lì restano solo le mail incerte).
//! - Ogni messaggio si chiede una volta sola (tabella `jev_asked`): né il giro
//!   sulla posta in arrivo né le prove richiedono quelli già visti.
//! - A Jev vanno mittente, destinatari, oggetto, se ci sono allegati e il testo
//!   nuovo del messaggio (senza le citazioni, al massimo `MAX_BODY` caratteri).
//!   Del mittente si dice se è in rubrica e se è un collega (stesso dominio
//!   della casella, `Sender`). Ai colleghi le risposte con una reazione per la
//!   rubrica (spam, pubblicità) non tolgono la mail da Posta in arrivo.
//! - Ogni risposta finisce nei risultati (`jev_log`), anche quelle delle prove,
//!   che non spostano niente finché non si applicano.

pub mod client;
pub mod commands;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow, bail};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tauri::{AppHandle, Emitter};

use crate::AppState;
use crate::accounts::Account;
use crate::rules::{self, Incoming};
use crate::store::{Flag, Folder, JevLog};
use crate::{commands as cmd, imap, sync, todos};

const INBOX: &str = "INBOX";
/// Le copie di sviluppo hanno la loro chiave, come le password delle caselle.
const KEYRING_SERVICE: &str = if cfg!(debug_assertions) { "Postamon Dev" } else { "Postamon" };
const INSTALLED_SERVICE: &str = "Postamon";
const KEYRING_USER: &str = "TypeSafe API";

/// Limiti di Jev per chiamata, come li applicano i client della comunità.
pub const MAX_QUESTIONS: usize = 32;
const MAX_CHOICES: usize = 32;
const MAX_LEVELS: usize = 10;
const MAX_INSTRUCTIONS: usize = 4000;
const MAX_DESCRIPTION: usize = 1000;
const MAX_TODO_TITLE: usize = 60;
/// Testo del messaggio mandato a Jev: basta per capire di che cosa parla e
/// tiene basso il costo (si pagano i token mandati).
const MAX_BODY: usize = 6000;
/// Messaggi di una prova.
pub const MAX_TRIAL: u32 = 50;

// ---- domande di una casella ----

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JevConfig {
    /// In ordine: se due risposte spostano il messaggio, vince la prima domanda.
    pub questions: Vec<Question>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// Una risposta fra quelle dell'elenco.
    #[default]
    Choice,
    /// Sì o no (per Jev: la probabilità che la frase sia vera).
    Noul,
    /// Un gradino di una scala ordinata, dal primo all'ultimo.
    Score,
}

fn yes() -> bool {
    true
}

fn default_threshold() -> f64 {
    0.75
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub kind: Kind,
    /// La domanda così come la legge Jev.
    pub instructions: String,
    /// Le risposte possibili. Sì o no: sempre due, prima «Sì» e poi «No».
    #[serde(default)]
    pub answers: Vec<Answer>,
    /// Quanto deve essere sicuro Jev (0,5–0,99) perché l'azione parta.
    #[serde(default = "default_threshold")]
    pub threshold: f64,
    /// Soglia per i mittenti in rubrica, se diversa (di solito più alta).
    #[serde(default)]
    pub contact_threshold: Option<f64>,
    /// Se Jev non è sicuro di questa domanda il messaggio resta in Posta in
    /// arrivo (e da leggere), anche se un'altra domanda lo sposterebbe: così lì
    /// restano solo le mail incerte.
    #[serde(default)]
    pub hold: bool,
}

/// Che cosa fa Postamon con un messaggio.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reaction {
    /// Cartella (nome sul server) in cui spostare il messaggio.
    pub move_to: Option<String>,
    pub mark_read: bool,
    pub flag: bool,
    /// Aggiunge il messaggio ai da fare.
    pub todo: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Answer {
    pub label: String,
    /// Quando vale questa risposta, detto a Jev.
    pub description: String,
    /// Cartella (nome sul server) in cui spostare il messaggio.
    pub move_to: Option<String>,
    pub mark_read: bool,
    pub flag: bool,
    /// Aggiunge il messaggio ai da fare.
    pub todo: bool,
    /// Scadenza del da fare che nasce dal messaggio, in giorni dall'arrivo
    /// (0 = lo stesso giorno). Vale anche se il da fare lo crea un'altra domanda.
    pub due_days: Option<u32>,
    /// Inizio del titolo di quel da fare, come «Rispondere».
    pub todo_title: String,
    /// Che cosa fare invece quando il mittente è nella rubrica: una reazione
    /// più morbida. Se manca, la stessa.
    pub contacts: Option<Reaction>,
}

impl Answer {
    /// La reazione per questo mittente.
    fn reaction(&self, in_contacts: bool) -> Reaction {
        match (&self.contacts, in_contacts) {
            (Some(r), true) => r.clone(),
            _ => Reaction { move_to: self.move_to.clone(), mark_read: self.mark_read, flag: self.flag, todo: self.todo },
        }
    }
}

// ---- chi manda il messaggio ----

/// Chi manda il messaggio, per come lo tratta Jev.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sender {
    /// È nella rubrica della casella.
    pub contact: bool,
    /// Scrive dallo stesso dominio della casella: un collega.
    pub colleague: bool,
}

impl Sender {
    /// `contacts`: gli indirizzi della rubrica, in minuscolo.
    pub fn new(from: &str, own: &str, contacts: &HashSet<String>) -> Self {
        Self { contact: contacts.contains(&from.to_lowercase()), colleague: colleague(from, own) }
    }

    /// Qualcuno che si conosce: per lui vale la soglia della rubrica e la
    /// reazione più morbida.
    pub fn known(self) -> bool {
        self.contact || self.colleague
    }
}

/// Servizi di posta per tutti: chi scrive da lì non è un collega solo perché
/// anche la casella è lì.
const PUBLIC_DOMAINS: &[&str] = &[
    "gmail.com", "googlemail.com", "outlook.com", "outlook.it", "hotmail.com", "hotmail.it", "live.com", "live.it",
    "msn.com", "yahoo.com", "yahoo.it", "icloud.com", "me.com", "mac.com", "libero.it", "virgilio.it", "alice.it",
    "tim.it", "tin.it", "tiscali.it", "fastwebnet.it", "email.it", "inwind.it", "iol.it", "aruba.it", "pec.it",
    "legalmail.it", "postecert.it", "poste.it", "proton.me", "protonmail.com", "gmx.com", "gmx.it", "gmx.net",
];

/// Il mittente scrive dallo stesso dominio della casella (`own`), se non è un
/// servizio di posta per tutti né una casella PEC.
pub fn colleague(from: &str, own: &str) -> bool {
    let domain = |a: &str| a.trim().rsplit_once('@').map(|(_, d)| d.trim().to_lowercase()).filter(|d| d.contains('.'));
    match (domain(from), domain(own)) {
        (Some(f), Some(o)) => f == o && !PUBLIC_DOMAINS.contains(&o.as_str()) && !o.starts_with("pec."),
        _ => false,
    }
}

// ---- archivio delle domande ----

pub struct Jev {
    path: PathBuf,
    map: Mutex<BTreeMap<String, JevConfig>>,
    http: reqwest::Client,
    endpoint: String,
}

impl Jev {
    pub fn load(path: PathBuf) -> Result<Self> {
        let map = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("lettura di jev.json")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(e).context("lettura di jev.json"),
        };
        Ok(Self { path, map: Mutex::new(map), http: client::http()?, endpoint: client::endpoint() })
    }

    pub fn get(&self, account: &str) -> JevConfig {
        self.lock().get(account).cloned().unwrap_or_default()
    }

    pub fn set(&self, account: &str, cfg: JevConfig) -> Result<()> {
        let mut map = self.lock();
        if cfg == JevConfig::default() {
            map.remove(account);
        } else {
            map.insert(account.to_string(), cfg);
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&*map)?).context("salvataggio delle domande di Jev")?;
        std::fs::rename(&tmp, &self.path).context("salvataggio delle domande di Jev")?;
        Ok(())
    }

    /// Le domande accese della casella.
    pub fn enabled(&self, account: &str) -> Vec<Question> {
        self.get(account).questions.into_iter().filter(|q| q.enabled).collect()
    }

    /// Le domande su un messaggio, tutte in una chiamata.
    pub async fn evaluate(
        &self,
        key: &str,
        questions: &[Question],
        m: &Incoming,
        who: Sender,
    ) -> std::result::Result<Evaluation, client::Failure> {
        let state = state_text(m, who);
        let reply = client::ask(&self.http, &self.endpoint, key, &state, &questions_json(questions)).await?;
        let outcomes: Vec<Outcome> =
            questions.iter().map(|q| read_outcome(q, reply.answers.get(&wire_id(q)), who.known())).collect();
        Ok(Evaluation {
            actions: actions(questions, &outcomes, who),
            outcomes,
            model: reply.model,
            tokens: reply.input_tokens,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, JevConfig>> {
        self.map.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn new_id() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("generatore casuale del sistema");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Nome della domanda per Jev: lettere, cifre e `_`, mai una cifra in testa.
fn wire_id(q: &Question) -> String {
    format!("q_{}", q.id)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Controlla le domande prima di salvarle o provarle e le ripulisce. Gli errori
/// dicono quale sistemare.
pub fn normalize(mut cfg: JevConfig, folders: &[Folder]) -> Result<JevConfig> {
    let mut ids = HashSet::new();
    for q in &mut cfg.questions {
        if !valid_id(&q.id) || !ids.insert(q.id.clone()) {
            q.id = new_id();
            ids.insert(q.id.clone());
        }
        q.name = q.name.trim().to_string();
        if q.name.is_empty() {
            bail!("Dai un nome a ogni domanda");
        }
        let name = q.name.clone();
        q.instructions = q.instructions.replace("\r\n", "\n").trim().to_string();
        if q.instructions.is_empty() {
            bail!("«{name}»: scrivi la domanda da fare a Jev");
        }
        if q.instructions.chars().count() > MAX_INSTRUCTIONS {
            bail!("«{name}»: la domanda è troppo lunga (al massimo {MAX_INSTRUCTIONS} caratteri)");
        }
        for a in &mut q.answers {
            a.label = a.label.trim().to_string();
            a.description = a.description.replace("\r\n", "\n").trim().to_string();
            if a.description.chars().count() > MAX_DESCRIPTION {
                bail!("«{name}»: la descrizione di «{}» è troppo lunga (al massimo {MAX_DESCRIPTION} caratteri)", a.label);
            }
            a.todo_title = a.todo_title.trim().to_string();
            if a.todo_title.chars().count() > MAX_TODO_TITLE {
                bail!("«{name}»: l'inizio del titolo di «{}» è troppo lungo (al massimo {MAX_TODO_TITLE} caratteri)", a.label);
            }
            a.due_days = a.due_days.map(|d| d.min(365));
            let label = a.label.clone();
            let check = |dest: &mut Option<String>, whose: &str| -> Result<()> {
                if dest.as_deref().is_some_and(|f| f.is_empty() || f == INBOX) {
                    *dest = None;
                }
                if let Some(d) = dest.as_ref()
                    && !folders.iter().any(|f| &f.name == d && f.selectable)
                {
                    bail!("«{name}»: la cartella di «{label}»{whose} non c'è più sul server, scegline un'altra");
                }
                Ok(())
            };
            check(&mut a.move_to, "")?;
            if let Some(c) = a.contacts.as_mut() {
                check(&mut c.move_to, " (per chi è in rubrica)")?;
            }
        }
        match q.kind {
            Kind::Noul => {
                q.answers.resize_with(2, Answer::default);
                q.answers[0].label = "Sì".into();
                q.answers[1].label = "No".into();
            }
            Kind::Choice | Kind::Score => {
                let (min, max, what) =
                    if q.kind == Kind::Choice { (2, MAX_CHOICES, "risposte") } else { (2, MAX_LEVELS, "gradini") };
                if q.answers.iter().any(|a| a.label.is_empty()) {
                    bail!("«{name}»: dai un nome a ogni risposta");
                }
                if q.answers.len() < min {
                    bail!("«{name}»: servono almeno {min} {what}");
                }
                if q.answers.len() > max {
                    bail!("«{name}»: al massimo {max} {what}");
                }
                let mut seen = HashSet::new();
                for a in &q.answers {
                    if !seen.insert(a.label.to_lowercase()) {
                        bail!("«{name}»: la risposta «{}» c'è due volte", a.label);
                    }
                }
            }
        }
        let tidy = |t: f64| (t.clamp(0.5, 0.99) * 100.0).round() / 100.0;
        q.threshold = if q.threshold.is_finite() { tidy(q.threshold) } else { default_threshold() };
        q.contact_threshold = q.contact_threshold.filter(|t| t.is_finite()).map(tidy);
    }
    if cfg.questions.iter().filter(|q| q.enabled).count() > MAX_QUESTIONS {
        bail!("Al massimo {MAX_QUESTIONS} domande accese per casella");
    }
    Ok(cfg)
}

// ---- la chiave ----

fn entry(service: &str) -> Result<keyring::Entry> {
    Ok(keyring::Entry::new(service, KEYRING_USER)?)
}

/// La chiave salvata e se viene dal Postamon installato (solo le copie di sviluppo).
fn read_key() -> Result<Option<(String, bool)>> {
    let mut found = entry(KEYRING_SERVICE)?.get_password().map(|k| (k, false));
    // Postamon Dev, finché non ha una chiave sua, usa quella del Postamon
    // installato: la legge soltanto, non la cambia né la cancella.
    if cfg!(debug_assertions) && matches!(found, Err(keyring::Error::NoEntry)) {
        found = entry(INSTALLED_SERVICE)?.get_password().map(|k| (k, true));
    }
    match found {
        Ok(k) => Ok(Some(k)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(anyhow!("Lettura della chiave TypeSafe non riuscita: {e}")),
    }
}

pub fn key() -> Result<Option<String>> {
    Ok(read_key()?.map(|(k, _)| k))
}

/// Ripulisce una chiave incollata; errore se non può esserlo.
fn clean_key(key: &str) -> Result<String> {
    let key = key.trim().trim_start_matches("Bearer ").trim();
    if key.len() < 8 || key.len() > 512 || !key.chars().all(|c| c.is_ascii_graphic()) {
        bail!("La chiave non sembra quella giusta: copiala di nuovo da console.typesafe.ai");
    }
    Ok(key.to_string())
}

pub fn set_key(key: &str) -> Result<()> {
    let key = clean_key(key)?;
    entry(KEYRING_SERVICE)?
        .set_password(&key)
        .context("salvataggio della chiave nella Gestione credenziali")
}

pub fn delete_key() -> Result<()> {
    match entry(KEYRING_SERVICE)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(anyhow!("La chiave non si è tolta: {e}")),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyStatus {
    pub saved: bool,
    /// Le ultime cifre, per riconoscerla.
    pub hint: Option<String>,
    /// Postamon Dev usa la chiave del Postamon installato.
    pub from_installed: bool,
}

pub fn key_status() -> Result<KeyStatus> {
    Ok(match read_key()? {
        Some((k, from_installed)) => {
            let tail: String = k.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
            KeyStatus { saved: true, hint: Some(format!("…{tail}")), from_installed }
        }
        None => KeyStatus { saved: false, hint: None, from_installed: false },
    })
}

// ---- che cosa vede Jev ----

/// Richiesta per Jev: le domande per id, ciascuna con le sue risposte.
pub fn questions_json(questions: &[Question]) -> Value {
    let mut map = Map::new();
    for q in questions {
        let criteria = match q.kind {
            Kind::Choice => Value::Object(
                q.answers
                    .iter()
                    .map(|a| {
                        let d = if a.description.is_empty() { Value::Null } else { Value::String(a.description.clone()) };
                        (a.label.clone(), d)
                    })
                    .collect(),
            ),
            Kind::Noul => {
                let desc = |i: usize, fallback: &str| {
                    q.answers.get(i).map(|a| a.description.clone()).filter(|d| !d.is_empty()).unwrap_or(fallback.into())
                };
                json!({ "true": desc(0, "Sì"), "false": desc(1, "No") })
            }
            Kind::Score => Value::Array(levels(q).into_iter().map(Value::String).collect()),
        };
        let kind = match q.kind {
            Kind::Choice => "choice",
            Kind::Noul => "noul",
            Kind::Score => "score",
        };
        map.insert(wire_id(q), json!({ "type": kind, "instructions": q.instructions, "criteria": criteria }));
    }
    Value::Object(map)
}

/// I gradini di un punteggio come li legge Jev, dal primo all'ultimo.
fn levels(q: &Question) -> Vec<String> {
    q.answers
        .iter()
        .map(|a| if a.description.is_empty() { a.label.clone() } else { format!("{}: {}", a.label, a.description) })
        .collect()
}

/// Il messaggio come lo legge Jev.
pub fn state_text(m: &Incoming, who: Sender) -> String {
    let person = |(name, addr): &(String, String)| {
        if name.trim().is_empty() { addr.clone() } else { format!("{} <{addr}>", name.trim()) }
    };
    let mut s = format!("Da: {}", person(&m.from));
    let notes: Vec<&str> = [
        (who.colleague, "un collega: scrive dallo stesso dominio della mia casella"),
        (who.contact, "è nella rubrica"),
    ]
    .into_iter()
    .filter_map(|(on, note)| on.then_some(note))
    .collect();
    if !notes.is_empty() {
        s.push_str(&format!(" ({})", notes.join("; ")));
    }
    s.push('\n');
    if !m.recipients.is_empty() {
        let shown: Vec<String> = m.recipients.iter().take(10).map(person).collect();
        let more = m.recipients.len().saturating_sub(shown.len());
        s.push_str(&format!("A: {}{}\n", shown.join(", "), if more > 0 { format!(" e altri {more}") } else { String::new() }));
    }
    s.push_str(&format!("Oggetto: {}\n", if m.subject.is_empty() { "(senza oggetto)" } else { m.subject.as_str() }));
    s.push_str(&format!("Allegati: {}\n", if m.has_attachments { "sì" } else { "no" }));
    if m.automated {
        s.push_str("Mandato da un programma (newsletter, avviso automatico o simili)\n");
    }
    s.push_str("\nTesto:\n");
    s.push_str(&body_text(&m.text));
    s
}

/// Il testo nuovo del messaggio: senza le righe citate e senza la conversazione
/// sotto «Il giorno … ha scritto:». Se così resta quasi niente (un inoltro senza
/// parole, un «Ok») si tiene tutto. Al massimo `MAX_BODY` caratteri.
pub(crate) fn body_text(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut fresh: Vec<&str> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        if t.starts_with('>') {
            continue;
        }
        if separator(t, lines.get(i + 1).map(|l| l.trim()).unwrap_or("")) {
            break;
        }
        fresh.push(line.trim_end());
    }
    let joined = squeeze(&fresh);
    let chosen = if joined.chars().filter(|c| !c.is_whitespace()).count() < 15 { squeeze(&lines) } else { joined };
    match chosen.char_indices().nth(MAX_BODY) {
        Some((i, _)) => format!("{}\n[… testo tagliato]", &chosen[..i]),
        None => chosen,
    }
}

/// Righe vuote ripetute ridotte a una, spazi in fondo tolti.
fn squeeze(lines: &[&str]) -> String {
    let mut out = String::new();
    let mut blank = false;
    for l in lines {
        let l = l.trim_end();
        if l.trim().is_empty() {
            blank = !out.is_empty();
            continue;
        }
        if blank {
            out.push('\n');
            blank = false;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(l);
    }
    out
}

fn separator(line: &str, next: &str) -> bool {
    let l = line.to_lowercase();
    let n = next.to_lowercase();
    l.starts_with("-----original message")
        || l.starts_with("-----messaggio originale")
        || l.starts_with("---------- forwarded message")
        || l.starts_with("---------- messaggio inoltrato")
        || (l.starts_with("il ") && l.ends_with("ha scritto:"))
        || (l.starts_with("on ") && l.ends_with("wrote:"))
        || ((l.starts_with("da:") || l.starts_with("from:"))
            && ["inviato:", "sent:", "data:", "date:", "inviato il:"].iter().any(|p| n.starts_with(p)))
}

// ---- le risposte di Jev ----

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prob {
    pub answer: String,
    pub p: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Outcome {
    pub question_id: String,
    pub question: String,
    pub kind: Kind,
    /// La risposta scelta, fra quelle della domanda.
    pub answer: Option<String>,
    /// Quanto è sicuro Jev (0–1); manca se non l'ha detto.
    pub confidence: Option<f64>,
    pub threshold: f64,
    /// Sicuro almeno quanto la soglia: le azioni della risposta valgono.
    pub sure: bool,
    /// Probabilità delle risposte, dalla più alta.
    pub probabilities: Vec<Prob>,
    /// Punteggio: la posizione sulla scala (0 = il primo gradino).
    pub score: Option<f64>,
    /// Perché manca la risposta.
    pub error: Option<String>,
}

/// La risposta che corrisponde a quello che ha scritto Jev: il nome, il
/// gradino com'era scritto nella richiesta o la sua posizione.
fn find_label(q: &Question, key: &str) -> Option<String> {
    let k = key.trim();
    if let Some(a) = q.answers.iter().find(|a| a.label == k) {
        return Some(a.label.clone());
    }
    if let Some(a) = q.answers.iter().find(|a| a.label.eq_ignore_ascii_case(k)) {
        return Some(a.label.clone());
    }
    if q.kind == Kind::Score {
        if let Some(i) = levels(q).iter().position(|l| l.eq_ignore_ascii_case(k)) {
            return Some(q.answers[i].label.clone());
        }
        if let Ok(i) = k.parse::<usize>() {
            return q.answers.get(i).map(|a| a.label.clone());
        }
    }
    None
}

fn probabilities(q: &Question, v: Option<&Value>) -> Vec<Prob> {
    let mut list: Vec<Prob> = v
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, p)| Some(Prob { answer: find_label(q, k)?, p: p.as_f64()?.clamp(0.0, 1.0) }))
                .collect()
        })
        .unwrap_or_default();
    list.sort_by(|a, b| b.p.total_cmp(&a.p));
    list
}

/// La soglia che vale per questo mittente: per chi si conosce (rubrica o
/// collega) quella della rubrica, se c'è.
fn threshold(q: &Question, known: bool) -> f64 {
    if known { q.contact_threshold.unwrap_or(q.threshold) } else { q.threshold }
}

pub fn read_outcome(q: &Question, v: Option<&Value>, known: bool) -> Outcome {
    let threshold = threshold(q, known);
    let mut o = Outcome {
        question_id: q.id.clone(),
        question: q.name.clone(),
        kind: q.kind,
        threshold,
        ..Default::default()
    };
    let Some(v) = v.filter(|v| v.is_object()) else {
        o.error = Some("Jev non ha risposto a questa domanda".into());
        return o;
    };
    let given = v.get("confidence").and_then(Value::as_f64).map(|c| c.clamp(0.0, 1.0));
    match q.kind {
        Kind::Choice => {
            o.probabilities = probabilities(q, v.get("probabilities"));
            match v.get("choice").and_then(Value::as_str) {
                Some(c) => match find_label(q, c) {
                    Some(label) => {
                        o.confidence = given.or_else(|| o.probabilities.iter().find(|p| p.answer == label).map(|p| p.p));
                        o.answer = Some(label);
                    }
                    None => o.error = Some(format!("Jev ha risposto «{c}», che non è fra le risposte")),
                },
                None => o.error = Some("Jev non ha scelto una risposta".into()),
            }
        }
        Kind::Noul => match v.get("noul").and_then(Value::as_f64) {
            Some(p) => {
                let p = p.clamp(0.0, 1.0);
                let label = |i: usize, fallback: &str| q.answers.get(i).map(|a| a.label.clone()).unwrap_or(fallback.into());
                let (yes, no) = (label(0, "Sì"), label(1, "No"));
                o.answer = Some(if p >= 0.5 { yes.clone() } else { no.clone() });
                o.confidence = given.or(Some(p.max(1.0 - p)));
                o.probabilities = vec![Prob { answer: yes, p }, Prob { answer: no, p: 1.0 - p }];
                o.probabilities.sort_by(|a, b| b.p.total_cmp(&a.p));
            }
            None => o.error = Some("Jev non ha detto se è sì o no".into()),
        },
        Kind::Score => {
            o.probabilities = probabilities(q, v.get("probabilities"));
            o.score = v.get("score").and_then(Value::as_f64);
            let by_score = o.score.filter(|_| !q.answers.is_empty()).map(|s| {
                let i = s.round().clamp(0.0, (q.answers.len() - 1) as f64) as usize;
                q.answers[i].label.clone()
            });
            match o.probabilities.first().map(|p| p.answer.clone()).or(by_score) {
                Some(label) => {
                    o.confidence = given.or_else(|| o.probabilities.first().filter(|p| p.answer == label).map(|p| p.p));
                    o.answer = Some(label);
                }
                None => o.error = Some("Jev non ha dato un punteggio".into()),
            }
        }
    }
    o.sure = o.answer.is_some() && o.confidence.is_some_and(|c| c + 1e-9 >= threshold);
    o
}

/// Che cosa fare con un messaggio secondo le risposte sicure.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Actions {
    pub move_to: Option<String>,
    pub mark_read: bool,
    pub flag: bool,
    /// Aggiungere il messaggio ai da fare.
    pub todo: bool,
    /// Scadenza del da fare, in giorni dall'arrivo del messaggio.
    pub due_days: Option<u32>,
    /// Inizio del titolo del da fare.
    pub todo_title: Option<String>,
    /// Domande le cui risposte hanno deciso qualcosa.
    pub by: Vec<String>,
    /// Domande incerte che tengono il messaggio in Posta in arrivo.
    pub held: Vec<String>,
    /// Risposta sicura che avrebbe tolto da Posta in arrivo la mail di un
    /// collega, come «Pubblicità»: le risposte con una reazione per la rubrica
    /// non spostano mai la posta dei colleghi, che resta lì da leggere.
    pub colleague: Option<String>,
}

impl Actions {
    pub fn is_empty(&self) -> bool {
        self.move_to.is_none() && !self.mark_read && !self.flag && !self.todo
    }
}

/// Le azioni delle risposte sicure, domanda dopo domanda: la prima cartella
/// vince, la scadenza più vicina vince, l'inizio del titolo lo dà la prima.
/// Per chi è in rubrica vale la reazione più morbida della risposta, se c'è.
/// Se una domanda che trattiene il messaggio è incerta, niente spostamenti e
/// niente «letto»: la mail resta in Posta in arrivo da guardare. Lo stesso per
/// un collega a cui tocca una risposta con la reazione per la rubrica (spam,
/// pubblicità): quello che manda un collega non sparisce dalla posta in arrivo.
pub fn actions(questions: &[Question], outcomes: &[Outcome], who: Sender) -> Actions {
    let chosen = |q: &Question, o: &Outcome| -> Option<Answer> {
        o.answer.as_ref().filter(|_| o.sure).and_then(|l| q.answers.iter().find(|a| &a.label == l)).cloned()
    };
    let mut out = Actions {
        held: questions.iter().zip(outcomes).filter(|(q, o)| q.hold && !o.sure).map(|(q, _)| q.name.clone()).collect(),
        colleague: questions
            .iter()
            .zip(outcomes)
            .filter(|_| who.colleague)
            .find_map(|(q, o)| chosen(q, o).filter(|a| a.contacts.is_some()).map(|a| a.label)),
        ..Default::default()
    };
    let held = !out.held.is_empty() || out.colleague.is_some();
    // Le domande che danno solo scadenza o titolo contano se poi il da fare nasce.
    let mut todo_help: Vec<String> = Vec::new();
    for (q, o) in questions.iter().zip(outcomes) {
        let Some(a) = chosen(q, o) else {
            continue;
        };
        let mut r = a.reaction(who.known());
        if held {
            r.move_to = None;
            r.mark_read = false;
        }
        let mut used = false;
        if out.move_to.is_none() && r.move_to.is_some() {
            out.move_to = r.move_to.clone();
            used = true;
        }
        used |= (r.mark_read && !out.mark_read) || (r.flag && !out.flag) || (r.todo && !out.todo);
        out.mark_read |= r.mark_read;
        out.flag |= r.flag;
        out.todo |= r.todo;
        let mut helps = false;
        if let Some(d) = a.due_days
            && out.due_days.is_none_or(|x| d < x)
        {
            out.due_days = Some(d);
            helps = true;
        }
        if out.todo_title.is_none() && !a.todo_title.is_empty() {
            out.todo_title = Some(a.todo_title.clone());
            helps = true;
        }
        if used {
            out.by.push(q.name.clone());
        } else if helps {
            todo_help.push(q.name.clone());
        }
    }
    if out.todo {
        out.by.extend(todo_help);
    } else {
        out.due_days = None;
        out.todo_title = None;
    }
    out
}

pub struct Evaluation {
    pub outcomes: Vec<Outcome>,
    pub actions: Actions,
    pub model: String,
    pub tokens: u64,
}

fn log_entry(m: &Incoming, uid: u32, status: &str) -> JevLog {
    JevLog {
        at: Local::now().timestamp(),
        folder: INBOX.into(),
        uid,
        from_name: m.from.0.clone(),
        from_addr: m.from.1.clone(),
        subject: m.subject.clone(),
        status: status.into(),
        outcomes: json!([]),
        actions: json!({}),
        ..Default::default()
    }
}

fn fill(log: &mut JevLog, ev: &Evaluation) {
    log.outcomes = serde_json::to_value(&ev.outcomes).unwrap_or(json!([]));
    log.actions = serde_json::to_value(&ev.actions).unwrap_or(json!({}));
    log.model = ev.model.clone();
    log.tokens = ev.tokens;
}

// ---- nel giro delle regole ----

/// Jev durante una passata delle regole su una casella.
pub struct PassJev {
    key: String,
    account: String,
    questions: Vec<Question>,
    /// Chiave rifiutata o credito finito: gli altri messaggi non si mandano.
    broken: Option<String>,
    pub logged: bool,
}

impl PassJev {
    /// `None` se la casella non ha domande accese o manca la chiave.
    pub fn start(state: &AppState, acc: &Account) -> Option<Self> {
        let questions = state.jev.enabled(&acc.id);
        if questions.is_empty() {
            return None;
        }
        match key() {
            Ok(Some(key)) => Some(Self { key, account: acc.id.clone(), questions, broken: None, logged: false }),
            Ok(None) => None,
            Err(e) => {
                eprintln!("jev: {e:#}");
                None
            }
        }
    }
}

/// Le domande su un messaggio appena arrivato: le azioni da unire a quelle
/// delle regole e il risultato, da completare con l'esito delle azioni.
pub async fn on_arrival(state: &AppState, pass: &mut PassJev, m: &Incoming, who: Sender, uid: u32) -> (Actions, JevLog) {
    let mut log = log_entry(m, uid, "live");
    if let Some(why) = &pass.broken {
        log.errors.push(format!("Non chiesto a Jev: {why}"));
        return (Actions::default(), log);
    }
    match state.jev.evaluate(&pass.key, &pass.questions, m, who).await {
        Ok(ev) => {
            fill(&mut log, &ev);
            note_asked(state, &pass.account, uid);
            (ev.actions, log)
        }
        Err(f) => {
            let text = f.text();
            if f.fatal() {
                pass.broken = Some(text.clone());
            }
            log.errors.push(format!("Jev non ha risposto: {text}"));
            (Actions::default(), log)
        }
    }
}

// ---- prove e applicazione ----

/// Segna il messaggio di Posta in arrivo come già chiesto a Jev: né il giro
/// sulla posta in arrivo né una prova lo richiedono più.
fn note_asked(state: &AppState, account: &str, uid: u32) {
    let marked = state
        .store
        .uidvalidity(account, INBOX)
        .and_then(|v| v.map_or(Ok(()), |v| state.store.mark_jev_asked(account, v, uid)));
    if let Err(e) = marked {
        eprintln!("jev: messaggio {uid} non segnato come chiesto: {e:#}");
    }
}

/// Gli ultimi `limit` messaggi di Posta in arrivo che Jev non ha ancora visto.
fn not_asked(state: &AppState, account: &str, limit: u32) -> Result<(Vec<crate::store::Summary>, bool)> {
    const PAGE: u32 = 200;
    let asked = match state.store.uidvalidity(account, INBOX)? {
        Some(v) => state.store.jev_asked(account, v)?,
        None => HashSet::new(),
    };
    let (mut out, mut any) = (Vec::new(), false);
    let mut offset = 0;
    loop {
        let page = state.store.list(account, INBOX, PAGE, offset)?;
        any |= !page.is_empty();
        let full = page.len() == PAGE as usize;
        out.extend(page.into_iter().filter(|s| !asked.contains(&s.uid)));
        if out.len() >= limit as usize || !full {
            out.truncate(limit as usize);
            return Ok((out, any));
        }
        offset += PAGE;
    }
}

/// Le domande sugli ultimi `limit` messaggi di Posta in arrivo che Jev non ha
/// ancora visto, senza toccarli. I risultati restano da applicare.
pub async fn try_inbox(app: &AppHandle, state: &AppState, acc: &Account, questions: &[Question], limit: u32) -> Result<Vec<JevLog>> {
    if questions.is_empty() {
        bail!("Non c'è nessuna domanda da provare");
    }
    let key = key()?.context("Manca la chiave di TypeSafe: aggiungila nella sezione Jev")?;
    let (list, any) = not_asked(state, &acc.id, limit.clamp(1, MAX_TRIAL))?;
    if list.is_empty() {
        if any {
            bail!("Jev ha già visto tutti i messaggi di Posta in arrivo: quelli rimasti sono gli incerti");
        }
        bail!("In Posta in arrivo non ci sono messaggi da provare");
    }
    let contacts: HashSet<String> = state.store.address_book(&acc.id)?.into_iter().map(|c| c.address).collect();
    let mut out = Vec::new();
    for s in list {
        let raw = match cmd::load_raw(state, acc, INBOX, s.uid).await {
            Ok(raw) => raw,
            Err(e) => {
                eprintln!("jev: messaggio {} di {} non letto: {e:#}", s.uid, acc.email);
                continue;
            }
        };
        let Ok(m) = rules::incoming(&raw) else { continue };
        let mut log = log_entry(&m, s.uid, "trial");
        let who = Sender::new(&m.from.1, &acc.email, &contacts);
        match state.jev.evaluate(&key, questions, &m, who).await {
            Ok(ev) => {
                fill(&mut log, &ev);
                note_asked(state, &acc.id, s.uid);
            }
            Err(f) if f.fatal() && out.is_empty() => bail!("{}", capitalize(&f.text())),
            Err(f) => {
                let fatal = f.fatal();
                log.errors.push(format!("Jev non ha risposto: {}", f.text()));
                if fatal {
                    log.id = state.store.add_jev_log(&acc.id, &log)?;
                    out.push(log);
                    break;
                }
            }
        }
        log.id = state.store.add_jev_log(&acc.id, &log)?;
        out.push(log);
    }
    let _ = app.emit("jev-log", json!({ "accountId": acc.id }));
    Ok(out)
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Applica i risultati di una prova: le azioni partono adesso.
pub async fn apply(app: &AppHandle, state: &AppState, acc: &Account, ids: &[i64]) -> Result<Vec<JevLog>> {
    let _turn = state.rules.turn.lock().await;
    let displays: BTreeMap<String, String> =
        state.store.folders(&acc.id)?.into_iter().map(|f| (f.name, f.display)).collect();
    let junk = state.store.folder_with_role(&acc.id, "junk")?;
    let mut touched = BTreeSet::from([INBOX.to_string()]);
    let mut made_todo = false;
    let mut out = Vec::new();
    for &id in ids {
        let Some(entry) = state.store.jev_entry(&acc.id, id)? else { continue };
        if entry.status != "trial" || entry.folder != INBOX {
            continue;
        }
        let actions: Actions = serde_json::from_value(entry.actions.clone()).unwrap_or_default();
        if actions.is_empty() {
            continue;
        }
        let (mut done, mut errors) = (Vec::new(), Vec::new());
        match state.store.summary(&acc.id, INBOX, entry.uid)? {
            None => errors.push("Il messaggio non è più in Posta in arrivo".to_string()),
            Some(s) => {
                // Il testo per il da fare va letto prima di spostare il messaggio.
                let mail = if actions.todo {
                    match cmd::load_raw(state, acc, INBOX, entry.uid).await.and_then(|raw| rules::incoming(&raw)) {
                        Ok(m) => Some(m),
                        Err(e) => {
                            errors.push(format!("Non aggiunto ai da fare: {e:#}"));
                            None
                        }
                    }
                } else {
                    None
                };
                let (mut now_in, mut now_uid) = (INBOX.to_string(), entry.uid);
                let mut step = |r: Result<()>, ok: String, ko: &str| match r {
                    Ok(()) => {
                        done.push(ok);
                        true
                    }
                    Err(e) => {
                        errors.push(format!("{ko}: {e:#}"));
                        false
                    }
                };
                if actions.mark_read && !s.seen {
                    step(rules::set_flag(state, acc, entry.uid, Flag::Seen).await, "Segnato come letto".into(), "Non segnato come letto");
                }
                if actions.flag && !s.flagged {
                    step(rules::set_flag(state, acc, entry.uid, Flag::Flagged).await, "Contrassegnato".into(), "Non contrassegnato");
                }
                if let Some(dest) = &actions.move_to {
                    let display = displays.get(dest).cloned().unwrap_or_else(|| dest.clone());
                    if step(
                        rules::move_message(state, acc, entry.uid, dest).await,
                        format!("Spostato in «{display}»"),
                        &format!("Non spostato in «{display}»"),
                    ) {
                        (now_in, now_uid) = (dest.clone(), 0);
                    }
                    touched.insert(dest.clone());
                }
                if let Some(m) = mail.filter(|_| junk.as_deref() != Some(now_in.as_str())) {
                    match todos::from_mail(
                        state,
                        &acc.id,
                        &m,
                        &now_in,
                        now_uid,
                        actions.todo_title.as_deref(),
                        actions.due_days,
                        "jev",
                    ) {
                        Ok(Some(t)) => {
                            made_todo = true;
                            let when = t.due.as_deref().map(|d| format!(", entro il {}", todos::short_date(d))).unwrap_or_default();
                            done.push(format!("Aggiunto ai da fare: «{}»{when}", t.title));
                        }
                        Ok(None) => done.push("C'era già un da fare aperto per questa mail".into()),
                        Err(e) => errors.push(format!("Non aggiunto ai da fare: {e:#}")),
                    }
                }
            }
        }
        state.store.jev_applied(&acc.id, id, &done, &errors)?;
        if let Some(updated) = state.store.jev_entry(&acc.id, id)? {
            out.push(updated);
        }
    }
    if touched.len() > 1 {
        let _: Result<bool> = async { with_imap!(state, acc, |c| imap::refresh_counts(c, &state.store, &acc.id, INBOX)) }.await;
    }
    for folder in &touched {
        sync::emit_updated(app, &acc.id, folder);
    }
    let _ = app.emit("jev-log", json!({ "accountId": acc.id }));
    if made_todo {
        todos::changed(app, &acc.id);
    }
    Ok(out)
}

// ---- prova della chiave ----

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyTest {
    pub model: String,
    pub tokens: u64,
    pub millis: u64,
    /// La risposta alla domanda di prova, come «Sì, sicuro al 97%».
    pub answer: String,
}

/// Una domanda vera su un messaggio inventato: costa pochi token.
pub async fn test_key(state: &AppState) -> Result<KeyTest> {
    let key = key()?.context("Manca la chiave di TypeSafe")?;
    let q = Question {
        id: "prova".into(),
        name: "Prova".into(),
        enabled: true,
        kind: Kind::Noul,
        instructions: "Il messaggio chiede un preventivo?".into(),
        answers: vec![Answer { label: "Sì".into(), ..Default::default() }, Answer { label: "No".into(), ..Default::default() }],
        threshold: 0.75,
        contact_threshold: None,
        hold: false,
    };
    let m = Incoming {
        from: ("Mario Rossi".into(), "mario.rossi@esempio.it".into()),
        subject: "Divano angolare".into(),
        text: "Buongiorno, vorrei sapere quanto costa un divano angolare in tessuto grigio. Grazie".into(),
        ..Default::default()
    };
    let started = std::time::Instant::now();
    let ev = state
        .jev
        .evaluate(&key, std::slice::from_ref(&q), &m, Sender::default())
        .await
        .map_err(|f| anyhow!("{}", capitalize(&f.text())))?;
    let o = &ev.outcomes[0];
    let answer = match (&o.answer, o.confidence) {
        (Some(a), Some(c)) => format!("{a}, sicuro al {}%", (c * 100.0).round()),
        (Some(a), None) => a.clone(),
        _ => o.error.clone().unwrap_or_else(|| "nessuna risposta".into()),
    };
    Ok(KeyTest { model: ev.model, tokens: ev.tokens, millis: started.elapsed().as_millis() as u64, answer })
}

#[cfg(test)]
mod tests;
