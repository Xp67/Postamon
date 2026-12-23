//! Archivio locale SQLite: cartelle, intestazioni dei messaggi e messaggi
//! scaricati. Serve a mostrare subito la posta senza aspettare il server.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub struct Store {
    conn: Mutex<Connection>,
}

/// Cartella come la descrive il server, pronta per l'archivio.
#[derive(Clone, Debug)]
pub struct FolderInfo {
    pub name: String,
    pub display: String,
    pub role: Option<&'static str>,
    pub depth: u32,
    pub selectable: bool,
    pub position: i64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub name: String,
    pub display: String,
    pub role: Option<String>,
    pub depth: u32,
    pub selectable: bool,
    pub unseen: u32,
    pub total: u32,
}

/// Intestazione di un messaggio letta dal server.
#[derive(Clone, Debug, Default)]
pub struct HeaderRow {
    pub uid: u32,
    pub message_id: String,
    pub subject: String,
    pub from_name: String,
    pub from_addr: String,
    pub to: String,
    pub cc: String,
    pub date: i64,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub has_attachments: bool,
    pub size: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub uid: u32,
    pub subject: String,
    pub from_name: String,
    pub from_addr: String,
    pub to: String,
    pub date: i64,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub has_attachments: bool,
    pub preview: String,
    pub size: u32,
}

/// Contatto della rubrica di una casella.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Contact {
    pub id: i64,
    /// Sempre in minuscolo: è la chiave con cui si riconoscono i mittenti.
    pub address: String,
    pub name: String,
    pub company: String,
    pub phone: String,
    pub notes: String,
    /// Quando è entrato in rubrica, in secondi.
    pub created: i64,
    /// Il dominio è di un'azienda, non di un servizio di posta comune.
    pub business: bool,
}

/// Scheda di un'azienda della rubrica. Le persone ci sono legate dal nome
/// scritto nel loro campo "Azienda" (senza badare a maiuscole e minuscole).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Company {
    pub id: i64,
    pub name: String,
    pub vat: String,
    pub phone: String,
    pub address: String,
    pub website: String,
    pub notes: String,
}

/// Scheda da salvare. Senza `id` l'azienda non ha ancora una scheda:
/// `previous_name` è il nome che hanno oggi le sue persone.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanyInput {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub previous_name: String,
    pub name: String,
    #[serde(default)]
    pub vat: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub website: String,
    #[serde(default)]
    pub notes: String,
}

/// Scheda appena salvata e quante persone hanno preso il nome nuovo.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedCompany {
    pub company: Company,
    pub contacts_renamed: usize,
}

/// Contatto appena salvato e quanti colleghi dello stesso dominio hanno
/// preso la sua azienda.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedContact {
    pub contact: Contact,
    pub company_shared: usize,
}

/// Esito di un'importazione nella rubrica.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    /// Contatti nuovi.
    pub added: usize,
    /// Contatti che c'erano già e a cui l'importazione ha riempito campi vuoti.
    pub completed: usize,
    /// Indirizzi non validi, lasciati fuori.
    pub skipped: usize,
}

/// Domini di posta di uso comune (e di PEC): chi li usa non dice niente della
/// sua azienda, quindi non legano fra loro i contatti.
const PUBLIC_DOMAINS: &[&str] = &[
    "gmail.com", "googlemail.com", "outlook.com", "outlook.it", "hotmail.com", "hotmail.it", "live.com", "live.it",
    "msn.com", "yahoo.com", "yahoo.it", "ymail.com", "icloud.com", "me.com", "mac.com", "aol.com", "gmx.com",
    "gmx.it", "gmx.net", "mail.com", "proton.me", "protonmail.com", "libero.it", "virgilio.it", "tiscali.it",
    "alice.it", "tim.it", "tin.it", "email.it", "inwind.it", "iol.it", "fastwebnet.it", "vodafone.it", "teletu.it",
    "katamail.com", "poste.it", "pec.it", "legalmail.it", "arubapec.it", "pec.aruba.it", "postacert.it",
    "postecert.it", "pecditta.com", "sicurezzapostale.it", "cert.legalmail.it",
];

/// Dominio dell'indirizzo, se è di un'azienda e non di un servizio di posta comune.
fn business_domain(address: &str) -> Option<&str> {
    let domain = address.rsplit_once('@')?.1;
    (domain.contains('.') && !PUBLIC_DOMAINS.contains(&domain)).then_some(domain)
}

/// Modello LIKE per "qualunque indirizzo di questo dominio".
fn domain_pattern(domain: &str) -> String {
    format!("%@{}", domain.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
}

/// Contatto da salvare: nuovo se `id` manca.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactInput {
    #[serde(default)]
    pub id: Option<i64>,
    pub address: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub company: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub notes: String,
}

/// Stato dei flag di un messaggio sul server.
/// Quello che le regole hanno fatto con un messaggio arrivato.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleLog {
    pub id: i64,
    pub at: i64,
    pub from_name: String,
    pub from_addr: String,
    pub subject: String,
    /// Regole che valevano per il messaggio, e la risposta automatica se è partita.
    pub rules: Vec<String>,
    pub done: Vec<String>,
    pub errors: Vec<String>,
}

