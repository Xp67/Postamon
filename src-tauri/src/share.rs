//! "Condividi con Postamon" dal menu del tasto destro di Esplora risorse: i
//! file scelti arrivano in un messaggio nuovo, già allegati.
//!
//! - A ogni avvio la versione installata aggiunge, per l'utente, la voce
//!   "Condividi con Postamon" al menu dei file (`HKCU\Software\Classes\*\shell`).
//!   In Windows 11 sta in "Mostra altre opzioni": nel menu compatto e nella
//!   finestra "Condividi" di Windows entrano solo le app con un'identità di
//!   pacchetto firmata con un certificato fidato.
//! - Esplora risorse avvia `postamon.exe --condividi <file>`, una volta per
//!   file. Ogni avvio lascia i suoi file in una cartella d'attesa e poi fa
//!   come sempre: se Postamon è già aperto gli passa il turno (evento
//!   `share`), altrimenti si apre. Così nessun file si perde quando arrivano
//!   tutti insieme a Postamon chiuso, e quelli scelti insieme finiscono nello
//!   stesso messaggio.
//! - La disinstallazione toglie la voce (`windows/hooks.nsh`).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const FLAG: &str = "--condividi";

#[derive(Default, Serialize, Deserialize)]
struct Pending {
    files: Vec<String>,
}

/// Cartella d'attesa di questa copia di Postamon: ogni eseguibile (installato,
/// Postamon Dev, copie di prova) ha la sua.
pub fn spool_dir() -> PathBuf {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    // FNV-1a: basta che sia stabile e diverso per percorsi diversi.
    let hash = exe.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    std::env::temp_dir().join("Postamon").join(format!("condivisi-{hash:016x}"))
}

/// L'avvio porta file da condividere?
pub fn has_flag<I: IntoIterator<Item = S>, S: AsRef<str>>(args: I) -> bool {
    args.into_iter().any(|a| a.as_ref() == FLAG)
}

