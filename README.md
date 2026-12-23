# Postamon

Client di posta per Windows, scritto in Rust (Tauri 2) con l'interfaccia in React: riceve e invia la posta
delle caselle aziendali, senza il resto di Outlook.

## Cosa fa (fase 1)

- **Una casella, uno spazio di lavoro.** La colonna a sinistra ha un'icona per casella (con i messaggi da leggere,
  posta più chat) e il "+" per aggiungerne. Ogni spazio mostra solo le cartelle, la posta e la chat interna di
  quella casella; i nuovi messaggi partono da lì. Postamon ricorda dove si era (cartella o chat) in ogni spazio.
  Le caselle non aperte continuano a ricevere posta e notifiche.
- **Ricezione IMAP**: alla prima apertura scarica le intestazioni degli ultimi 300 messaggi di una cartella,
  poi solo le novità; "Carica messaggi precedenti" va indietro di 300 alla volta. I messaggi recenti sotto i
  2 MB si scaricano in anticipo, per avere anteprima e apertura immediata.
- **Controllo automatico** della posta in arrivo ogni minuto, con notifica di Windows per i messaggi nuovi.
- **Lettura delle email impaginate**: l'HTML viene ripulito (niente script né moduli), le immagini da internet
  restano bloccate finché non le chiedi ("Mostra immagini" o "Sempre da questo mittente"). Il messaggio è
  mostrato in un riquadro isolato con una Content-Security-Policy; i link si aprono nel browser.
- **Allegati**: si aprono con il programma predefinito o si salvano. I tipi eseguibili (.exe, .js, .bat, .lnk…)
  non si aprono da qui: vanno salvati. Con due o più allegati, "Scarica tutti" li salva nella cartella scelta
  (Download di partenza) senza sovrascrivere niente: un nome già presente diventa "nome (2).pdf".
- **Scrittura**: nuovo messaggio, rispondi, rispondi a tutti, inoltra (con gli allegati originali), Cc e Ccn,
  allegati da pulsante o trascinandoli sulla finestra, suggerimento degli indirizzi già visti. Dopo l'invio la
  copia va in "Posta inviata". **Rispondi** scrive al mittente e tiene le persone in Cc dell'originale (e in Ccn,
  quando il messaggio le dice: succede nelle copie dei messaggi mandati); la freccia incorporata nel tasto apre il
  menu con **Rispondi senza Cc e Ccn**, solo al mittente. "Rispondi a tutti" aggiunge gli altri destinatari.
  Nei campi A, Cc e Ccn ogni indirizzo è un'etichetta con la sua × per toglierlo (rossa se l'indirizzo non è
  valido); virgola, punto e virgola o Invio chiudono quello scritto, Backspace a campo vuoto riapre l'ultimo.
- **Bozze**: "Salva bozza" (o `Ctrl+S`) mette il messaggio nella cartella Bozze del server, che si crea se manca;
  chiudendo un messaggio non inviato si può salvarlo in Bozze, scartarlo o continuare. Ogni salvataggio sostituisce
  la versione di prima, con gli allegati (quelli scelti sul PC e quelli dell'inoltro) dentro la bozza. In Bozze
  "Continua a scrivere" (o il doppio clic sulla riga) la riapre com'era: destinatari anche scritti a metà, Ccn,
  firma, citazione e risposta a cui appartiene stanno nell'intestazione `X-Postamon-Draft` (JSON in base64, su più
  righe), quindi tornano anche da un altro PC. Le bozze di Outlook si riaprono col loro testo, firma compresa, e
  i loro allegati. Inviata, la bozza si toglie da Bozze (per sempre, non nel cestino).
- **Due messaggi affiancati**: l'icona a due colonne sul messaggio aperto lo sposta in una colonna a destra;
  dall'elenco se ne apre un altro accanto, che si cambia a ogni clic mentre quello a destra resta (anche cambiando
  cartella o casella: la sua intestazione dice da dove viene). Nell'elenco la sua riga ha un segno a destra. Ha
  tutti i comandi di un messaggio aperto; con le colonne strette i pulsanti restano solo con l'icona.
- **Firme** (menu della casella → Firme): un elenco di firme con nome, come in Outlook, scritte in un editor
  visuale (carattere, dimensione, colori, link, immagini dal PC o incollate, colonne logo + recapiti, linea) o
  direttamente in HTML. Per ogni casella si sceglie la firma dei messaggi nuovi e quella di risposte e inoltri;
  mentre scrivi la firma compare sotto il testo, già impaginata, e si può cambiare o togliere per quel messaggio.
  Nelle risposte e negli inoltri sta fra il testo e il messaggio originale. Le immagini partono dentro il
  messaggio (parti `cid:`), non come link. Alla prima partenza Postamon importa le firme di Outlook del PC, con
  le loro immagini, e dà a ogni casella quella col suo indirizzo nel nome; "Importa da Outlook" prende quelle
  aggiunte dopo.