pub struct FlagRow {
    pub uid: u32,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
}

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
CREATE TABLE IF NOT EXISTS folders (
    account     TEXT NOT NULL,
    name        TEXT NOT NULL,
    display     TEXT NOT NULL,
    role        TEXT,
    depth       INTEGER NOT NULL DEFAULT 0,
    selectable  INTEGER NOT NULL DEFAULT 1,
    position    INTEGER NOT NULL DEFAULT 0,
    uidvalidity INTEGER,
    unseen      INTEGER NOT NULL DEFAULT 0,
    total       INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account, name)
);
CREATE TABLE IF NOT EXISTS messages (
    account         TEXT NOT NULL,
    folder          TEXT NOT NULL,
    uid             INTEGER NOT NULL,
    message_id      TEXT NOT NULL DEFAULT '',
    subject         TEXT NOT NULL DEFAULT '',
    from_name       TEXT NOT NULL DEFAULT '',
    from_addr       TEXT NOT NULL DEFAULT '',
    to_list         TEXT NOT NULL DEFAULT '',
    cc_list         TEXT NOT NULL DEFAULT '',
    date            INTEGER NOT NULL DEFAULT 0,
    seen            INTEGER NOT NULL DEFAULT 0,
    flagged         INTEGER NOT NULL DEFAULT 0,
    answered        INTEGER NOT NULL DEFAULT 0,
    has_attachments INTEGER NOT NULL DEFAULT 0,
    size            INTEGER NOT NULL DEFAULT 0,
    preview         TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (account, folder, uid)
);
CREATE INDEX IF NOT EXISTS messages_by_date ON messages (account, folder, date DESC);
CREATE TABLE IF NOT EXISTS bodies (
    account TEXT NOT NULL,
    folder  TEXT NOT NULL,
    uid     INTEGER NOT NULL,
    raw     BLOB NOT NULL,
    PRIMARY KEY (account, folder, uid)
);
CREATE TABLE IF NOT EXISTS trusted_senders (address TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS contacts (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    address TEXT NOT NULL,
    name    TEXT NOT NULL DEFAULT '',
    company TEXT NOT NULL DEFAULT '',
    phone   TEXT NOT NULL DEFAULT '',
    notes   TEXT NOT NULL DEFAULT '',
    created INTEGER NOT NULL DEFAULT 0,
    UNIQUE (account, address)
);
CREATE TABLE IF NOT EXISTS companies (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    name    TEXT NOT NULL COLLATE NOCASE,
    vat     TEXT NOT NULL DEFAULT '',
    phone   TEXT NOT NULL DEFAULT '',
    address TEXT NOT NULL DEFAULT '',
    website TEXT NOT NULL DEFAULT '',
    notes   TEXT NOT NULL DEFAULT '',
    UNIQUE (account, name)
);
CREATE TABLE IF NOT EXISTS rule_marks (
    account     TEXT PRIMARY KEY,
    uidvalidity INTEGER NOT NULL,
    uid         INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS rule_log (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    account   TEXT NOT NULL,
    at        INTEGER NOT NULL,
    from_name TEXT NOT NULL DEFAULT '',
    from_addr TEXT NOT NULL DEFAULT '',
    subject   TEXT NOT NULL DEFAULT '',
    rules     TEXT NOT NULL DEFAULT '',
    done      TEXT NOT NULL DEFAULT '',
    errors    TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS rule_log_by_account ON rule_log (account, id DESC);
CREATE TABLE IF NOT EXISTS auto_replies_sent (
    account TEXT NOT NULL,
    reply   TEXT NOT NULL,
    address TEXT NOT NULL,
    at      INTEGER NOT NULL,
    PRIMARY KEY (account, reply, address)
);
CREATE TABLE IF NOT EXISTS jev_log (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    account   TEXT NOT NULL,
    at        INTEGER NOT NULL,
    folder    TEXT NOT NULL DEFAULT '',
    uid       INTEGER NOT NULL DEFAULT 0,
    from_name TEXT NOT NULL DEFAULT '',
    from_addr TEXT NOT NULL DEFAULT '',
    subject   TEXT NOT NULL DEFAULT '',
    status    TEXT NOT NULL DEFAULT 'live',
    outcomes  TEXT NOT NULL DEFAULT '[]',
    actions   TEXT NOT NULL DEFAULT '{}',
    done      TEXT NOT NULL DEFAULT '',
    errors    TEXT NOT NULL DEFAULT '',
    model     TEXT NOT NULL DEFAULT '',
    tokens    INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS jev_log_by_account ON jev_log (account, id DESC);
CREATE TABLE IF NOT EXISTS jev_asked (
    account     TEXT NOT NULL,
    uidvalidity INTEGER NOT NULL,
    uid         INTEGER NOT NULL,
    PRIMARY KEY (account, uidvalidity, uid)
);
CREATE TABLE IF NOT EXISTS todos (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account    TEXT NOT NULL,
    title      TEXT NOT NULL,
    notes      TEXT NOT NULL DEFAULT '',
    due        TEXT,
    done       INTEGER NOT NULL DEFAULT 0,
    done_at    INTEGER,
    created_at INTEGER NOT NULL,
    source     TEXT NOT NULL DEFAULT 'manual',
    message_id TEXT NOT NULL DEFAULT '',
    folder     TEXT NOT NULL DEFAULT '',
    uid        INTEGER NOT NULL DEFAULT 0,
    from_name  TEXT NOT NULL DEFAULT '',
    from_addr  TEXT NOT NULL DEFAULT '',
    subject    TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS todos_by_account ON todos (account, done, due);
";

/// Una cosa da fare. Può nascere da una mail (a mano o da Jev): allora tiene
/// mittente, oggetto e Message-ID, che la ritrova anche dopo uno spostamento.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Todo {
    pub id: i64,
    pub title: String,
    pub notes: String,
    /// Scadenza, giorno del calendario: "2026-12-02".
    pub due: Option<String>,
    pub done: bool,
    pub done_at: Option<i64>,
    pub created_at: i64,
    /// `manual` o `jev`.
    pub source: String,
    pub message_id: String,
    /// Dov'era la mail quando è nato il da fare (uid 0 se si è spostata subito).
    pub folder: String,
    pub uid: u32,
    pub from_name: String,
    pub from_addr: String,
    pub subject: String,
}

/// Quello che si cambia di un da fare.
pub struct TodoChange<'a> {
    pub title: &'a str,
    pub notes: &'a str,
    pub due: Option<&'a str>,
    pub done: bool,
}

const TODO_COLUMNS: &str =
    "id, title, notes, due, done, done_at, created_at, source, message_id, folder, uid, from_name, from_addr, subject";

fn todo_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Todo> {
    Ok(Todo {
        id: r.get(0)?,
        title: r.get(1)?,
        notes: r.get(2)?,
        due: r.get(3)?,
        done: r.get(4)?,
        done_at: r.get(5)?,
        created_at: r.get(6)?,
        source: r.get(7)?,
        message_id: r.get(8)?,
        folder: r.get(9)?,
        uid: r.get(10)?,
        from_name: r.get(11)?,
        from_addr: r.get(12)?,
        subject: r.get(13)?,
    })
}

/// Voci del registro delle regole tenute per ogni casella.
const RULE_LOG_KEEP: u32 = 300;

/// Risultati di Jev tenuti per ogni casella.
const JEV_LOG_KEEP: u32 = 500;

/// Che cosa ha risposto Jev su un messaggio e che cosa ne è seguito.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JevLog {
    pub id: i64,
    pub at: i64,
    /// Dov'era il messaggio quando Jev l'ha guardato.
    pub folder: String,
    pub uid: u32,
    pub from_name: String,
    pub from_addr: String,
    pub subject: String,
    /// `live`: posta arrivata, le azioni sono partite subito; `trial`: prova,
    /// nessuna azione; `applied`: prova applicata dopo.
    pub status: String,
    /// Le risposte di Jev, domanda per domanda (`jev::Outcome`).
    pub outcomes: serde_json::Value,
    /// Che cosa fare con il messaggio secondo le risposte sicure (`jev::Actions`).
    pub actions: serde_json::Value,
    pub done: Vec<String>,
    pub errors: Vec<String>,
    pub model: String,
    /// Token mandati a TypeSafe: si pagano solo quelli.
    pub tokens: u64,
}

const JEV_COLUMNS: &str =
    "id, at, folder, uid, from_name, from_addr, subject, status, outcomes, actions, done, errors, model, tokens";

fn jev_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<JevLog> {
    let lines = |s: String| -> Vec<String> { s.lines().map(str::to_string).collect() };
    let json = |s: String| serde_json::from_str(&s).unwrap_or(serde_json::Value::Null);
    Ok(JevLog {
        id: r.get(0)?,
        at: r.get(1)?,
        folder: r.get(2)?,
        uid: r.get(3)?,
        from_name: r.get(4)?,
        from_addr: r.get(5)?,
        subject: r.get(6)?,
        status: r.get(7)?,
        outcomes: json(r.get(8)?),
        actions: json(r.get(9)?),
        done: lines(r.get(10)?),
        errors: lines(r.get(11)?),
        model: r.get(12)?,
        tokens: r.get::<_, i64>(13)?.max(0) as u64,
    })
}

const CONTACT_COLUMNS: &str = "id, address, name, company, phone, notes, created";

fn contact_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Contact> {
    let address: String = r.get(1)?;
    Ok(Contact {
        id: r.get(0)?,
        business: business_domain(&address).is_some(),
        address,
        name: r.get(2)?,
        company: r.get(3)?,
        phone: r.get(4)?,
        notes: r.get(5)?,
        created: r.get(6)?,
    })
}

const COMPANY_COLUMNS: &str = "id, name, vat, phone, address, website, notes";

fn company_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Company> {
    Ok(Company {
        id: r.get(0)?,
        name: r.get(1)?,
        vat: r.get(2)?,
        phone: r.get(3)?,
        address: r.get(4)?,
        website: r.get(5)?,
        notes: r.get(6)?,
    })
}

const SUMMARY_COLUMNS: &str = "uid, subject, from_name, from_addr, to_list, date, seen, flagged, answered, \
     has_attachments, preview, size";

fn summary_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Summary> {
    summary_at(r, 0)
}

/// `SUMMARY_COLUMNS` a partire dalla colonna `at`.
fn summary_at(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Summary> {
    Ok(Summary {
        uid: r.get(at)?,
        subject: r.get(at + 1)?,
        from_name: r.get(at + 2)?,
        from_addr: r.get(at + 3)?,
        to: r.get(at + 4)?,
        date: r.get(at + 5)?,
        seen: r.get(at + 6)?,
        flagged: r.get(at + 7)?,
        answered: r.get(at + 8)?,
        has_attachments: r.get(at + 9)?,
        preview: r.get(at + 10)?,
        size: r.get(at + 11)?,
    })
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    #[cfg(test)]
    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    // ---- cartelle ----

    pub fn replace_folders(&self, account: &str, folders: &[FolderInfo]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for f in folders {
            tx.execute(
                "INSERT INTO folders (account, name, display, role, depth, selectable, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (account, name) DO UPDATE SET display = excluded.display,
                    role = excluded.role, depth = excluded.depth,
                    selectable = excluded.selectable, position = excluded.position",
                params![account, f.name, f.display, f.role, f.depth, f.selectable, f.position],
            )?;
        }
        let keep: HashSet<&str> = folders.iter().map(|f| f.name.as_str()).collect();
        let existing: Vec<String> = tx
            .prepare("SELECT name FROM folders WHERE account = ?1")?
            .query_map([account], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for name in existing.iter().filter(|n| !keep.contains(n.as_str())) {
            for table in ["folders", "messages", "bodies"] {
                let column = if table == "folders" { "name" } else { "folder" };
                tx.execute(
                    &format!("DELETE FROM {table} WHERE account = ?1 AND {column} = ?2"),
                    params![account, name],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn folders(&self, account: &str) -> Result<Vec<Folder>> {
        let db = self.db();
        let mut stmt = db.prepare(
            "SELECT name, display, role, depth, selectable, unseen, total FROM folders
             WHERE account = ?1
             ORDER BY position, replace(replace(name, '.', char(1)), '/', char(1)) COLLATE NOCASE",
        )?;
        let rows = stmt
            .query_map([account], |r| {
                Ok(Folder {
                    name: r.get(0)?,
                    display: r.get(1)?,
                    role: r.get(2)?,
                    depth: r.get(3)?,
                    selectable: r.get(4)?,
                    unseen: r.get(5)?,
                    total: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Nome della cartella con un certo ruolo ("sent", "trash", ...).
    pub fn folder_with_role(&self, account: &str, role: &str) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row(
                "SELECT name FROM folders WHERE account = ?1 AND role = ?2 AND selectable = 1
                 ORDER BY depth, name LIMIT 1",
                params![account, role],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn folder_role(&self, account: &str, folder: &str) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row(
                "SELECT role FROM folders WHERE account = ?1 AND name = ?2",
                params![account, folder],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Aggiorna i contatori; restituisce true se sono cambiati.
    pub fn set_counts(&self, account: &str, folder: &str, unseen: u32, total: u32) -> Result<bool> {
        let n = self.db().execute(
            "UPDATE folders SET unseen = ?3, total = ?4
             WHERE account = ?1 AND name = ?2 AND (unseen != ?3 OR total != ?4)",
            params![account, folder, unseen, total],
        )?;
        Ok(n > 0)
    }

    pub fn adjust_unseen(&self, account: &str, folder: &str, delta: i64) -> Result<()> {
        self.db().execute(
            "UPDATE folders SET unseen = MAX(0, unseen + ?3) WHERE account = ?1 AND name = ?2",
            params![account, folder, delta],
        )?;
        Ok(())
    }

    pub fn uidvalidity(&self, account: &str, folder: &str) -> Result<Option<u32>> {
        Ok(self
            .db()
            .query_row(
                "SELECT uidvalidity FROM folders WHERE account = ?1 AND name = ?2",
                params![account, folder],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Il server ha rinumerato la cartella: si butta la copia locale e si riparte.
    pub fn reset_folder(&self, account: &str, folder: &str, uidvalidity: u32) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM messages WHERE account = ?1 AND folder = ?2", params![account, folder])?;
        tx.execute("DELETE FROM bodies WHERE account = ?1 AND folder = ?2", params![account, folder])?;
        tx.execute(
            "UPDATE folders SET uidvalidity = ?3 WHERE account = ?1 AND name = ?2",
            params![account, folder, uidvalidity],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn clear_folder(&self, account: &str, folder: &str) -> Result<bool> {
        let db = self.db();
        let n = db.execute("DELETE FROM messages WHERE account = ?1 AND folder = ?2", params![account, folder])?;
        db.execute("DELETE FROM bodies WHERE account = ?1 AND folder = ?2", params![account, folder])?;
        Ok(n > 0)
    }

    // ---- messaggi ----

    pub fn max_uid(&self, account: &str, folder: &str) -> Result<Option<u32>> {
        Ok(self.db().query_row(
            "SELECT MAX(uid) FROM messages WHERE account = ?1 AND folder = ?2",
            params![account, folder],
            |r| r.get(0),
        )?)
    }

    pub fn min_uid(&self, account: &str, folder: &str) -> Result<Option<u32>> {
        Ok(self.db().query_row(
            "SELECT MIN(uid) FROM messages WHERE account = ?1 AND folder = ?2",
            params![account, folder],
            |r| r.get(0),
        )?)
    }

    pub fn count(&self, account: &str, folder: &str) -> Result<u32> {
        Ok(self.db().query_row(
            "SELECT COUNT(*) FROM messages WHERE account = ?1 AND folder = ?2",
            params![account, folder],
            |r| r.get(0),
        )?)
    }

    pub fn insert_headers(&self, account: &str, folder: &str, rows: &[HeaderRow]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO messages (account, folder, uid, message_id, subject, from_name, from_addr,
                    to_list, cc_list, date, seen, flagged, answered, has_attachments, size)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                 ON CONFLICT (account, folder, uid) DO UPDATE SET seen = excluded.seen,
                    flagged = excluded.flagged, answered = excluded.answered",
            )?;
            for m in rows {
                stmt.execute(params![
                    account,
                    folder,
                    m.uid,
                    m.message_id,
                    m.subject,
                    m.from_name,
                    m.from_addr,
                    m.to,
                    m.cc,
                    m.date,
                    m.seen,
                    m.flagged,
                    m.answered,
                    m.has_attachments,
                    m.size
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Allinea i flag dei messaggi fra `lo` e `hi` a quelli del server e
    /// toglie quelli che sul server non ci sono più. Restituisce quante righe
    /// sono cambiate.
    pub fn sync_flags(&self, account: &str, folder: &str, lo: u32, hi: u32, flags: &[FlagRow]) -> Result<usize> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let mut changed = 0;
        {
            let mut stmt = tx.prepare(
                "UPDATE messages SET seen = ?4, flagged = ?5, answered = ?6
                 WHERE account = ?1 AND folder = ?2 AND uid = ?3
                   AND (seen != ?4 OR flagged != ?5 OR answered != ?6)",
            )?;
            for f in flags {
                changed += stmt.execute(params![account, folder, f.uid, f.seen, f.flagged, f.answered])?;
            }
        }
        let present: HashSet<u32> = flags.iter().map(|f| f.uid).collect();
        let cached: Vec<u32> = tx
            .prepare("SELECT uid FROM messages WHERE account = ?1 AND folder = ?2 AND uid BETWEEN ?3 AND ?4")?
            .query_map(params![account, folder, lo, hi], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for uid in cached.into_iter().filter(|u| !present.contains(u)) {
            tx.execute(
                "DELETE FROM messages WHERE account = ?1 AND folder = ?2 AND uid = ?3",
                params![account, folder, uid],
            )?;
            tx.execute(
                "DELETE FROM bodies WHERE account = ?1 AND folder = ?2 AND uid = ?3",
                params![account, folder, uid],
            )?;
            changed += 1;
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn list(&self, account: &str, folder: &str, limit: u32, offset: u32) -> Result<Vec<Summary>> {
        let db = self.db();
        let mut stmt = db.prepare(&format!(
            "SELECT {SUMMARY_COLUMNS} FROM messages WHERE account = ?1 AND folder = ?2
             ORDER BY date DESC, uid DESC LIMIT ?3 OFFSET ?4"
        ))?;
        let rows = stmt
            .query_map(params![account, folder, limit, offset], summary_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn summary(&self, account: &str, folder: &str, uid: u32) -> Result<Option<Summary>> {
        Ok(self
            .db()
            .query_row(
                &format!("SELECT {SUMMARY_COLUMNS} FROM messages WHERE account = ?1 AND folder = ?2 AND uid = ?3"),
                params![account, folder, uid],
                summary_from_row,
            )
            .optional()?)
    }

    /// Messaggi in archivio, i più recenti prima, come `(casella, cartella,
    /// messaggio)`. Le parole di `query` devono esserci tutte, ognuna in
    /// oggetto, mittente, destinatari o anteprima.
    pub fn search(
        &self,
        account: Option<&str>,
        folder: Option<&str>,
        query: &str,
        unread_only: bool,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<(String, String, Summary)>> {
        use rusqlite::types::Value;
        let mut sql = format!("SELECT account, folder, {SUMMARY_COLUMNS} FROM messages WHERE 1 = 1");
        let mut values: Vec<Value> = Vec::new();
        if let Some(account) = account {
            sql.push_str(" AND account = ?");
            values.push(Value::Text(account.to_string()));
        }
        if let Some(folder) = folder {
            sql.push_str(" AND folder = ?");
            values.push(Value::Text(folder.to_string()));
        }
        if unread_only {
            sql.push_str(" AND seen = 0");
        }
        for word in query.split_whitespace().take(8) {
            let pattern = format!("%{}%", word.replace(['%', '_'], ""));
            sql.push_str(
                " AND (subject LIKE ? OR from_name LIKE ? OR from_addr LIKE ? OR to_list LIKE ? \
                 OR cc_list LIKE ? OR preview LIKE ?)",
            );
            values.extend(std::iter::repeat_n(Value::Text(pattern), 6));
        }
        sql.push_str(" ORDER BY date DESC, uid DESC LIMIT ? OFFSET ?");
        values.push(Value::Integer(limit.into()));
        values.push(Value::Integer(offset.into()));
        let db = self.db();
        let mut stmt = db.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(values), |r| Ok((r.get(0)?, r.get(1)?, summary_at(r, 2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn summaries(&self, account: &str, folder: &str, uids: &[u32]) -> Result<Vec<Summary>> {
        let mut out = Vec::new();
        for &uid in uids {
            out.extend(self.summary(account, folder, uid)?);
        }
        Ok(out)
    }

    pub fn set_flag(&self, account: &str, folder: &str, uid: u32, column: Flag, on: bool) -> Result<bool> {
        let column = match column {
            Flag::Seen => "seen",
            Flag::Flagged => "flagged",
            Flag::Answered => "answered",
        };
        let n = self.db().execute(
            &format!("UPDATE messages SET {column} = ?4 WHERE account = ?1 AND folder = ?2 AND uid = ?3 AND {column} != ?4"),
            params![account, folder, uid, on],
        )?;
        Ok(n > 0)
    }

    pub fn remove_message(&self, account: &str, folder: &str, uid: u32) -> Result<()> {
        let db = self.db();
        db.execute(
            "DELETE FROM messages WHERE account = ?1 AND folder = ?2 AND uid = ?3",
            params![account, folder, uid],
        )?;
        db.execute(
            "DELETE FROM bodies WHERE account = ?1 AND folder = ?2 AND uid = ?3",
            params![account, folder, uid],
        )?;
        Ok(())
    }

    pub fn body(&self, account: &str, folder: &str, uid: u32) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db()
            .query_row(
                "SELECT raw FROM bodies WHERE account = ?1 AND folder = ?2 AND uid = ?3",
                params![account, folder, uid],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn put_body(&self, account: &str, folder: &str, uid: u32, raw: &[u8], preview: &str, has_attachments: bool) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO bodies (account, folder, uid, raw) VALUES (?1, ?2, ?3, ?4)",
            params![account, folder, uid, raw],
        )?;
        tx.execute(
            "UPDATE messages SET preview = ?4, has_attachments = ?5 WHERE account = ?1 AND folder = ?2 AND uid = ?3",
            params![account, folder, uid, preview, has_attachments],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Messaggi da leggere di una cartella in archivio: (da chi è nella rubrica
    /// della casella, da tutti gli altri).
    pub fn unread_by_contact(&self, account: &str, folder: &str) -> Result<(u32, u32)> {
        Ok(self.db().query_row(
            "SELECT COALESCE(SUM(c.address IS NOT NULL), 0), COALESCE(SUM(c.address IS NULL), 0)
             FROM messages m
             LEFT JOIN contacts c ON c.account = m.account AND c.address = lower(trim(m.from_addr))
             WHERE m.account = ?1 AND m.folder = ?2 AND m.seen = 0",
            params![account, folder],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// Messaggi recenti non ancora scaricati e non troppo grandi, da
    /// scaricare in anticipo per avere l'anteprima e l'apertura immediata.
    pub fn uids_missing_body(&self, account: &str, folder: &str, max_size: u32, limit: u32) -> Result<Vec<u32>> {
        let db = self.db();
        let mut stmt = db.prepare(
            "SELECT m.uid FROM messages m
             LEFT JOIN bodies b ON b.account = m.account AND b.folder = m.folder AND b.uid = m.uid
             WHERE m.account = ?1 AND m.folder = ?2 AND b.uid IS NULL AND m.size <= ?3
             ORDER BY m.date DESC LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(params![account, folder, max_size, limit], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Toglie la copia della posta. La rubrica resta: è scritta a mano, e se
    /// la casella torna (stesso indirizzo, stesso id) ritrova i suoi contatti.
    pub fn drop_account(&self, account: &str) -> Result<()> {
        let db = self.db();
        for table in ["folders", "messages", "bodies", "rule_marks", "rule_log", "auto_replies_sent", "jev_log", "jev_asked"] {
            db.execute(&format!("DELETE FROM {table} WHERE account = ?1"), [account])?;
        }
        Ok(())
    }

    // ---- regole ----

    /// Fin dove le regole hanno già guardato la Posta in arrivo: (uidvalidity, uid).
    pub fn rule_mark(&self, account: &str) -> Result<Option<(u32, u32)>> {
        Ok(self
            .db()
            .query_row("SELECT uidvalidity, uid FROM rule_marks WHERE account = ?1", [account], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }

    pub fn set_rule_mark(&self, account: &str, uidvalidity: u32, uid: u32) -> Result<()> {
        self.db().execute(
            "INSERT INTO rule_marks (account, uidvalidity, uid) VALUES (?1, ?2, ?3)
             ON CONFLICT (account) DO UPDATE SET uidvalidity = excluded.uidvalidity, uid = excluded.uid",
            params![account, uidvalidity, uid],
        )?;
        Ok(())
    }

    /// Messaggi in archivio dopo `after`, dal più vecchio.
    pub fn uids_after(&self, account: &str, folder: &str, after: u32, limit: u32) -> Result<Vec<u32>> {
        let db = self.db();
        let mut stmt = db.prepare(
            "SELECT uid FROM messages WHERE account = ?1 AND folder = ?2 AND uid > ?3 ORDER BY uid LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(params![account, folder, after, limit], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn add_rule_log(&self, account: &str, entry: &RuleLog) -> Result<()> {
        let db = self.db();
        db.execute(
            "INSERT INTO rule_log (account, at, from_name, from_addr, subject, rules, done, errors)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                account,
                entry.at,
                entry.from_name,
                entry.from_addr,
                entry.subject,
                entry.rules.join("\n"),
                entry.done.join("\n"),
                entry.errors.join("\n"),
            ],
        )?;
        db.execute(
            "DELETE FROM rule_log WHERE account = ?1 AND id NOT IN
             (SELECT id FROM rule_log WHERE account = ?1 ORDER BY id DESC LIMIT ?2)",
            params![account, RULE_LOG_KEEP],
        )?;
        Ok(())
    }

    /// Registro delle regole, dal più recente.
    pub fn rule_log(&self, account: &str) -> Result<Vec<RuleLog>> {
        let lines = |s: String| -> Vec<String> { s.lines().map(str::to_string).collect() };
        let db = self.db();
        let mut stmt = db.prepare(
            "SELECT id, at, from_name, from_addr, subject, rules, done, errors FROM rule_log
             WHERE account = ?1 ORDER BY id DESC",
        )?;
        let rows = stmt
            .query_map([account], |r| {
                Ok(RuleLog {
                    id: r.get(0)?,
                    at: r.get(1)?,
                    from_name: r.get(2)?,
                    from_addr: r.get(3)?,
                    subject: r.get(4)?,
                    rules: lines(r.get(5)?),
                    done: lines(r.get(6)?),
                    errors: lines(r.get(7)?),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    // ---- risultati di Jev ----

    /// Aggiunge un risultato e restituisce il suo numero.
    pub fn add_jev_log(&self, account: &str, e: &JevLog) -> Result<i64> {
        let db = self.db();
        db.execute(
            "INSERT INTO jev_log (account, at, folder, uid, from_name, from_addr, subject, status, outcomes, actions,
                                  done, errors, model, tokens)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                account,
                e.at,
                e.folder,
                e.uid,
                e.from_name,
                e.from_addr,
                e.subject,
                e.status,
                e.outcomes.to_string(),
                e.actions.to_string(),
                e.done.join("\n"),
                e.errors.join("\n"),
                e.model,
                e.tokens as i64,
            ],
        )?;
        let id = db.last_insert_rowid();
        db.execute(
            "DELETE FROM jev_log WHERE account = ?1 AND id NOT IN
             (SELECT id FROM jev_log WHERE account = ?1 ORDER BY id DESC LIMIT ?2)",
            params![account, JEV_LOG_KEEP],
        )?;
        Ok(id)
    }

    /// Risultati di Jev, dal più recente.
    pub fn jev_log(&self, account: &str) -> Result<Vec<JevLog>> {
        let db = self.db();
        let mut stmt = db.prepare(&format!("SELECT {JEV_COLUMNS} FROM jev_log WHERE account = ?1 ORDER BY id DESC"))?;
        let rows = stmt.query_map([account], jev_from_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn jev_entry(&self, account: &str, id: i64) -> Result<Option<JevLog>> {
        Ok(self
            .db()
            .query_row(&format!("SELECT {JEV_COLUMNS} FROM jev_log WHERE account = ?1 AND id = ?2"), params![account, id], jev_from_row)
            .optional()?)
    }

    /// Una prova applicata: le azioni sono partite adesso.
    pub fn jev_applied(&self, account: &str, id: i64, done: &[String], errors: &[String]) -> Result<()> {
        self.db().execute(
            "UPDATE jev_log SET status = 'applied', done = ?3, errors = ?4 WHERE account = ?1 AND id = ?2",
            params![account, id, done.join("\n"), errors.join("\n")],
        )?;
        Ok(())
    }

    /// Svuota i risultati. I messaggi già chiesti restano segnati: Jev non li
    /// richiede comunque.
    pub fn clear_jev_log(&self, account: &str) -> Result<()> {
        self.db().execute("DELETE FROM jev_log WHERE account = ?1", [account])?;
        Ok(())
    }

    /// Un messaggio di Posta in arrivo a cui Jev ha già risposto. I segni di una
    /// numerazione vecchia (cartella rinumerata dal server) si buttano.
    pub fn mark_jev_asked(&self, account: &str, uidvalidity: u32, uid: u32) -> Result<()> {
        let db = self.db();
        db.execute(
            "INSERT OR IGNORE INTO jev_asked (account, uidvalidity, uid) VALUES (?1, ?2, ?3)",
            params![account, uidvalidity, uid],
        )?;
        db.execute("DELETE FROM jev_asked WHERE account = ?1 AND uidvalidity != ?2", params![account, uidvalidity])?;
        Ok(())
    }

    pub fn jev_asked(&self, account: &str, uidvalidity: u32) -> Result<HashSet<u32>> {
        let db = self.db();
        let mut stmt = db.prepare("SELECT uid FROM jev_asked WHERE account = ?1 AND uidvalidity = ?2")?;
        let rows = stmt.query_map(params![account, uidvalidity], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    // ---- da fare ----

    pub fn add_todo(&self, account: &str, t: &Todo) -> Result<i64> {
        let db = self.db();
        db.execute(
            "INSERT INTO todos (account, title, notes, due, done, done_at, created_at, source, message_id, folder, uid,
                                from_name, from_addr, subject)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                account,
                t.title,
                t.notes,
                t.due,
                t.done,
                t.done_at,
                t.created_at,
                t.source,
                t.message_id,
                t.folder,
                t.uid,
                t.from_name,
                t.from_addr,
                t.subject,
            ],
        )?;
        Ok(db.last_insert_rowid())
    }

    /// I da fare della casella: prima quelli aperti, per scadenza (senza
    /// scadenza in fondo), poi i fatti dal più recente.
    pub fn todos(&self, account: &str) -> Result<Vec<Todo>> {
        let db = self.db();
        let mut stmt = db.prepare(&format!(
            "SELECT {TODO_COLUMNS} FROM todos WHERE account = ?1
             ORDER BY done, CASE WHEN done = 0 THEN due IS NULL END, CASE WHEN done = 0 THEN due END,
                      done_at DESC, id DESC"
        ))?;
        let rows = stmt.query_map([account], todo_from_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn todo(&self, account: &str, id: i64) -> Result<Option<Todo>> {
        Ok(self
            .db()
            .query_row(&format!("SELECT {TODO_COLUMNS} FROM todos WHERE account = ?1 AND id = ?2"), params![account, id], todo_from_row)
            .optional()?)
    }

    /// Un da fare ancora aperto per questa mail, se c'è.
    pub fn open_todo_for(&self, account: &str, message_id: &str) -> Result<Option<Todo>> {
        if message_id.is_empty() {
            return Ok(None);
        }
        Ok(self
            .db()
            .query_row(
                &format!("SELECT {TODO_COLUMNS} FROM todos WHERE account = ?1 AND message_id = ?2 AND done = 0 LIMIT 1"),
                params![account, message_id],
                todo_from_row,
            )
            .optional()?)
    }

    /// Cambia titolo, note, scadenza e stato; `done_at` segue lo stato.
    pub fn update_todo(&self, account: &str, id: i64, c: &TodoChange<'_>, now: i64) -> Result<bool> {
        let n = self.db().execute(
            "UPDATE todos SET title = ?3, notes = ?4, due = ?5,
                    done_at = CASE WHEN ?6 = 0 THEN NULL WHEN done = 1 THEN done_at ELSE ?7 END,
                    done = ?6
             WHERE account = ?1 AND id = ?2",
            params![account, id, c.title, c.notes, c.due, c.done, now],
        )?;
        Ok(n > 0)
    }

    pub fn delete_todo(&self, account: &str, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM todos WHERE account = ?1 AND id = ?2", params![account, id])?;
        Ok(())
    }

    /// Da fare aperti e, fra questi, quelli in scadenza entro `today` ("2026-11-29").
    pub fn todo_counts(&self, account: &str, today: &str) -> Result<(u32, u32)> {
        Ok(self.db().query_row(
            "SELECT COUNT(*), COALESCE(SUM(due IS NOT NULL AND due <= ?2), 0) FROM todos WHERE account = ?1 AND done = 0",
            params![account, today],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// Dove si trova adesso una mail, dal suo Message-ID.
    pub fn find_message(&self, account: &str, message_id: &str) -> Result<Option<(String, u32)>> {
        if message_id.is_empty() {
            return Ok(None);
        }
        Ok(self
            .db()
            .query_row(
                "SELECT folder, uid FROM messages WHERE account = ?1 AND message_id = ?2 ORDER BY date DESC LIMIT 1",
                params![account, message_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Quando la risposta automatica `reply` è partita per l'ultima volta verso `address`.
    pub fn auto_replied_at(&self, account: &str, reply: &str, address: &str) -> Result<Option<i64>> {
        Ok(self
            .db()
            .query_row(
                "SELECT at FROM auto_replies_sent WHERE account = ?1 AND reply = ?2 AND address = ?3",
                params![account, reply, address.to_lowercase()],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn note_auto_reply(&self, account: &str, reply: &str, address: &str, at: i64) -> Result<()> {
        self.db().execute(
            "INSERT INTO auto_replies_sent (account, reply, address, at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (account, reply, address) DO UPDATE SET at = excluded.at",
            params![account, reply, address.to_lowercase(), at],
        )?;
        Ok(())
    }

    // ---- mittenti fidati e rubrica ----

    pub fn is_trusted(&self, address: &str) -> Result<bool> {
        Ok(self
            .db()
            .query_row(
                "SELECT 1 FROM trusted_senders WHERE address = ?1",
                [address.to_lowercase()],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn trust(&self, address: &str) -> Result<()> {
        self.db().execute(
            "INSERT OR IGNORE INTO trusted_senders (address) VALUES (?1)",
            [address.to_lowercase()],
        )?;
        Ok(())
    }

    /// Indirizzi già visti che contengono il testo cercato, i più recenti prima.
    pub fn contacts(&self, query: &str, limit: u32) -> Result<Vec<(String, String)>> {
        let pattern = format!("%{}%", query.replace(['%', '_'], ""));
        let db = self.db();
        let mut stmt = db.prepare(
            "SELECT from_name, from_addr FROM messages
             WHERE from_addr != '' AND (from_addr LIKE ?1 OR from_name LIKE ?1)
             GROUP BY lower(from_addr) ORDER BY MAX(date) DESC LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![pattern, limit], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Rubrica della casella, in ordine di nome.
    pub fn address_book(&self, account: &str) -> Result<Vec<Contact>> {
        let db = self.db();
        let mut stmt = db.prepare(&format!(
            "SELECT {CONTACT_COLUMNS} FROM contacts WHERE account = ?1
             ORDER BY CASE name WHEN '' THEN address ELSE name END COLLATE NOCASE"
        ))?;
        let rows = stmt.query_map([account], contact_from_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Aggiunge o modifica un contatto. Un indirizzo compare una volta sola
    /// nella rubrica di una casella.
    ///
    /// Con un dominio aziendale l'azienda vale per tutto il dominio: i colleghi
    /// senza azienda, o con quella che il contatto aveva prima, prendono la
    /// nuova. Chi ha un'azienda diversa, scritta a mano, resta com'è.
    pub fn save_contact(&self, account: &str, input: &ContactInput) -> Result<SavedContact> {
        let address = input.address.trim().to_lowercase();
        if !address.contains('@') || address.contains(char::is_whitespace) {
            bail!("Indirizzo email non valido");
        }
        let id = input.id.unwrap_or(0);
        let mut db = self.db();
        let tx = db.transaction()?;
        let taken: Option<i64> = tx
            .query_row(
                "SELECT id FROM contacts WHERE account = ?1 AND address = ?2 AND id != ?3",
                params![account, address, id],
                |r| r.get(0),
            )
            .optional()?;
        if taken.is_some() {
            bail!("In rubrica c'è già un contatto con l'indirizzo {address}");
        }
        let (name, company, phone, notes) =
            (input.name.trim(), input.company.trim(), input.phone.trim(), input.notes.trim());
        let (id, old_company) = if input.id.is_some() {
            let old: Option<String> = tx
                .query_row(
                    "SELECT company FROM contacts WHERE account = ?1 AND id = ?2",
                    params![account, id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(old) = old else {
                bail!("Il contatto non è più in rubrica");
            };
            tx.execute(
                "UPDATE contacts SET address = ?3, name = ?4, company = ?5, phone = ?6, notes = ?7
                 WHERE account = ?1 AND id = ?2",
                params![account, id, address, name, company, phone, notes],
            )?;
            (id, old)
        } else {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            tx.execute(
                "INSERT INTO contacts (account, address, name, company, phone, notes, created)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![account, address, name, company, phone, notes, now],
            )?;
            (tx.last_insert_rowid(), String::new())
        };
        let company_shared = match business_domain(&address) {
            Some(domain) if !company.is_empty() => tx.execute(
                "UPDATE contacts SET company = ?1
                 WHERE account = ?2 AND id != ?3 AND address LIKE ?4 ESCAPE '\\'
                   AND company != ?1 AND (company = '' OR company = ?5)",
                params![company, account, id, domain_pattern(domain), old_company],
            )?,
            _ => 0,
        };
        // Se il vecchio nome non lo usa più nessuno, l'azienda è stata
        // rinominata: la sua scheda segue il nome nuovo.
        if !old_company.is_empty() && !company.is_empty() && old_company != company {
            let still_used: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM contacts WHERE account = ?1 AND company = ?2 COLLATE NOCASE)",
                params![account, old_company],
                |r| r.get(0),
            )?;
            if !still_used {
                tx.execute(
                    "UPDATE companies SET name = ?3 WHERE account = ?1 AND name = ?2
                       AND NOT EXISTS (SELECT 1 FROM companies WHERE account = ?1 AND name = ?3)",
                    params![account, old_company, company],
                )?;
            }
        }
        let contact = tx.query_row(
            &format!("SELECT {CONTACT_COLUMNS} FROM contacts WHERE id = ?1"),
            [id],
            contact_from_row,
        )?;
        tx.commit()?;
        Ok(SavedContact { contact, company_shared })
    }

    /// Azienda dei colleghi con lo stesso dominio aziendale, per proporla a
    /// un contatto nuovo: la più frequente, a parità la più recente.
    pub fn company_for(&self, account: &str, address: &str) -> Result<Option<String>> {
        let address = address.trim().to_lowercase();
        let Some(domain) = business_domain(&address) else {
            return Ok(None);
        };
        Ok(self
            .db()
            .query_row(
                "SELECT company FROM contacts
                 WHERE account = ?1 AND company != '' AND address LIKE ?2 ESCAPE '\\' AND address != ?3
                 GROUP BY company ORDER BY COUNT(*) DESC, MAX(id) DESC LIMIT 1",
                params![account, domain_pattern(domain), address],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Importa contatti da un'altra rubrica senza toccare quello che c'è già
    /// scritto: di un contatto già presente riempie solo i campi vuoti. Poi,
    /// come per un contatto salvato a mano, chi ha un dominio aziendale e
    /// nessuna azienda prende quella più frequente fra i colleghi.
    pub fn import_contacts(&self, account: &str, list: &[ContactInput]) -> Result<ImportReport> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let snapshot = |tx: &rusqlite::Transaction<'_>| -> Result<HashMap<String, (String, String, String, String)>> {
            let mut stmt =
                tx.prepare("SELECT address, name, company, phone, notes FROM contacts WHERE account = ?1")?;
            let rows = stmt
                .query_map([account], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        };
        let before = snapshot(&tx)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let mut report = ImportReport::default();
        let mut domains = HashSet::new();
        for input in list {
            let address = input.address.trim().to_lowercase();
            if !address.contains('@') || address.contains(char::is_whitespace) {
                report.skipped += 1;
                continue;
            }
            let (name, company, phone, notes) =
                (input.name.trim(), input.company.trim(), input.phone.trim(), input.notes.trim());
            let added = tx.execute(
                "INSERT INTO contacts (account, address, name, company, phone, notes, created)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (account, address) DO NOTHING",
                params![account, address, name, company, phone, notes, now],
            )?;
            if added == 0 {
                tx.execute(
                    "UPDATE contacts SET
                       name = CASE name WHEN '' THEN ?3 ELSE name END,
                       company = CASE company WHEN '' THEN ?4 ELSE company END,
                       phone = CASE phone WHEN '' THEN ?5 ELSE phone END,
                       notes = CASE notes WHEN '' THEN ?6 ELSE notes END
                     WHERE account = ?1 AND address = ?2",
                    params![account, address, name, company, phone, notes],
                )?;
            }
            if let Some(domain) = business_domain(&address) {
                domains.insert(domain.to_string());
            }
        }
        for domain in &domains {
            tx.execute(
                "UPDATE contacts SET company = (
                   SELECT company FROM contacts
                   WHERE account = ?1 AND company != '' AND address LIKE ?2 ESCAPE '\\'
                   GROUP BY company ORDER BY COUNT(*) DESC, MAX(id) DESC LIMIT 1)
                 WHERE account = ?1 AND company = '' AND address LIKE ?2 ESCAPE '\\'
                   AND EXISTS (SELECT 1 FROM contacts
                               WHERE account = ?1 AND company != '' AND address LIKE ?2 ESCAPE '\\')",
                params![account, domain_pattern(domain)],
            )?;
        }
        for (address, row) in snapshot(&tx)? {
            match before.get(&address) {
                None => report.added += 1,
                Some(old) if *old != row => report.completed += 1,
                Some(_) => {}
            }
        }
        tx.commit()?;
        Ok(report)
    }

    pub fn delete_contact(&self, account: &str, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM contacts WHERE account = ?1 AND id = ?2", params![account, id])?;
        Ok(())
    }

    /// Schede delle aziende della casella. Un'azienda che compare solo nel
    /// campo "Azienda" delle persone non ha ancora una scheda.
    pub fn companies(&self, account: &str) -> Result<Vec<Company>> {
        let db = self.db();
        let mut stmt =
            db.prepare(&format!("SELECT {COMPANY_COLUMNS} FROM companies WHERE account = ?1 ORDER BY name"))?;
        let rows = stmt.query_map([account], company_from_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Salva la scheda di un'azienda. Se il nome cambia, lo prendono tutte le
    /// persone che avevano il vecchio.
    pub fn save_company(&self, account: &str, input: &CompanyInput) -> Result<SavedCompany> {
        let name = input.name.trim();
        if name.is_empty() {
            bail!("Scrivi il nome dell'azienda");
        }
        let mut db = self.db();
        let tx = db.transaction()?;
        // Scheda che si sta modificando, se c'è già, e nome che aveva.
        let existing: Option<(i64, String)> = match input.id {
            Some(id) => {
                let row = tx
                    .query_row(
                        "SELECT id, name FROM companies WHERE account = ?1 AND id = ?2",
                        params![account, id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if row.is_none() {
                    bail!("La scheda dell'azienda non c'è più");
                }
                row
            }
            None => tx
                .query_row(
                    "SELECT id, name FROM companies WHERE account = ?1 AND name = ?2",
                    params![account, input.previous_name.trim()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?,
        };
        let old_name = existing.as_ref().map_or(input.previous_name.trim().to_string(), |(_, n)| n.clone());
        let own_id = existing.as_ref().map_or(0, |(id, _)| *id);
        let clash: Option<i64> = tx
            .query_row(
                "SELECT id FROM companies WHERE account = ?1 AND name = ?2 AND id != ?3",
                params![account, name, own_id],
                |r| r.get(0),
            )
            .optional()?;
        if clash.is_some() {
            bail!("C'è già una scheda per l'azienda «{name}»");
        }
        let (vat, phone, address, website, notes) = (
            input.vat.trim(),
            input.phone.trim(),
            input.address.trim(),
            input.website.trim(),
            input.notes.trim(),
        );
        let id = if own_id != 0 {
            tx.execute(
                "UPDATE companies SET name = ?3, vat = ?4, phone = ?5, address = ?6, website = ?7, notes = ?8
                 WHERE account = ?1 AND id = ?2",
                params![account, own_id, name, vat, phone, address, website, notes],
            )?;
            own_id
        } else {
            tx.execute(
                "INSERT INTO companies (account, name, vat, phone, address, website, notes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![account, name, vat, phone, address, website, notes],
            )?;
            tx.last_insert_rowid()
        };
        let contacts_renamed = if !old_name.is_empty() && old_name != name {
            tx.execute(
                "UPDATE contacts SET company = ?3 WHERE account = ?1 AND company = ?2 COLLATE NOCASE",
                params![account, old_name, name],
            )?
        } else {
            0
        };
        let company = tx.query_row(
            &format!("SELECT {COMPANY_COLUMNS} FROM companies WHERE id = ?1"),
            [id],
            company_from_row,
        )?;
        tx.commit()?;
        Ok(SavedCompany { company, contacts_renamed })
    }
}

#[derive(Clone, Copy)]
pub enum Flag {
    Seen,
    Flagged,
    Answered,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subfolders_follow_their_parent() {
        let store = Store::in_memory().unwrap();
        let f = |name: &str, depth: u32| FolderInfo {
            name: name.into(),
            display: name.rsplit('.').next().unwrap().into(),
            role: None,
            depth,
            selectable: true,
            position: 50,
        };
        store
            .replace_folders("a", &[f("Ricevute prova", 0), f("Ricevute.Città", 1), f("Ricevute", 0), f("Ricevute prova.Uno", 1)])
            .unwrap();
        let names: Vec<String> = store.folders("a").unwrap().into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["Ricevute", "Ricevute.Città", "Ricevute prova", "Ricevute prova.Uno"]);
    }

    fn row(uid: u32, date: i64) -> HeaderRow {
        HeaderRow { uid, date, subject: format!("m{uid}"), from_addr: format!("u{uid}@x.it"), ..Default::default() }
    }

    #[test]
    fn flags_sync_updates_and_removes() {
        let s = Store::in_memory().unwrap();
        s.insert_headers("a", "INBOX", &[row(1, 10), row(2, 20), row(3, 30)]).unwrap();
        assert_eq!((s.min_uid("a", "INBOX").unwrap(), s.max_uid("a", "INBOX").unwrap()), (Some(1), Some(3)));
        let flags = [
            FlagRow { uid: 1, seen: true, flagged: false, answered: false },
            FlagRow { uid: 3, seen: false, flagged: false, answered: false },
        ];
        // uid 1 diventa letto, uid 2 non c'è più sul server.
        assert_eq!(s.sync_flags("a", "INBOX", 1, 3, &flags).unwrap(), 2);
        let list = s.list("a", "INBOX", 10, 0).unwrap();
        assert_eq!(list.iter().map(|m| m.uid).collect::<Vec<_>>(), vec![3, 1]);
        assert!(list[1].seen);
    }

    #[test]
    fn unread_split_by_address_book() {
        let s = Store::in_memory().unwrap();
        let mut anna = row(1, 10);
        anna.from_addr = "Anna@Ferri.it".into();
        let mut letta = row(2, 20);
        letta.from_addr = "anna@ferri.it".into();
        letta.seen = true;
        s.insert_headers("a", "INBOX", &[anna, letta, row(3, 30), row(4, 40)]).unwrap();
        s.insert_headers("b", "INBOX", &[row(5, 50)]).unwrap();
        assert_eq!(s.unread_by_contact("a", "INBOX").unwrap(), (0, 3));
        let contact = ContactInput { address: "anna@ferri.it".into(), ..Default::default() };
        s.save_contact("a", &contact).unwrap();
        assert_eq!(s.unread_by_contact("a", "INBOX").unwrap(), (1, 2), "maiuscole nell'indirizzo, letta esclusa");
        // La rubrica è della casella: lo stesso indirizzo in un'altra casella non conta.
        s.save_contact("b", &ContactInput { address: "u3@x.it".into(), ..Default::default() }).unwrap();
        assert_eq!(s.unread_by_contact("a", "INBOX").unwrap(), (1, 2));
        assert_eq!(s.unread_by_contact("a", "Vuota").unwrap(), (0, 0));
    }

    #[test]
    fn jev_log_keeps_trials_until_applied() {
        let s = Store::in_memory().unwrap();
        let entry = JevLog {
            at: 100,
            folder: "INBOX".into(),
            uid: 7,
            subject: "Fattura".into(),
            status: "trial".into(),
            outcomes: serde_json::json!([{ "question": "Cartella", "answer": "Fatture" }]),
            actions: serde_json::json!({ "moveTo": "Fatture" }),
            tokens: 210,
            ..Default::default()
        };
        let id = s.add_jev_log("a@x.it", &entry).unwrap();
        s.add_jev_log("b@x.it", &entry).unwrap();
        let list = s.jev_log("a@x.it").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].uid, list[0].tokens, list[0].status.as_str()), (7, 210, "trial"));
        assert_eq!(list[0].outcomes[0]["answer"], "Fatture");
        assert_eq!(list[0].actions["moveTo"], "Fatture");

        s.jev_applied("a@x.it", id, &["Spostato in «Fatture»".into()], &[]).unwrap();
        let e = s.jev_entry("a@x.it", id).unwrap().unwrap();
        assert_eq!((e.status.as_str(), e.done.as_slice()), ("applied", &["Spostato in «Fatture»".to_string()][..]));
        assert!(s.jev_entry("b@x.it", id).unwrap().is_none(), "ogni casella i suoi");

        s.clear_jev_log("a@x.it").unwrap();
        assert!(s.jev_log("a@x.it").unwrap().is_empty());
        assert_eq!(s.jev_log("b@x.it").unwrap().len(), 1);
    }

    #[test]
    fn jev_asked_survives_clearing_results_not_renumbering() {
        let s = Store::in_memory().unwrap();
        s.mark_jev_asked("a@x.it", 5, 10).unwrap();
        s.mark_jev_asked("a@x.it", 5, 10).unwrap();
        s.mark_jev_asked("a@x.it", 5, 11).unwrap();
        s.mark_jev_asked("b@x.it", 5, 12).unwrap();
        assert_eq!(s.jev_asked("a@x.it", 5).unwrap(), HashSet::from([10, 11]));
        s.clear_jev_log("a@x.it").unwrap();
        assert_eq!(s.jev_asked("a@x.it", 5).unwrap().len(), 2, "svuotare i risultati non fa richiedere niente");
        // Cartella rinumerata dal server: i numeri vecchi non valgono più
        s.mark_jev_asked("a@x.it", 6, 1).unwrap();
        assert!(s.jev_asked("a@x.it", 5).unwrap().is_empty());
        assert_eq!(s.jev_asked("a@x.it", 6).unwrap(), HashSet::from([1]));
        assert_eq!(s.jev_asked("b@x.it", 5).unwrap(), HashSet::from([12]));
        s.drop_account("a@x.it").unwrap();
        assert!(s.jev_asked("a@x.it", 6).unwrap().is_empty());
    }

    #[test]
    fn todos_order_counts_and_done() {
        let s = Store::in_memory().unwrap();
        let add = |title: &str, due: Option<&str>, message_id: &str| {
            s.add_todo(
                "a@x.it",
                &Todo { title: title.into(), due: due.map(str::to_string), message_id: message_id.into(), created_at: 1, ..Default::default() },
            )
            .unwrap()
        };
        let later = add("Ordinare il tessuto", Some("2026-12-10"), "");
        let open = add("Senza scadenza", None, "");
        let late = add("Pagare la fattura", Some("2026-11-20"), "m1@x.it");
        let titles = |s: &Store| s.todos("a@x.it").unwrap().into_iter().map(|t| t.title).collect::<Vec<_>>();
        assert_eq!(titles(&s), ["Pagare la fattura", "Ordinare il tessuto", "Senza scadenza"]);
        assert_eq!(s.todo_counts("a@x.it", "2026-11-29").unwrap(), (3, 1));
        assert!(s.open_todo_for("a@x.it", "m1@x.it").unwrap().is_some());

        let change = |due: Option<&'static str>, done: bool| TodoChange { title: "Pagare la fattura", notes: "", due, done };
        assert!(s.update_todo("a@x.it", late, &change(Some("2026-11-20"), true), 500).unwrap());
        let t = s.todo("a@x.it", late).unwrap().unwrap();
        assert_eq!((t.done, t.done_at), (true, Some(500)));
        assert!(s.open_todo_for("a@x.it", "m1@x.it").unwrap().is_none(), "fatto: non conta più");
        assert_eq!(s.todo_counts("a@x.it", "2026-11-29").unwrap(), (2, 0));
        assert_eq!(titles(&s).last().map(String::as_str), Some("Pagare la fattura"), "i fatti in fondo");
        // Di nuovo da fare: la data in cui era stato fatto sparisce
        s.update_todo("a@x.it", late, &change(None, false), 600).unwrap();
        assert_eq!(s.todo("a@x.it", late).unwrap().unwrap().done_at, None);

        s.delete_todo("a@x.it", open).unwrap();
        assert!(s.todo("a@x.it", open).unwrap().is_none());
        assert!(s.todo("b@x.it", later).unwrap().is_none(), "ogni casella i suoi");
    }

    #[test]
    fn search_needs_every_word() {
        let s = Store::in_memory().unwrap();
        let mut a = row(1, 10);
        a.subject = "Preventivo divano Rossi".into();
        let mut b = row(2, 20);
        b.subject = "Preventivo poltrona".into();
        b.from_name = "Rossi Mobili".into();
        s.insert_headers("acc", "INBOX", &[a, b]).unwrap();
        s.insert_headers("altra", "INBOX", &[row(3, 30)]).unwrap();
        let uids = |found: Vec<(String, String, Summary)>| found.iter().map(|(_, _, m)| m.uid).collect::<Vec<_>>();
        assert_eq!(uids(s.search(None, None, "preventivo rossi", false, 10, 0).unwrap()), vec![2, 1]);
        assert_eq!(uids(s.search(None, None, "divano", false, 10, 0).unwrap()), vec![1]);
        assert_eq!(uids(s.search(Some("altra"), None, "", false, 10, 0).unwrap()), vec![3]);
        s.set_flag("acc", "INBOX", 2, Flag::Seen, true).unwrap();
        assert_eq!(uids(s.search(Some("acc"), Some("INBOX"), "", true, 10, 0).unwrap()), vec![1]);
    }

    #[test]
    fn address_book_per_account() {
        let s = Store::in_memory().unwrap();
        let input = |address: &str, name: &str| ContactInput {
            address: address.into(),
            name: name.into(),
            ..Default::default()
        };
        let luca = s.save_contact("a", &input(" Luca.Ferri@Ferrigomme.it ", "Luca Ferri")).unwrap().contact;
        assert_eq!(luca.address, "luca.ferri@ferrigomme.it");
        s.save_contact("a", &input("anna@x.it", "anna")).unwrap();
        s.save_contact("b", &input("luca.ferri@ferrigomme.it", "Luca")).unwrap();
        // Lo stesso indirizzo non entra due volte nella stessa rubrica.
        assert!(s.save_contact("a", &input("LUCA.FERRI@ferrigomme.it", "Doppione")).is_err());
        assert!(s.save_contact("a", &input("senza-chiocciola", "X")).is_err());
        let names = |list: Vec<Contact>| list.into_iter().map(|c| c.name).collect::<Vec<_>>();
        assert_eq!(names(s.address_book("a").unwrap()), vec!["anna", "Luca Ferri"]);

        let mut edit = input("luca@ferrigomme.it", "Luca Ferri");
        edit.id = Some(luca.id);
        edit.company = "Ferri Gomme".into();
        let edited = s.save_contact("a", &edit).unwrap().contact;
        assert_eq!((edited.address.as_str(), edited.company.as_str()), ("luca@ferrigomme.it", "Ferri Gomme"));
        // L'id di un'altra casella non si modifica da qui.
        edit.id = Some(s.address_book("b").unwrap()[0].id);
        edit.address = "nuovo@ferrigomme.it".into();
        assert!(s.save_contact("a", &edit).is_err());
        assert_eq!(s.address_book("b").unwrap()[0].address, "luca.ferri@ferrigomme.it");

        s.delete_contact("a", luca.id).unwrap();
        assert_eq!(names(s.address_book("a").unwrap()), vec!["anna"]);
        s.drop_account("b").unwrap();
        assert_eq!(s.address_book("b").unwrap().len(), 1);
    }

    #[test]
    fn company_follows_business_domain() {
        let s = Store::in_memory().unwrap();
        let save = |id: Option<i64>, address: &str, company: &str| {
            let input = ContactInput { id, address: address.into(), company: company.into(), ..Default::default() };
            s.save_contact("a", &input).unwrap()
        };
        let company = |address: &str| {
            s.address_book("a").unwrap().into_iter().find(|c| c.address == address).unwrap().company
        };
        let anna = save(None, "anna@ferrigomme.it", "Ferri Gomme");
        // Al nuovo collega si propone l'azienda del dominio.
        assert_eq!(s.company_for("a", "Paolo@FerriGomme.it").unwrap().as_deref(), Some("Ferri Gomme"));
        assert_eq!(s.company_for("b", "paolo@ferrigomme.it").unwrap(), None);
        save(None, "paolo@ferrigomme.it", "");
        save(None, "luca@ferrigomme.it", "");
        save(None, "a@altro-ferrigomme.it", "");

        // Rinominando l'azienda di Anna la prendono i colleghi senza azienda,
        // non chi ha un dominio solo simile.
        let renamed = save(Some(anna.contact.id), "anna@ferrigomme.it", "Ferri Gomme srl");
        assert_eq!(renamed.company_shared, 2);
        assert_eq!(company("paolo@ferrigomme.it"), "Ferri Gomme srl");
        assert_eq!(company("a@altro-ferrigomme.it"), "");
        // Chi ha un'azienda diversa, scritta a mano, non la passa a nessuno e non la perde.
        assert_eq!(save(None, "marta@ferrigomme.it", "Consulente esterna").company_shared, 0);
        // Un secondo rinomina da Paolo segue il vecchio nome anche su Anna e Luca.
        let paolo = s.address_book("a").unwrap().into_iter().find(|c| c.address.starts_with("paolo")).unwrap();
        assert_eq!(save(Some(paolo.id), "paolo@ferrigomme.it", "Ferri Gomme SpA").company_shared, 2);
        assert_eq!(company("anna@ferrigomme.it"), "Ferri Gomme SpA");
        assert_eq!(company("marta@ferrigomme.it"), "Consulente esterna");

        // I domini di uso comune non legano nessuno.
        save(None, "sara@gmail.com", "Studio Galli");
        let giulia = save(None, "giulia@gmail.com", "");
        assert_eq!(giulia.contact.company, "");
        assert_eq!(s.company_for("a", "nuovo@gmail.com").unwrap(), None);
        assert_eq!(save(Some(giulia.contact.id), "giulia@gmail.com", "Bar Giulia").company_shared, 0);
        assert_eq!(company("sara@gmail.com"), "Studio Galli");
    }

    #[test]
    fn company_cards_follow_their_people() {
        let s = Store::in_memory().unwrap();
        let person = |address: &str, company: &str| {
            let input = ContactInput { address: address.into(), company: company.into(), ..Default::default() };
            s.save_contact("a", &input).unwrap().contact
        };
        let anna = person("anna@ferrigomme.it", "Ferri Gomme");
        let sara = person("sara@gmail.com", "ferri gomme");
        assert!(anna.business && !sara.business);
        let card = |id: Option<i64>, previous: &str, name: &str| CompanyInput {
            id,
            previous_name: previous.into(),
            name: name.into(),
            vat: "IT01234567890".into(),
            ..Default::default()
        };
        // Prima scheda, creata dal nome che hanno le persone: rinominando la
        // prendono tutte, anche chi l'aveva scritto in minuscolo.
        let saved = s.save_company("a", &card(None, "Ferri Gomme", "Ferri Gomme srl")).unwrap();
        assert_eq!(saved.contacts_renamed, 2);
        let companies = |list: Vec<Contact>| list.into_iter().map(|c| c.company).collect::<Vec<_>>();
        assert_eq!(companies(s.address_book("a").unwrap()), vec!["Ferri Gomme srl", "Ferri Gomme srl"]);
        assert!(s.save_company("a", &card(None, "", "  ")).is_err());
        // Un'altra scheda non può prendere lo stesso nome.
        let other = s.save_company("a", &card(None, "", "Tappezzeria Ronchi")).unwrap().company;
        assert!(s.save_company("a", &card(Some(other.id), "", "FERRI GOMME SRL")).is_err());
        // Rinominata dalla scheda di una persona, la scheda segue il nome nuovo.
        let edit = ContactInput { id: Some(anna.id), address: anna.address, company: "Ferri Gomme SpA".into(), ..Default::default() };
        assert_eq!(s.save_contact("a", &edit).unwrap().company_shared, 0);
        let edit = ContactInput { id: Some(sara.id), address: sara.address, company: "Ferri Gomme SpA".into(), ..Default::default() };
        s.save_contact("a", &edit).unwrap();
        let names = s.companies("a").unwrap().into_iter().map(|c| c.name).collect::<Vec<_>>();
        assert_eq!(names, vec!["Ferri Gomme SpA", "Tappezzeria Ronchi"]);
        assert_eq!(s.companies("a").unwrap()[0].vat, "IT01234567890");
    }

    #[test]
    fn import_fills_only_empty_fields() {
        let s = Store::in_memory().unwrap();
        let input = |address: &str, name: &str, company: &str, phone: &str| ContactInput {
            address: address.into(),
            name: name.into(),
            company: company.into(),
            phone: phone.into(),
            ..Default::default()
        };
        // Già in rubrica: il nome scritto a mano resta, il telefono vuoto si riempie.
        s.save_contact("a", &input("anna@ferrigomme.it", "Anna", "", "")).unwrap();
        s.save_contact("a", &input("elena@libero.it", "Elena Rizzo", "", "")).unwrap();
        let report = s
            .import_contacts(
                "a",
                &[
                    input(" Anna@FerriGomme.it ", "Anna Ferri", "", "339 1"),
                    input("elena@libero.it", "Elena R.", "", ""),
                    input("paolo@ferrigomme.it", "Paolo", "Ferri Gomme", ""),
                    input("paolo@ferrigomme.it", "Paolo Doppio", "", "02 2"),
                    input("non è un indirizzo", "", "", ""),
                ],
            )
            .unwrap();
        assert_eq!(report, ImportReport { added: 1, completed: 1, skipped: 1 });
        let book = s.address_book("a").unwrap();
        let row = |addr: &str| book.iter().find(|c| c.address == addr).unwrap();
        let anna = row("anna@ferrigomme.it");
        assert_eq!((anna.name.as_str(), anna.phone.as_str()), ("Anna", "339 1"));
        assert_eq!(anna.company, "Ferri Gomme", "prende l'azienda del collega");
        assert_eq!(row("elena@libero.it").name, "Elena Rizzo");
        let paolo = row("paolo@ferrigomme.it");
        assert_eq!((paolo.name.as_str(), paolo.phone.as_str()), ("Paolo", "02 2"));
        // Una seconda importazione uguale non cambia niente.
        let again = s.import_contacts("a", &[input("paolo@ferrigomme.it", "Paolo", "Ferri Gomme", "")]).unwrap();
        assert_eq!(again, ImportReport::default());
    }

    #[test]
    fn missing_bodies_skip_downloaded_and_large() {
        let s = Store::in_memory().unwrap();
        let mut big = row(3, 30);
        big.size = 10_000_000;
        s.insert_headers("a", "INBOX", &[row(1, 10), row(2, 20), big]).unwrap();
        s.put_body("a", "INBOX", 2, b"raw", "anteprima", false).unwrap();
        assert_eq!(s.uids_missing_body("a", "INBOX", 2_000_000, 10).unwrap(), vec![1]);
        assert_eq!(s.summary("a", "INBOX", 2).unwrap().unwrap().preview, "anteprima");
    }
}