/// Mette in attesa i file che seguono `--condividi`, se ci sono. Restituisce
/// quanti ne ha messi.
pub fn queue_from_args<I: IntoIterator<Item = S>, S: AsRef<str>>(dir: &Path, args: I) -> Result<usize> {
    let files: Vec<String> = args
        .into_iter()
        .map(|a| a.as_ref().to_string())
        .skip_while(|a| a != FLAG)
        .skip(1)
        .filter(|a| !a.starts_with("--") && Path::new(a).is_file())
        .collect();
    if files.is_empty() {
        return Ok(0);
    }
    std::fs::create_dir_all(dir).context("cartella dei file condivisi")?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let name = format!("{stamp:032}-{}", std::process::id());
    // Scritto con un altro nome e poi rinominato: chi legge non trova mai un file a metà.
    let tmp = dir.join(format!("{name}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(&Pending { files: files.clone() })?)?;
    std::fs::rename(&tmp, dir.join(format!("{name}.json")))?;
    Ok(files.len())
}

/// Prende tutti i file in attesa, nell'ordine in cui sono arrivati e senza
/// doppioni; quelli che nel frattempo non ci sono più si saltano.
pub fn take(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<PathBuf> =
        entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    names.sort();
    let mut files: Vec<String> = Vec::new();
    for path in names {
        let pending: Pending = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let _ = std::fs::remove_file(&path);
        for f in pending.files {
            if Path::new(&f).is_file() && !files.iter().any(|x| x.eq_ignore_ascii_case(&f)) {
                files.push(f);
            }
        }
    }
    files
}

/// Aggiunge per l'utente "Condividi con <name>" al menu dei file. Non fa
/// niente se c'è già per questo eseguibile.
#[cfg(windows)]
#[cfg_attr(debug_assertions, allow(dead_code))]
pub fn register(name: &str) -> Result<()> {
    let exe = std::env::current_exe()?.to_string_lossy().into_owned();
    if register_at(r"Software\Classes\*\shell", name, &exe)? {
        // Esplora risorse rilegge i menu.
        unsafe {
            use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
            SHChangeNotify(SHCNE_ASSOCCHANGED as _, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
        }
    }
    Ok(())
}

/// Scrive la voce sotto `shell` (in HKCU); restituisce false se c'era già uguale.
#[cfg(windows)]
fn register_at(shell: &str, name: &str, exe: &str) -> Result<bool> {
    use windows_registry::CURRENT_USER;

    let verb = format!(r"{shell}\{name}.condividi");
    let command = format!("\"{exe}\" {FLAG} \"%1\"");
    let current = CURRENT_USER.open(format!(r"{verb}\command")).and_then(|k| k.get_string(""));
    if current.is_ok_and(|c| c == command) {
        return Ok(false);
    }
    let key = CURRENT_USER.create(&verb)?;
    key.set_string("MUIVerb", format!("Condividi con {name}"))?;
    key.set_string("Icon", format!("{exe},0"))?;
    // Con più file scelti la voce resta visibile e Esplora risorse avvia
    // Postamon una volta per file (oltre 15 la nasconderebbe).
    key.set_string("MultiSelectModel", "Player")?;
    CURRENT_USER.create(format!(r"{verb}\command"))?.set_string("", &command)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("postamon-share-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn files_wait_together_until_taken() {
        let base = temp("attesa");
        let spool = base.join("condivisi");
        let a = base.join("Preventivo.pdf");
        let b = base.join("foto divano.jpg");
        std::fs::write(&a, b"pdf").unwrap();
        std::fs::write(&b, b"jpg").unwrap();
        let (a, b) = (a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned());

        assert_eq!(queue_from_args(&spool, ["postamon.exe"]).unwrap(), 0);
        assert!(!spool.exists(), "senza file condivisi niente cartella");
        // Esplora risorse: un avvio per file, a volte con lo stesso file due volte.
        assert_eq!(queue_from_args(&spool, ["postamon.exe", FLAG, &a]).unwrap(), 1);
        assert_eq!(queue_from_args(&spool, ["postamon.exe", FLAG, &b, r"C:\non\esiste.txt", "--altro"]).unwrap(), 1);
        assert_eq!(queue_from_args(&spool, [FLAG, &a.to_uppercase()]).unwrap(), 1);
        assert!(has_flag(["postamon.exe", FLAG, &a]));
        assert!(!has_flag(["postamon.exe", "mailto:a@x.it"]));

        assert_eq!(take(&spool), [a.clone(), b.clone()]);
        assert!(take(&spool).is_empty(), "presi una volta sola");
        // Un file tolto prima che Postamon lo prenda si salta.
        queue_from_args(&spool, [FLAG, &a]).unwrap();
        std::fs::remove_file(&a).unwrap();
        assert!(take(&spool).is_empty());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn spool_follows_the_executable() {
        let dir = spool_dir();
        assert!(dir.starts_with(std::env::temp_dir()));
        assert_eq!(dir, spool_dir());
    }

    #[cfg(windows)]
    #[test]
    fn menu_entry_is_written_once() {
        use windows_registry::CURRENT_USER;
        let shell = format!(r"Software\Postamon-prova-{}\shell", std::process::id());
        let exe = r"C:\Users\x\AppData\Local\Postamon\postamon.exe";
        assert!(register_at(&shell, "Postamon", exe).unwrap());
        assert!(!register_at(&shell, "Postamon", exe).unwrap(), "già registrata: niente da fare");
        let key = CURRENT_USER.open(format!(r"{shell}\Postamon.condividi")).unwrap();
        assert_eq!(key.get_string("MUIVerb").unwrap(), "Condividi con Postamon");
        assert_eq!(key.get_string("MultiSelectModel").unwrap(), "Player");
        let command = CURRENT_USER.open(format!(r"{shell}\Postamon.condividi\command")).unwrap();
        assert_eq!(command.get_string("").unwrap(), format!("\"{exe}\" --condividi \"%1\""));
        // Spostato altrove (altra cartella d'installazione): si aggiorna.
        assert!(register_at(&shell, "Postamon", r"D:\Postamon\postamon.exe").unwrap());
        CURRENT_USER.remove_tree(shell.trim_end_matches(r"\shell")).unwrap();
    }
}