- **Rubrica per casella**: accanto al nome di un mittente che non è in rubrica c'è un'icona; la finestrella
  che apre (nasce dall'icona e ci rientra chiudendosi) ha già il nome del mittente e la sua email, più azienda,
  telefono e note facoltativi. Le mail dei contatti in rubrica hanno a sinistra un semicerchio verde e il nome
  scritto in rubrica; nella mail aperta l'etichetta "In rubrica" porta al contatto. La vista **Rubrica** (sotto
  la chat) mostra i contatti in ordine alfabetico o raggruppati per dominio, con ricerca, "Nuovo contatto",
  modifica, "Scrivi" e "Togli dalla rubrica". Un dominio aziendale vale come azienda: a un contatto nuovo si
  propone l'azienda dei colleghi con lo stesso dominio, e quando si scrive o si rinomina l'azienda di un contatto
  la prendono anche i colleghi senza azienda o con il vecchio nome (chi ne ha una diversa resta com'è). I domini
  di uso comune (Gmail, Outlook, Libero, PEC…) non contano: l'elenco è `PUBLIC_DOMAINS` in `store.rs`.
  Nella vista per dominio (`src/book.ts`) chi scrive da un dominio comune ma è di un'azienda con un dominio
  aziendale sta nel gruppo di quel dominio; un'azienda con più domini diventa un gruppo con un sottogruppo per
  dominio più "Altri indirizzi". Ogni azienda ha una **scheda** (Partita IVA, telefono, indirizzo, sito, note,
  persone, "Scrivi a tutti"), aperta dall'intestazione del gruppo o dall'azienda nella scheda di una persona;
  rinominandola cambia il nome a tutte le sue persone, e se la si rinomina dalla scheda di una persona la scheda
  la segue. Il campo "Azienda" propone le aziende già in rubrica. Togliendo la casella da Postamon la rubrica
  resta nell'archivio e torna se la si riaggiunge.
- **Importa da Outlook** (tasto "Importa" nella Rubrica, o al centro se è vuota): legge le cartelle di contatti
  di Outlook classico (gruppi compresi) e fa scegliere chi importare; partono scelte le cartelle della casella con
  lo stesso indirizzo. Ogni indirizzo email diventa un contatto (telefoni uniti, corpo del contatto nelle note);
  di chi è già in rubrica riempie solo i campi vuoti, e poi vale la regola dell'azienda per dominio. Outlook resta
  com'è: se era chiuso, Postamon lo avvia senza finestre e lo richiude con Restart Manager (`Quit()` lascerebbe
  un Outlook nascosto che continua a scaricare posta e ad applicare le sue regole). Il nuovo Outlook non si può
  leggere. Le animazioni usano anime.js (`src/anim.ts`), che con "meno movimento" di Windows
  porta subito allo stato finale.
- **Regole** (menu della casella → "Regole e risposte automatiche", o l'icona a imbuto sul messaggio aperto
  per il suo mittente): ai messaggi che arrivano in Posta in arrivo si applicano, dall'alto in basso, le regole
  che corrispondono. Condizioni su mittente, destinatari, oggetto, testo, allegati, rubrica (tutte, almeno una, o
  nessuna = ogni messaggio; più parole separate da virgole valgono come "o"); azioni: spostare in una cartella
  (anche nuova, creata da lì), nel cestino, inoltrare, segnare come letto, contrassegnare, fermare le regole
  successive. Più regole insieme: la prima cartella vince, gli inoltri si sommano in un solo messaggio. "Applica
  ai messaggi già arrivati" fa lo stesso sui messaggi già in Posta in arrivo, senza inoltri. **Importa da
  Outlook** legge le regole di Outlook classico (stesso meccanismo della rubrica) e le traduce: le eccezioni
  diventano condizioni "non contiene", le cartelle si ritrovano per nome o si creano sul server (anche quelle
  "solo questo computer"); le regole con condizioni che Postamon non conosce non si importano, perché varrebbero
  per più messaggi.
- **Risposte automatiche** secondo la situazione: in un periodo (ferie, chiusure), fuori dall'orario di lavoro
  della settimana (una o due fasce per giorno) o finché sono accese (assenza). Modelli pronti con date e orari
  scritti nel testo, che seguono le modifiche. Partono se la situazione vale sia all'arrivo sia quando Postamon
  tratta il messaggio; con più risposte valide vince il periodo, poi l'assenza, poi il fuori orario. Mai a
  newsletter, liste, avvisi automatici, altre risposte automatiche (RFC 3834) e indirizzi "noreply"; allo stesso
  mittente al massimo una ogni N giorni; oggetto "Risposta automatica: …", con `Auto-Submitted: auto-replied`.
  Quando una è accesa a mano o per un periodo in corso, la barra laterale lo ricorda.
- **Come girano**: Aruba non offre ManageSieve (porta 4190 chiusa, provato il 29/10/2026), quindi regole e
  risposte le applica Postamon, quando la posta arriva e Postamon è aperto (alla riapertura tratta quella
  arrivata nel frattempo). Ogni messaggio passa una volta sola: l'archivio tiene il segno dell'ultimo guardato
  (alla prima apertura di una casella la posta che c'è non si tocca) e sul server il messaggio prende la parola
  chiave `$Postamon`, così un altro Postamon con le stesse regole non inoltra né risponde una seconda volta. Gli
  inoltri portano `X-Postamon-Forwarded` per non girare in tondo. Inoltri e risposte hanno la copia in Posta
  inviata; il **Registro** dice che cosa è stato fatto a quale messaggio. Le regole stanno in `rules.json`, una
  voce per casella.
- **Jev** (voce «Jev» nella barra laterale): domande a risposta chiusa a Jev di TypeSafe AI su ogni messaggio
  che arriva in Posta in arrivo, per smistarlo. Tre tipi: scelta fra più risposte, sì o no, punteggio su una
  scala. Per ogni risposta si sceglie che cosa fa Postamon: spostare in una cartella, segnare come letto,
  contrassegnare (mai cestino né inoltro). L'azione parte solo se Jev è sicuro almeno quanto la **soglia** della
  domanda; sotto, il messaggio resta dov'è. Le domande girano nel giro delle regole, dopo di loro: se una regola
  ha già spostato o cestinato il messaggio Jev non si chiama. Una chiamata per messaggio con tutte le domande
  accese; a TypeSafe vanno mittente, destinatari, oggetto, se ci sono allegati e il testo nuovo (senza
  citazioni, al massimo 6.000 caratteri). Ogni messaggio si chiede **una volta sola**: quelli a cui Jev ha già
  risposto (dalla posta in arrivo o da una prova) sono segnati nella tabella `jev_asked` e non si richiedono più,
  nemmeno se restano in Posta in arrivo o se si svuotano i risultati. **Prova** fa tutte le domande accese più
  quella aperta, anche non salvate, sugli ultimi 10/25/50 messaggi di Posta in arrivo non ancora visti, senza
  spostare niente né creare da fare: i **Risultati** mostrano risposta, sicurezza, probabilità e costo, e le
  prove si applicano da lì. Prove ripetute scorrono così tutta Posta in arrivo, lasciando solo le incerte.
  La chiave di TypeSafe sta nella Gestione credenziali di Windows («Postamon» /
  «TypeSafe API»; Postamon Dev usa la sua o, finché non ce l'ha, legge quella dell'installato). Le domande stanno
  in `jev.json`, i risultati nella tabella `jev_log` dell'archivio. Il formato della richiesta (`POST
  https://api.typesafe.ai/v1/systemone`, `{ model, state, questions }`) viene dai client della comunità: la
  lettura delle risposte tollera i campi che mancano, e «Prova la chiave» fa una chiamata vera per verificarlo.
  `POSTAMON_JEV_URL` (solo build di sviluppo) manda le chiamate a un altro indirizzo.
  - **Resta in Posta in arrivo se incerto**: con la spunta sulla domanda, se Jev non è sicuro di quella
    domanda (o non risponde) il messaggio non si sposta e non si segna come letto, anche se un'altra domanda
    sicura lo sposterebbe; contrassegno e da fare delle risposte sicure valgono comunque. Nei risultati compare
    «Resta in Posta in arrivo: Jev non è sicuro di…».
  - **Avvisi**: un messaggio che Jev sposta in un'altra cartella lasciandolo da leggere si annuncia lo stesso
    («oggetto · in «Archivio»»); quelli segnati come letti o finiti in Posta indesiderata no. Per i messaggi
    spostati dalle regole resta com'era: non si annunciano.
  - **Reazione per chi è in rubrica**: ogni risposta può avere una reazione diversa quando il mittente è nella
    rubrica (di solito più morbida), e ogni domanda una soglia diversa per loro (di solito più alta). A Jev il
    mittente arriva con «(è nella rubrica)».
  - **Colleghi**: chi scrive dallo stesso dominio della casella (non Gmail, Libero, Outlook e simili, non le PEC)
    è un collega. Conta come in rubrica (stessa soglia) e a Jev arriva con «(un collega: …)». Se a un collega
    tocca una risposta con la reazione per la rubrica, come spam o pubblicità, la mail non esce da Posta in
    arrivo e resta da leggere: capita quando un collega gira un volantino o una bozza da controllare. Nei
    risultati: «Resta in Posta in arrivo: per Jev è «Pubblicità», ma la manda un collega».
  - **Da fare da Jev**: l'azione «Aggiungi ai da fare» crea un da fare dalla mail. Scadenza (giorni dall'arrivo)
    e inizio del titolo stanno sulle risposte e valgono anche se il da fare lo crea un'altra domanda: la scadenza
    più vicina vince, il titolo lo dà la prima. Jev non scrive testo, quindi «che cosa» ed «entro quando» sono
    domande a scelta. Niente da fare per una mail finita in Posta indesiderata.
  - **Domande consigliate** (un pulsante), per tenere vuota Posta in arrivo: «Spam e pubblicità» (spam → Posta
    indesiderata e pubblicità → Promozioni, già letti; offerte con dati pensati per te → Offerte; posta normale →
    Archivio, da leggere; con chi è in rubrica soglia 90% e spam e pubblicità in Promozioni da leggere; quello che
    gira un collega è posta normale anche se dentro c'è pubblicità) più «Da fare: c'è qualcosa?» (anche
    «guardare o controllare qualcosa che mi mandano»), «Da fare: che cosa» (inizio del titolo, con «Controllare»)
    e «Da fare: entro quando» (scadenza). «Spam e
    pubblicità» e «Da fare: c'è qualcosa?» hanno la spunta «resta in Posta in arrivo se incerto», così lì restano
    solo le mail incerte. Crea le cartelle Promozioni, Offerte e Archivio se mancano (l'archivio della casella, se
    c'è, va bene); premuto di nuovo rifà le domande con lo stesso nome invece di raddoppiarle.
- **Da fare** (voce «Da fare» nella barra laterale, col numero di quelli aperti, giallo se qualcuno scade oggi o
  è scaduto): elenco per scadenza (scaduti, oggi, domani, entro una settimana, più avanti, senza scadenza) e
  fatti. Si aggiungono a mano, dal pulsante sul messaggio aperto o da Jev; da una mail il titolo è l'oggetto
  senza «R:»/«I:», le note l'inizio del testo nuovo. Il pulsante con la busta riapre la mail, ritrovata dal
  Message-ID anche dopo uno spostamento. Stanno nella tabella `todos` dell'archivio, una casella per volta, e
  restano anche se la casella si toglie e si rimette.
- **Barra del titolo nel colore dell'app** (Windows 11): la barra di Windows prende il grigio-azzurro della
  fascia in alto, così a finestra ingrandita non c'è stacco; pulsanti, aggancio ai bordi e doppio clic restano
  quelli di sistema. Su Windows 10 resta la barra normale.
- **Password** nella Gestione credenziali di Windows, mai su file.
- **Link email** (`mailto:`): a ogni avvio la versione installata si registra, per l'utente, fra i programmi che
  aprono i link email, così Windows la propone quando se ne clicca uno (in un sito, in un PDF, in un altro
  programma). Il link diventa un nuovo messaggio nello spazio di lavoro aperto, con destinatari, Cc, Ccn, oggetto
  e testo; gli allegati che qualche link prova a indicare (`attach=`) no. Se Postamon è già aperto il link arriva
  lì; se si sta scrivendo un altro messaggio, aspetta che lo si chiuda. Windows non lascia che un programma si
  renda predefinito da solo: dal menu della casella, **Apri i link email con Postamon** apre la pagina di
  Impostazioni dove sceglierlo. La disinstallazione toglie la registrazione (`src-tauri/windows/hooks.nsh`); le
  copie di sviluppo (`tauri dev`) non si registrano, per non prendere il posto di quella installata.
- **Simbolo sull'icona nella barra delle applicazioni** (Windows): il numero dei messaggi da leggere in Posta in
  arrivo, di tutte le caselle, arrivati da chi è nella rubrica di quella casella; se da leggere ci sono solo
  messaggi di altri (o più vecchi di quelli in archivio, di cui non si sa il mittente), un pallino senza numero;
  niente se non c'è niente da leggere. Comando `unread_badge`, disegno in `src/badge.ts` (rosso dei numeri delle
  caselle, alla scala dello schermo), aggiornato a ogni cambio di contatori o rubrica.
- **Condividi con Postamon** (tasto destro su uno o più file in Esplora risorse; in Windows 11 sotto "Mostra
  altre opzioni"): apre un messaggio nuovo nello spazio di lavoro aperto con i file allegati; con un file solo
  l'oggetto è il suo nome. Se si sta già scrivendo un messaggio, aspetta che lo si chiuda. La versione installata
  aggiunge la voce a ogni avvio, per l'utente (`HKCU\Software\Classes\*\shell\Postamon.condividi`), e la
  disinstallazione la toglie. Esplora risorse avvia Postamon una volta per file: ogni avvio lascia i suoi file in
  una cartella d'attesa (`%TEMP%\Postamon\condivisi-…`, una per eseguibile) e l'evento `share` parte quando
  smettono di arrivare, così i file scelti insieme vanno nello stesso messaggio anche a Postamon chiuso. Nel
  menu compatto di Windows 11 e nella finestra "Condividi" di Windows entrano solo le app con un'identità di
  pacchetto: un pacchetto "sparse" accanto all'exe va bene, ma deve essere firmato con un certificato fidato dal
  PC (quello non firmato Windows lo rifiuta: "un pacchetto non firmato non può includere attivazioni
  eseguibili", provato il 10/11/2026 su Windows 11 25H2).

Scorciatoie: `Ctrl+N` nuovo messaggio, `F5` aggiorna, frecce su/giù nell'elenco, `Canc` elimina,
`Ctrl+Invio` invia, `Ctrl+S` salva in Bozze, `Esc` chiude la finestra di scrittura.

## Installazione e aggiornamenti

**Installer**: `Postamon_<versione>_x64-setup.exe`, in italiano, per l'utente che lo lancia (in
`%LOCALAPPDATA%\Postamon`, senza diritti di amministratore), con la voce nel menu Start. I dati restano in
`%APPDATA%\it.dimensionesalotto.postamon`, quindi reinstallare o aggiornare non tocca caselle né posta. Si apre un
solo Postamon alla volta: un secondo avvio porta in primo piano la finestra che c'è già. L'installer non è firmato
con un certificato di sviluppatore: se arriva da internet Windows mostra "PC protetto" (Ulteriori informazioni →
Esegui comunque); copiato dalla rete o da una chiavetta di solito no.

**Aggiornamenti automatici**: Postamon controlla 30 secondi dopo l'avvio e poi ogni 4 ore
`https://<server della chat>/api/aggiornamenti/latest.json` (il server della chat di una delle caselle, altrimenti
quello predefinito della compilazione, vedi "Configurazione locale"). Se c'è una versione nuova la scarica in sottofondo e in alto compare "Postamon x.y.z è pronto"
con **Riavvia e aggiorna**: l'installer gira con una piccola barra di avanzamento e riapre Postamon aggiornato.
Ogni pacchetto è firmato (minisign, versione compresa) con la chiave in `~\.tauri\postamon.key`: un pacchetto
senza quella firma non si installa. La chiave pubblica è in `src-tauri/tauri.conf.json`.

> **La chiave privata `~\.tauri\postamon.key` va conservata in un posto sicuro (copia fuori da questo PC).** Senza
> quella non si possono più pubblicare aggiornamenti: i Postamon installati andrebbero reinstallati a mano con una
> versione che porta una chiave nuova.

### Pubblicare: `pm ship`

`scripts/pm` (bash, per Git Bash, sul modello di `c4` di c4shopper) porta a tutti quello che c'è in `main`. La
prova si fa prima, in locale, con Postamon Dev (vedi "Sviluppo"):

```sh
pm status                  # versione nel codice e pubblicata, commit da pubblicare, server della chat
pm ship                    # chiede versione (patch/minor/major) e nota per i colleghi
pm ship minor -m "Rubrica e pannello Claude"
pm server                  # solo il server della chat
pm rollback server         # rimette il server della chat di prima
pm rollback app            # il server torna a proporre la versione di prima
```

`pm ship` si ferma prima di toccare qualsiasi cosa se non si è su `main`, ci sono modifiche non committate, `main` è
indietro rispetto a GitHub, il server non si raggiunge o i test (`npm run check`, `cargo test` dell'app e del
server) non passano. Poi controlla, nell'ordine, le due cose che poi aggiorna:

1. **Server della chat**: va aggiornato se `server/` è cambiato dal commit da cui è compilato (lo tiene in
   `~/postamon-interno/commit`), se quel commit non si sa o se il server non risponde. Viene prima perché l'app
   nuova può averne bisogno, ed è lui a distribuirla.
2. **App**: sul server deve esserci l'ultima versione. Se ci sono commit dell'app dopo l'ultimo tag `v*` serve una
   versione nuova; se l'ultimo tag non è mai arrivato sul server (un ship interrotto, un invio fallito) va
   ripubblicato, con l'installer già compilato o ricompilandolo uguale. Se l'app non è cambiata non si fa una
   versione nuova: i colleghi reinstallerebbero la stessa.

Mostra cosa farà e, con la conferma, pusha `main` e poi:

1. server: lo compila per Linux, lo carica, lo riavvia e controlla che risponda; se non risponde rimette da solo
   quello di prima (`postamon-interno.prima`);
2. app: scrive la versione, compila l'installer firmato, fa il commit `Postamon x.y.z` e il tag `vx.y.z`, li pusha
   e carica installer e `latest.json` sul server.

`pm rollback app` non riporta indietro chi si è già aggiornato (Postamon non torna a una versione più vecchia):
ferma la versione per gli altri. Per correggerla si pubblica una versione nuova.

Il motore della compilazione è `scripts\pubblica.ps1`, che si può usare anche da solo:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\pubblica.ps1 -Versione 0.2.0 -Note "Cosa cambia"
```

Scrive la versione (`tauri.conf.json`, `Cargo.toml`, `package.json`, `package-lock.json`) e compila in
`src-tauri\target\dist` (non tocca un Postamon aperto da `target\release`); l'installer da dare ai colleghi è
`src-tauri\target\dist\release\bundle\nsis\Postamon_<versione>_x64-setup.exe`. Sul server i file stanno in
`~/postamon-interno/dati/aggiornamenti/`; `latest.json` si carica per ultimo e porta solo il nome
dell'installer, che il server completa con il proprio indirizzo, e quello di prima resta in `latest.prima.json`.
`-SenzaInvio` si ferma dopo la compilazione, `-SoloInvio` carica una versione già compilata.

### Configurazione locale

Gli indirizzi della rete aziendale non stanno nella repo: vanno in `postamon.local.json` nella radice, escluso da
git (modello in `postamon.esempio.json`):

```json
{
  "serverChat": "chat.azienda.lan:8790",
  "utenteSsh": "utente",
  "chiaveSsh": "~\\.ssh\\id_ed25519"
}
```

- `serverChat`: server della chat proposto all'attivazione e usato per gli aggiornamenti finché nessuna casella è
  collegata. Lo legge `src-tauri/build.rs` alla compilazione (la variabile `POSTAMON_SERVER_CHAT` ha la
  precedenza); senza, l'utente lo scrive nella schermata "Attiva la chat".
- `utenteSsh`, `chiaveSsh`: accesso al server per `scripts/pm` e `scripts\pubblica.ps1` (in questo sovrascrivibili
  con `-Server`, `-Utente`, `-ChiaveSsh`). Il server è l'host di `serverChat`.

## Server delle caselle aziendali

Aruba con i nomi del gestore, accesso con indirizzo email e password (già proposti alla configurazione):

| | Server | Porta |
|---|---|---|
| Ricezione (IMAP, SSL) | `in.postassl.it` | 993 |
| Invio (SMTP, SSL) | `out.postassl.it` | 465 |

Sull'SMTP la porta 587 (e la 25) usa STARTTLS, tutte le altre la connessione cifrata da subito.

## Sviluppo

```sh
npm install
pm dev                     # Postamon Dev, con ricarica automatica (uguale a: npm run app)
npm run check              # controllo dei tipi TypeScript
cd src-tauri && cargo test # test del motore
npx tauri build --no-bundle  # src-tauri/target/release/postamon.exe (senza installer né firma)
```

**Postamon Dev** è l'app di sviluppo: `tauri dev` con `src-tauri/tauri.dev.conf.json`. Ha lo stesso logo in arancio e
viola (`src-tauri/icons-dev/`), il titolo "Postamon Dev" e un identificativo suo
(`it.dimensionesalotto.postamon.dev`), quindi gira accanto al Postamon installato senza toccarlo:

- cartella dati propria, `%APPDATA%\it.dimensionesalotto.postamon.dev`. La prima volta parte con le caselle del
  Postamon installato (copia il suo `accounts.json`: l'elenco e le firme, non la posta, che riscarica);
- le compilazioni di sviluppo tengono password e accesso alla chat sotto altri nomi nella Gestione credenziali
  (`Postamon Dev`, `Postamon Dev-interno`). Finché una casella non ha una password sua, usano quella del Postamon
  installato, solo in lettura: togliere o cambiare una casella in Postamon Dev non tocca l'installato;
- si collegano a Claude come `postamon-dev`, non si aggiornano da sole e non si registrano per i link email.

L'interfaccia si aggiorna a ogni salvataggio senza riavviare; una modifica al Rust ricompila e riapre la finestra.
`npm run tauri dev` senza la configurazione di sviluppo avrebbe l'identificativo del Postamon installato: se quello
è aperto, si limita a portarlo in primo piano.

`POSTAMON_DATA_DIR=<cartella>` fa usare all'app una cartella dati diversa, utile per le prove.

### Prova completa con un server di posta di test

```sh
docker run -d --name postamon-greenmail -p 3993:3993 -p 3465:3465 \
  -e GREENMAIL_OPTS="-Dgreenmail.setup.test.all -Dgreenmail.hostname=0.0.0.0 -Dgreenmail.users=marco:segreta@localhost -Dgreenmail.users.login=email" \
  greenmail/standalone
cd src-tauri
POSTAMON_E2E=1 cargo test e2e                       # invio, sincronizzazione, apertura, flag, inviata, cestino
POSTAMON_SEED=<cartella> cargo test seed_demo       # cartella dati con messaggi di esempio
POSTAMON_DATA_DIR=<cartella> npm run app            # (dalla radice) Postamon Dev su quei dati
```

## Struttura

| File | Contenuto |
|---|---|
| `src-tauri/src/imap.rs` | connessione, cartelle, sincronizzazione, flag, cestino, copia in inviata |
| `src-tauri/src/smtp.rs` | composizione MIME e invio |
| `src-tauri/src/signatures.rs` | elenco delle firme, pulizia dell'HTML, import da Outlook, immagini come `cid:` |
| `src-tauri/src/render.rs` | lettura MIME, pulizia dell'HTML, testo per anteprime e citazioni |
| `src-tauri/src/store.rs` | archivio locale SQLite, rubrica compresa |
| `src-tauri/src/outlook.rs`, `outlook.ps1`, `outlook-rules.ps1` | lettura di rubrica e regole di Outlook (COM via PowerShell) e sua chiusura |
| `src-tauri/src/rules.rs` | regole e risposte automatiche: condizioni, situazioni, applicazione alla posta in arrivo |
| `src-tauri/src/jev/` | Jev di TypeSafe: domande, chiave, chiamate all'API, prove e risultati |
| `src-tauri/src/todos.rs` | da fare: creazione da una mail, scadenze, comandi |
| `src-tauri/src/accounts.rs` | caselle e password |
| `src-tauri/src/sync.rs` | controllo periodico e notifiche |
| `src-tauri/src/update.rs` | aggiornamenti automatici dal server della chat |
| `src-tauri/src/mailto.rs` | link email: lettura del link e registrazione in Windows |
| `src-tauri/src/share.rs` | "Condividi con Postamon": voce nel menu dei file e file in attesa |
| `src-tauri/src/chrome.rs` | colore della barra del titolo di Windows |
| `src-tauri/src/addons.rs` | add-on: catalogo firmato, installazione, server locale isolato, dati |
| `src-tauri/src/claude/` | Claude: server MCP (`--mcp`), strumenti, conferme, Claude Code e pannello |
| `scripts/pm` | sviluppo e pubblicazione da terminale: `pm dev`, `pm status`, `pm ship`, `pm rollback` |
| `scripts/pubblica.ps1` | installer firmato e pubblicazione di una versione (lo usa `pm ship`) |
| `src-tauri/tauri.dev.conf.json`, `src-tauri/icons-dev/` | Postamon Dev: nome, identificativo e logo dell'app di sviluppo |
| `src-tauri/src/commands.rs` | comandi chiamati dall'interfaccia |
| `src/` | interfaccia React |
| `addons/` | sorgenti degli add-on (non entrano nella build) |
| `sdk/` | libreria e stile serviti agli add-on |
| `scripts/addons.mjs`, `scripts/pubblica-addon.ps1` | controllo, pacchetti e pubblicazione del catalogo degli add-on |

## Chat interna

"Chat interna" nella barra laterale: chat a due e di gruppo fra colleghi, messaggi istantanei e allegati di
qualunque dimensione che restano nella rete aziendale. Ogni casella ha la sua chat (il suo spazio di lavoro):
l'account è l'indirizzo email e si attiva con un clic, perché la password, che il server verifica su Aruba,
Postamon la conosce già. Le sessioni delle caselle restano collegate insieme in sottofondo (`interno.json`, un
token per casella nella Gestione credenziali). Chi è spento riceve tutto alla riaccensione. Gli allegati ricevuti si aprono con le app ArtCraft come quelli
della posta.

Il server è `server/` (crate `postamon-interno`, Rust: axum, SQLite, LDAP):

- **Certificato**: autofirmato, generato alla prima partenza in `dati/`; Postamon ne fissa l'impronta SHA-256 al
  primo accesso e poi rifiuta qualunque altro certificato.
- **Accesso** (`[imap]` nella configurazione): email e password si verificano con un accesso IMAP su TLS a
  `in.postassl.it` (AUTHENTICATE PLAIN, poi LOGOUT); la password non si conserva. Sono ammessi solo gli indirizzi
  dei domini in `allowed_domains`. I colleghi compaiono in rubrica dal loro primo accesso. Il codice supporta anche
  l'accesso con l'account del dominio (`[ldap]`), oggi non usato.
- **Allegati**: caricati a blocchi da 4 MB (`PUT /api/uploads/{id}?offset=`) e scaricati con `Range`: se la
  connessione cade si riprende da dove si era arrivati.
- **Tempo reale**: WebSocket `/api/ws`; Postamon si ricollega da solo e mostra una notifica di Windows quando non
  è in primo piano.
- **Aggiornamenti di Postamon**: `GET /api/aggiornamenti/latest.json` e `/api/aggiornamenti/<installer>`, senza
  accesso, dalla cartella `dati/aggiornamenti/` (vedi "Installazione e aggiornamenti"). Senza `latest.json`
  risponde 204, cioè "niente di nuovo".
- **Pagina di download** (`server/src/scarica.rs`): `https://<server>/scarica` (anche solo `https://<server>/`)
  mostra l'ultima versione per Windows e per Android, letta dallo stesso `latest.json`, con un QR per scaricare
  l'APK dal telefono. `/scarica/windows` e `/scarica/android` portano sempre al file dell'ultima versione: sono
  gli indirizzi da usare nei collegamenti. Senza accesso, come gli aggiornamenti.

**Installazione** (Linux), cartella `~/postamon-interno/` dell'utente che lo fa girare: eseguibile,
`postamon-interno.toml` (modello in `server/deploy/postamon-interno.esempio.toml`), `dati/`, `interno.log`. Lo
tengono acceso `avvia.sh` (nel crontab dell'utente: `@reboot` e ogni 5 minuti) e `riavvia.sh` dopo un
aggiornamento. Gli utenti di prova facoltativi (`[[local_users]]`) hanno le password solo nel file di
configurazione sul server.

Aggiornare il server: `pm server` (o `pm ship`, che lo aggiorna quando `server/` è cambiato) compila, carica,
riavvia, controlla che risponda e tiene il server di prima per `pm rollback server`. A mano
(`<utente>@<server>` e la chiave come in `postamon.local.json`):

```sh
cd server
cargo test
cargo zigbuild --release --target x86_64-unknown-linux-musl   # serve zig nel PATH (pip install ziglang)
scp -i <chiave> target/x86_64-unknown-linux-musl/release/postamon-interno <utente>@<server>:postamon-interno/postamon-interno.nuovo
ssh -i <chiave> <utente>@<server> 'cd postamon-interno && mv postamon-interno.nuovo postamon-interno && chmod +x postamon-interno && ./riavvia.sh'
```

`scp` da Windows non porta il permesso di esecuzione: senza `chmod +x` il server non riparte.

Prova del client contro il server vero, con due utenti di prova: `POSTAMON_INTERNO_SERVER=<server>
POSTAMON_INTERNO_U1=<utente 1> POSTAMON_INTERNO_P1=… POSTAMON_INTERNO_U2=<utente 2> POSTAMON_INTERNO_P2=…
cargo test live_server_round_trip` (in `src-tauri`).

## Add-on

Funzioni in più che ognuno installa solo se gli servono, dal **marketplace** (icona del puzzle in basso nella
colonna delle caselle): un pulsante sul messaggio aperto, una vista nella barra laterale. Chi vuole scriverne uno
segue [ADDONS.md](ADDONS.md) e propone una pull request; come contribuire in generale: [CONTRIBUTING.md](CONTRIBUTING.md).

- **Il codice resta nel repo** (`addons/<id>/`) e non entra nella build. Dopo il merge,
  `scripts\pubblica-addon.ps1` lo impacchetta nel catalogo (release `addons` del repo su GitHub), firmato con
  `~\.tauri\postamon-addons.key`, una chiave diversa da quella degli aggiornamenti.
- **Installazione**: Postamon verifica la firma del catalogo e lo SHA-256 del pacchetto, mostra i permessi e
  installa in `%APPDATA%\it.dimensionesalotto.postamon\addons\<id>\`. Disattivare nasconde l'add-on, disinstallare
  lo cancella con i suoi dati.
- **Isolamento**: le pagine si servono da un server su 127.0.0.1 in un riquadro senza origine propria
  (`sandbox="allow-scripts allow-forms"`), con una Content-Security-Policy che vieta ogni collegamento esterno
  salvo i domini dichiarati con `network:`. L'add-on parla con Postamon solo con `postMessage`
  (`sdk/postamon-addon.js`) e ottiene solo ciò che i permessi concedono; la pagina principale impedisce ai
  riquadri di navigare fuori da 127.0.0.1. Provato in WebView2: rete, interfaccia, localStorage e comandi di
  Tauri non sono raggiungibili dal riquadro.
- **Controllo automatico**: `node scripts/addons.mjs check` (lo esegue GitHub su ogni pull request, con le regole
  prese da `main`).

`POSTAMON_ADDONS_URL=<cartella con addons.json>/` fa leggere a Postamon un catalogo diverso da quello pubblicato,
per le prove (`scripts\pubblica-addon.ps1 -SenzaInvio` lo prepara in `dist-addons\`).

## Claude

Postamon usa Claude con l'**abbonamento dell'utente**, senza mai vedere l'account. Anthropic non permette alle app
di terzi di offrire l'accesso con Claude né di usare i piani Free/Pro/Max al posto dell'utente
([condizioni](https://code.claude.com/docs/en/legal-and-compliance)). L'abbonamento lo usano i programmi di
Anthropic, e Postamon dà loro i suoi strumenti con il Model Context Protocol (MCP), `src-tauri/src/claude/`:

- **Pannello «Claude»** (pulsante in alto a destra): avvia il Claude Code installato sul PC, così com'è, con
  `claude -p` in streaming. Ha solo gli strumenti di Postamon: niente comandi, file o internet, niente impostazioni
  né altri server MCP dell'utente. «Accedi» apre `claude auth login`. Il modello si sceglie in alto a destra nel
  pannello (Haiku di base): cambiandolo, la conversazione continua con il nuovo modello.
- **Messaggio aperto**: Claude sa quale messaggio hai aperto (nota in testa a ogni richiesta e strumento
  `current_message`, anche per Claude Desktop e Claude Code), e la riga sopra la casella di testo lo mostra. La «×»
  lo toglie finché resta aperto; aprendone un altro si torna alla regola. «Segui il messaggio aperto» accende o
  spegne la regola (si ricorda, `localStorage`): spenta, Claude vede solo la casella e un messaggio glielo si fa
  vedere con «Includi».
- **Claude mentre scrivi**: «Apri Claude» nel piede della finestra di scrittura apre il pannello accanto (la
  finestra si ferma al suo bordo e non perde niente, né aprendolo né chiudendolo). Finché il pannello è aperto
  Claude vede casella, destinatari, oggetto e testo del messaggio in scrittura (nota [Postamon] e
  `current_message`), e la riga sopra la casella di testo dice «In scrittura: …».
- **Bozze con Claude**: `edit_draft` senza uid cambia i campi del messaggio in scrittura sotto gli occhi
  dell'utente (che poi lo invia lui); con uid cambia una bozza salvata in Bozze, che Postamon risalva con gli
  allegati (nuovo uid). `send_draft` invia una bozza salvata dopo la conferma, come `send_email`, e la toglie da
  Bozze. La bozza aperta nella finestra di scrittura non si tocca sul server.
- **Cartelle nuove**: `create_folder` crea una cartella (al primo livello o dentro `parent`) dopo la conferma,
  che mostra nome, cartella madre e casella. Il nome sul server segue lo schema delle altre (`INBOX.Ricevute`
  sui server che le tengono dentro INBOX, con il loro separatore); prima di chiedere conferma rifiuta il nome
  vuoto, quelli già presenti accanto anche con maiuscole diverse, il separatore e `* % " \` (`imap::plan_folder`).
  Restituisce id, nome e cartella madre; le cartelle non si cancellano né si rinominano da Claude.
- **Smistamento con Claude** (`settings.rs`): `get_jev_settings` e `get_mail_rules` leggono le domande di Jev, le
  regole e le risposte automatiche della casella, con le cartelle; `save_jev_settings` e `save_mail_rules` le
  sostituiscono (elenco intero: quello che manca si toglie, senza id è nuovo) dopo la conferma, che elenca che cosa
  cambia campo per campo («soglia: 80 % → 90 %») e avvisa in rosso di inoltri, cestino e risposte automatiche
  accese. Se nel frattempo le impostazioni sono cambiate, il salvataggio non parte e Claude le rilegge.
  `test_sorting` dice come regole e Jev trattano un messaggio senza toccarlo: le regole che valgono, che cosa ha
  risposto Jev all'arrivo e, a richiesta (costa credito TypeSafe), che cosa risponde adesso, anche con domande o
  regole non ancora salvate. La sezione Jev e la finestra delle regole aperte si aggiornano da sole.
- **Finestra «Smistamento»** (icona sul messaggio ricevuto, `SortingFeedback.tsx`): mostra dov'è il messaggio, le
  regole che valgono e la risposta di Jev; si sceglie **Giusto** o **Sbagliato**, si scrive come deve essere e
  «Manda a Claude» apre il pannello con la richiesta e il riferimento al messaggio. Claude guarda, propone la
  modifica più piccola, la prova e chiede di salvarla.
- **Claude Desktop e Claude Code**: «Collega», nelle impostazioni del pannello, aggiunge Postamon ai loro server MCP
  (`claude_desktop_config.json`, con una copia di sicurezza, e `claude mcp add --scope user`). Avviano
  `postamon.exe --mcp <cartella dei dati>`, che risponde da solo a `initialize` e `tools/list` e passa le chiamate
  al Postamon aperto, aprendolo se è chiuso. Il passaggio avviene su un server locale con token (`claude/mcp.json`,
  rinnovato a ogni avvio).
- **Strumenti** (`tools.rs`): caselle, cartelle, elenco e ricerca nell'archivio, lettura di un messaggio (senza
  segnarlo letto), messaggio aperto, bozza nella finestra di scrittura, invio, segna, sposta, cestina, smistamento
  (Jev, regole, risposte automatiche, prova su un messaggio), add-on (elenco, installa, togli, attiva) e «mostra in
  Postamon».
- **Conferme** (`confirm.rs`): il testo delle email arriva a Claude e può contenere istruzioni di chiunque.
  Per questo inviare, spostare, cestinare, cambiare lo smistamento e installare o togliere add-on si confermano in
  Postamon, in una finestra
  che mostra tutto (per un invio anche «Modifica»). Lo strumento aspetta 45 s; se nessuno risponde, restituisce il
  numero della richiesta, da controllare con `request_status`. Il collegamento resta spento finché l'utente non
  lo accende.
- **Prima di distribuire il pannello**: Anthropic chiede a chi esegue Claude Code dentro un proprio prodotto di
  accettare i [Commercial Terms](https://www.anthropic.com/legal/commercial-terms). Ogni utente entra con il
  proprio account Claude.

`POSTAMON_CLAUDE_DESKTOP=<file>` fa usare a Postamon un file di configurazione di Claude Desktop di prova al posto
di quello vero.

## Prossime fasi

- Chat interna in uso: spostare il server su una macchina dedicata vicino al controller di dominio.
- Posta: conversazioni, bozze, ricerca sul server.

## ArtCraft

Postamon si appoggia alle app [ArtCraft](https://getartcraft.com) (github.com/storytold, MIT/Apache-2.0),
`src-tauri/src/craft.rs`:

- **Installazione.** All'avvio, se sul PC mancano programmi ArtCraft, Postamon propone di installarli
  ("caldamente raccomandato per l'utilizzo corretto di Postamon"). Scarica gli MSI ufficiali dalle release
  GitHub, ne controlla lo SHA-256 con `SHA256SUMS.txt` e li installa in silenzio con
  `INSTALLDESKTOPSHORTCUT=0`, cioè senza icone sul desktop: il launcher per l'utente, le app (in Programmi)
  tutte insieme con una sola conferma di amministratore.
- **Anteprima dentro Postamon.** Un clic su un allegato lo apre in un pannello con l'app adatta, più
  "Apri in <app>" (l'app installata, a finestra piena) e "Salva". Ogni app ha una versione web pensata per stare
  in un iframe: Postamon la scarica la prima volta (stesso controllo SHA-256, avanzamento a schermo) e la serve
  con l'allegato da un server su `127.0.0.1`, un'origine diversa dall'interfaccia. PdfCraft apre il file con
  `?file=`; le altre lo ricevono come un file trascinato. I tipi che nessuna app apre vanno al programma
  predefinito di Windows. Provato nell'app con PdfCraft (PDF) e PhotoCraft (JPEG).

| Tipo di allegato | App |
|---|---|
| PDF | PdfCraft |
| immagini (jpg, png, heic, psd, tiff…) | PhotoCraft |
| docx, doc, odt, rtf, md, txt | WordCraft |
| xlsx, xls, ods, csv | GridCraft |
| pptx | DeckCraft |
| svg, ai, eps | VectorCraft |
| wav, mp3, flac… | SoundCraft |
| mp4, mov, webm… | FilmCraft |
| dxf, dwg | CADCraft |

Prova nell'app senza server di posta (con cinque contatti in rubrica, uno è il mittente di una mail):
`POSTAMON_SEED_OFFLINE=<cartella> cargo test seed_offline` crea una
cartella dati con due messaggi (un PDF e una foto); poi `POSTAMON_DATA_DIR=<cartella>` sull'eseguibile.

Banco di prova delle anteprime nel browser:
`POSTAMON_CRAFT_SERVE=<secondi> POSTAMON_CRAFT_ROOT=<cartella> cargo test craft_serve -- --nocapture`
(gli indirizzi da aprire nel browser finiscono in `<cartella>/urls.json`).
