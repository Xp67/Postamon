import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  ChevronDown,
  ChevronRight,
  File,
  LoaderCircle,
  Paperclip,
  Save,
  Send,
  Signature as SignatureIcon,
  Sparkles,
  TriangleAlert,
  X,
} from "lucide-react";
import {
  api,
  errorText,
  type Account,
  type Attachment,
  type ComposeContext,
  type DraftRef,
  type FileInfo,
  type MsgRef,
  type Outgoing,
  type SendReport,
  type Signature,
} from "../api";
import { fileSize } from "../format";
import { SignatureHtml } from "./SignatureEditor";

export interface ComposeInit {
  accountId: string;
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  body: string;
  /** Citazione o messaggio inoltrato: va sotto la firma. */
  quote: string;
  signatureId: string | null;
  inReplyTo: string | null;
  references: string | null;
  reply: MsgRef | null;
  forward: MsgRef | null;
  forwardAttachments: Attachment[];
  /** File da allegare subito (percorsi), come quelli condivisi da Esplora risorse. */
  attachments?: string[];
  /** Bozza da cui si riparte: va sostituita quando si salva e tolta quando parte. */
  draft?: MsgRef | null;
  /** Allegati che stanno già nella bozza. */
  draftAttachments?: Attachment[];
  /** Bozza di un inoltro. */
  forwarded?: boolean;
}

interface Props {
  accounts: Account[];
  initial: ComposeInit;
  onClose: () => void;
  /** Inviato; `draft` è la bozza da cui veniva, ora tolta da Bozze. */
  onSent: (report: SendReport, draft: MsgRef | null) => void;
  /** Salvato in Bozze (`saved` assente se il server non l'ha ritrovata); `previous` è la versione tolta. */
  onDraftSaved: (saved: MsgRef | null, previous: MsgRef | null, closing: boolean) => void;
  /** Apre il pannello Claude accanto, senza chiudere la scrittura. */
  onOpenClaude: () => void;
  /** Il pannello Claude è aperto: la finestra gli lascia lo spazio a destra (px dal bordo). */
  claudeInset: number | null;
  /** Il messaggio com'è adesso, e la bozza salvata da cui viene, per Claude. */
  onLive: (live: ComposeContext, draft: MsgRef | null) => void;
}

/** Campi che Claude cambia con edit_draft nel messaggio in scrittura. */
interface ClaudeEdit {
  to?: string;
  cc?: string;
  bcc?: string;
  subject?: string;
  body?: string;
  attachments?: string[];
}

/** Quello che conta per sapere se ci sono modifiche da salvare. */
interface Snapshot {
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  body: string;
  quote: string;
  signatureId: string | null;
  files: string[];
  draftFiles: number[];
}

const snapshotKey = (s: Snapshot) => JSON.stringify(s);

/** Oltre questa soglia molti server dei destinatari rifiutano il messaggio. */
const RECIPIENT_LIMIT = 20 * 1024 * 1024;

export function Compose({ accounts, initial, onClose, onSent, onDraftSaved, onOpenClaude, claudeInset, onLive }: Props) {
  const [accountId, setAccountId] = useState(initial.accountId);
  const [to, setTo] = useState(initial.to);
  const [cc, setCc] = useState(initial.cc);
  const [bcc, setBcc] = useState(initial.bcc);
  const [showCopies, setShowCopies] = useState(initial.cc !== "" || initial.bcc !== "");
  const [subject, setSubject] = useState(initial.subject);
  const [body, setBody] = useState(initial.body);
  const [quote, setQuote] = useState(initial.quote);
  const forwarded = initial.forward !== null || !!initial.forwarded;
  // Un inoltro si legge subito; in una risposta la citazione resta chiusa.
  const [showQuote, setShowQuote] = useState(forwarded);
  const [signatureId, setSignatureId] = useState(initial.signatureId);
  const [signatureTouched, setSignatureTouched] = useState(false);
  const [signatures, setSignatures] = useState<Signature[] | null>(null);
  const [files, setFiles] = useState<FileInfo[]>([]);
  // Bozza sul server: dopo ogni salvataggio gli allegati stanno lì dentro,
  // compresi quelli del messaggio inoltrato.
  const [draft, setDraft] = useState<MsgRef | null>(initial.draft ?? null);
  const [draftFiles, setDraftFiles] = useState<Attachment[]>(initial.draftAttachments ?? []);
  const [forward, setForward] = useState(initial.forward);
  const [forwardFiles, setForwardFiles] = useState(initial.forwardAttachments);
  const [savingDraft, setSavingDraft] = useState(false);
  const [savedAt, setSavedAt] = useState<Date | null>(null);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState("");
  const [askSubject, setAskSubject] = useState(false);
  const [askDiscard, setAskDiscard] = useState(false);
  const [dragging, setDragging] = useState(false);
  const bodyRef = useRef<HTMLTextAreaElement>(null);
  const quoteRef = useRef<HTMLTextAreaElement>(null);

  // In risposta il cursore va in cima al testo, sopra firma e citazione.
  useEffect(() => {
    if (initial.to && bodyRef.current) {
      bodyRef.current.focus();
      bodyRef.current.setSelectionRange(0, 0);
    }
  }, [initial.to]);

  useEffect(() => {
    api
      .signatures()
      .then(setSignatures)
      .catch(() => {});
  }, []);

  // Testo e citazione crescono con quello che contengono: scorre tutto il
  // messaggio insieme, firma compresa, come arriverà.
  useLayoutEffect(() => {
    for (const el of [bodyRef.current, quoteRef.current]) {
      if (!el) continue;
      el.style.height = "auto";
      el.style.height = `${el.scrollHeight}px`;
    }
  }, [body, quote, showQuote]);

  // Cambiando casella si passa alla sua firma, se non è stata scelta a mano.
  const replying = initial.reply !== null || forwarded;
  const changeAccount = (id: string) => {
    setAccountId(id);
    const acc = accounts.find((a) => a.id === id);
    if (acc && !signatureTouched) setSignatureId(replying ? acc.signatureReply : acc.signatureNew);
  };
  const signature = signatures?.find((s) => s.id === signatureId) ?? null;

  const addPaths = async (paths: string[]) => {
    if (!paths.length) return;
    try {
      const info = await api.filesInfo(paths);
      setFiles((prev) => [...prev, ...info.filter((f) => !prev.some((p) => p.path === f.path))]);
    } catch (e) {
      setError(errorText(e));
    }
  };

  // Claude vede il messaggio com'è adesso (destinatari, oggetto, testo).
  useEffect(() => {
    onLive({ accountId, to, cc, bcc, subject, body }, draft);
    // onLive cambia a ogni giro dell'app: conta solo il contenuto.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [accountId, to, cc, bcc, subject, body, draft]);

  // Modifiche chieste a Claude (edit_draft senza uid): arrivano nei campi, sotto gli occhi dell'utente.
  useEffect(() => {
    const unlisten = listen<ClaudeEdit>("claude-compose-edit", ({ payload }) => {
      if (payload.to !== undefined) setTo(payload.to);
      if (payload.cc !== undefined) setCc(payload.cc);
      if (payload.bcc !== undefined) setBcc(payload.bcc);
      if (payload.cc || payload.bcc) setShowCopies(true);
      if (payload.subject !== undefined) setSubject(payload.subject);
      if (payload.body !== undefined) setBody(payload.body);
      if (payload.attachments?.length) void addPaths(payload.attachments);
    });
    return () => void unlisten.then((f) => f());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (initial.attachments?.length) void addPaths(initial.attachments);
    // Solo all'apertura.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // File trascinati sulla finestra mentre si scrive.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    getCurrentWebview()
      .onDragDropEvent((event) => {
        const p = event.payload;
        if (p.type === "enter" || p.type === "over") setDragging(true);
        else if (p.type === "leave") setDragging(false);
        else if (p.type === "drop") {
          setDragging(false);
          void addPaths(p.paths);
        }
      })
      .then((u) => (unlisten = u));
    return () => unlisten?.();
  }, []);

  const attach = async () => {
    const picked = await openDialog({ multiple: true, title: "Allega file" });
    if (picked) await addPaths(Array.isArray(picked) ? picked : [picked]);
  };

  const totalSize = useMemo(
    () => [...files, ...forwardFiles, ...draftFiles].reduce((s, f) => s + f.size, 0),
    [files, forwardFiles, draftFiles],
  );

  const snapshot: Snapshot = {
    to,
    cc,
    bcc,
    subject,
    body,
    quote,
    signatureId,
    files: files.map((f) => f.path),
    draftFiles: draftFiles.map((a) => a.index),
  };
  // Com'era all'apertura o all'ultimo salvataggio. I file condivisi da Esplora
  // risorse contano già come modifica: senza salvarli si perderebbero.
  const [saved, setSaved] = useState(() =>
    snapshotKey({
      to: initial.to,
      cc: initial.cc,
      bcc: initial.bcc,
      subject: initial.subject,
      body: initial.body,
      quote: initial.quote,
      signatureId: initial.signatureId,
      files: [],
      draftFiles: (initial.draftAttachments ?? []).map((a) => a.index),
    }),
  );
  const dirty = snapshotKey(snapshot) !== saved;

  const close = () => {
    if (dirty && !askDiscard) setAskDiscard(true);
    else onClose();
  };

  const outgoing = (): Outgoing => ({
    accountId,
    to,
    cc,
    bcc,
    subject,
    body,
    quote,
    // Una firma eliminata intanto non si manda; a elenco non ancora
    // arrivato decide il motore.
    signatureId: signatures === null ? signatureId : (signature?.id ?? null),
    attachments: files.map((f) => f.path),
    inReplyTo: initial.inReplyTo,
    references: initial.references,
    reply: initial.reply,
    forward,
  });
  const draftRef = (): DraftRef | null => draft && { ...draft, keep: draftFiles.map((a) => a.index) };

  const saveDraft = async (closing: boolean) => {
    if (savingDraft || sending) return;
    setSavingDraft(true);
    setError("");
    try {
      const previous = draft;
      const result = await api.saveDraft(outgoing(), draftRef(), forwarded);
      if (result.draft) {
        // Da qui in poi gli allegati stanno nella bozza salvata.
        setDraft(result.draft);
        setDraftFiles(result.attachments);
        setFiles([]);
        setForward(null);
        setForwardFiles([]);
        setSaved(snapshotKey({ ...snapshot, files: [], draftFiles: result.attachments.map((a) => a.index) }));
      } else {
        setSaved(snapshotKey(snapshot));
      }
      setSavedAt(new Date());
      setAskDiscard(false);
      onDraftSaved(result.draft, result.draft ? previous : null, closing);
      if (closing) onClose();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setSavingDraft(false);
    }
  };

  const send = async () => {
    if (sending || savingDraft) return;
    if (!subject.trim() && !askSubject) {
      setAskSubject(true);
      return;
    }
    setSending(true);
    setError("");
    try {
      const report = await api.send(outgoing(), draftRef());
      onSent(report, draft);
    } catch (e) {
      setError(errorText(e));
      setSending(false);
    }
  };

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Enter" && e.ctrlKey) {
      e.preventDefault();
      void send();
    } else if (e.key.toLowerCase() === "s" && e.ctrlKey) {
      e.preventDefault();
      void saveDraft(false);
    } else if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  };

  const title = initial.reply ? "Risposta" : forwarded ? "Inoltro" : "Nuovo messaggio";

  return (
    <div className="overlay" style={claudeInset !== null ? { right: claudeInset } : undefined}>
      <div className="dialog compose" onKeyDown={onKey} style={{ position: "relative" }}>
        <div className="dialog-head">
          <h3>
            {title}
            {draft && <span className="compose-draft-tag">Bozza</span>}
          </h3>
          <button className="btn btn-ghost icon-btn" onClick={close} aria-label="Chiudi">
            <X />
          </button>
        </div>

        <div className="field">
          <label>Da</label>
          {accounts.length > 1 ? (
            <select value={accountId} onChange={(e) => changeAccount(e.target.value)}>
              {accounts.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name ? `${a.name} <${a.email}>` : a.email}
                </option>
              ))}
            </select>
          ) : (
            <span className="field-static">
              {accounts[0]?.name ? `${accounts[0].name} <${accounts[0].email}>` : accounts[0]?.email}
            </span>
          )}
          <span />
        </div>
        <AddressField label="A" value={to} onChange={setTo} autoFocus={!initial.to}>
          {!showCopies && (
            <button className="btn btn-ghost btn-small" onClick={() => setShowCopies(true)}>
              Cc e Ccn
            </button>
          )}
        </AddressField>
        {showCopies && <AddressField label="Cc" value={cc} onChange={setCc} />}
        {showCopies && <AddressField label="Ccn" value={bcc} onChange={setBcc} />}
        <div className="field">
          <label htmlFor="compose-subject">Oggetto</label>
          <input
            id="compose-subject"
            value={subject}
            onChange={(e) => {
              setSubject(e.target.value);
              setAskSubject(false);
            }}
          />
          <span />
        </div>

        <div className="compose-scroll">
          <textarea
            ref={bodyRef}
            className="compose-body"
            value={body}
            onChange={(e) => setBody(e.target.value)}
            spellCheck
            lang="it"
          />

          <div className="compose-signature">
            <div className="compose-signature-head">
              <SignatureIcon />
              <select
                value={signature?.id ?? ""}
                aria-label="Firma"
                onChange={(e) => {
                  setSignatureId(e.target.value || null);
                  setSignatureTouched(true);
                }}
              >
                <option value="">Nessuna firma</option>
                {signatures?.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
              </select>
            </div>
            {signature && <SignatureHtml html={signature.html} />}
          </div>

          {initial.quote && (
            <div className="compose-quote">
              <button className="compose-quote-head" onClick={() => setShowQuote(!showQuote)} aria-expanded={showQuote}>
                {showQuote ? <ChevronDown /> : <ChevronRight />}
                <span className="compose-quote-title">
                  {forwarded ? "Messaggio inoltrato" : "Messaggio originale"}
                </span>
                {!showQuote && <span className="compose-quote-peek">{quote.split("\n")[0]}</span>}
              </button>
              {showQuote && (
                <textarea
                  ref={quoteRef}
                  className="compose-body compose-quote-body"
                  value={quote}
                  onChange={(e) => setQuote(e.target.value)}
                  spellCheck
                  lang="it"
                />
              )}
            </div>
          )}
        </div>

        {(files.length > 0 || forwardFiles.length > 0 || draftFiles.length > 0) && (
          <div className="compose-files">
            {forwardFiles.map((a) => (
              <div className="chip" key={`fw-${a.index}`} title="Allegato del messaggio inoltrato">
                <span className="chip-open">
                  <File className="kind" />
                  <span className="chip-text">
                    <span className="chip-name">{a.name}</span>
                    <span className="chip-size">{fileSize(a.size)}</span>
                  </span>
                </span>
              </div>
            ))}
            {draftFiles.map((a) => (
              <div className="chip" key={`bz-${a.index}`}>
                <span className="chip-open">
                  <File className="kind" />
                  <span className="chip-text">
                    <span className="chip-name">{a.name}</span>
                    <span className="chip-size">{fileSize(a.size)}</span>
                  </span>
                </span>
                <button
                  className="btn btn-ghost icon-btn"
                  aria-label={`Togli ${a.name}`}
                  onClick={() => setDraftFiles(draftFiles.filter((x) => x.index !== a.index))}
                >
                  <X />
                </button>
              </div>
            ))}
            {files.map((f) => (
              <div className="chip" key={f.path} title={f.path}>
                <span className="chip-open">
                  <File className="kind" />
                  <span className="chip-text">
                    <span className="chip-name">{f.name}</span>
                    <span className="chip-size">{fileSize(f.size)}</span>
                  </span>
                </span>
                <button
                  className="btn btn-ghost icon-btn"
                  aria-label={`Togli ${f.name}`}
                  onClick={() => setFiles(files.filter((x) => x.path !== f.path))}
                >
                  <X />
                </button>
              </div>
            ))}
          </div>
        )}

        {totalSize > RECIPIENT_LIMIT && (
          <div className="compose-warning">
            <TriangleAlert />
            Allegati per {fileSize(totalSize)}: molti server rifiutano i messaggi oltre 20-25 MB.
          </div>
        )}
        {askSubject && (
          <div className="compose-warning">
            <TriangleAlert />
            Manca l'oggetto. Premi di nuovo Invia per mandarlo così.
          </div>
        )}
        {askDiscard && (
          <div className="compose-warning">
            <TriangleAlert />
            <span className="grow" style={{ flex: 1 }}>
              {draft ? "Le modifiche alla bozza non sono salvate." : "Il messaggio non è stato inviato."}
            </span>
            <button className="btn btn-small btn-primary" onClick={() => void saveDraft(true)} disabled={savingDraft}>
              {savingDraft ? <LoaderCircle className="spin" /> : <Save />}
              Salva in Bozze
            </button>
            <button className="btn btn-small btn-danger" onClick={onClose} disabled={savingDraft}>
              {draft ? "Scarta le modifiche" : "Scarta"}
            </button>
            <button className="btn btn-small" onClick={() => setAskDiscard(false)}>
              Continua a scrivere
            </button>
          </div>
        )}
        {error && (
          <div style={{ padding: "10px 18px 0" }}>
            <div className="form-error">{error}</div>
          </div>
        )}

        <div className="compose-foot">
          <button className="btn btn-primary" onClick={() => void send()} disabled={sending}>
            {sending ? <LoaderCircle className="spin" /> : <Send />}
            {sending ? "Invio in corso…" : "Invia"}
          </button>
          <button className="btn" onClick={() => void attach()} disabled={sending}>
            <Paperclip />
            Allega
          </button>
          <button
            className="btn"
            onClick={() => void saveDraft(false)}
            disabled={sending || savingDraft}
            title="Salva nella cartella Bozze (Ctrl+S)"
          >
            {savingDraft ? <LoaderCircle className="spin" /> : <Save />}
            {savingDraft ? "Salvataggio…" : "Salva bozza"}
          </button>
          <button
            className="btn"
            onClick={onOpenClaude}
            title="Apri Claude accanto: vede destinatari, oggetto e testo di questo messaggio"
          >
            <Sparkles />
            Apri Claude
          </button>
          <span className="grow" />
          {savedAt && !dirty && (
            <span className="compose-saved">
              Salvata in Bozze alle {savedAt.toLocaleTimeString("it-IT", { hour: "2-digit", minute: "2-digit" })}
            </span>
          )}
        </div>

        {dragging && <div className="drop-hint">Rilascia qui i file da allegare</div>}
      </div>
    </div>
  );
}

/**
 * Divide "Mario <m@x.it>, \"Rossi, Anna\" <a@x.it>; b@x.it" sulle virgole e sui
 * punti e virgola fuori da virgolette e < >, come fa il motore all'invio.
 */
function splitAddresses(value: string): string[] {
  const out: string[] = [];
  let current = "";
  let quoted = false;
  let angle = false;
  for (const c of value) {
    if (c === '"') quoted = !quoted;
    else if (c === "<" && !quoted) angle = true;
    else if (c === ">" && !quoted) angle = false;
    else if ((c === "," || c === ";") && !quoted && !angle) {
      out.push(current);
      current = "";
      continue;
    }
    current += c;
  }
  out.push(current);
  return out;
}

const joinAddresses = (list: string[]) =>
  list
    .map((s) => s.trim())
    .filter(Boolean)
    .join(", ");

/** Nome da mostrare nell'etichetta (l'indirizzo se manca) e indirizzo. */
function addressParts(entry: string): { label: string; address: string } {
  const m = entry.match(/^\s*"?([^"<]*?)"?\s*<([^>]*)>\s*$/);
  if (m) return { label: m[1].trim() || m[2].trim(), address: m[2].trim() };
  return { label: entry.trim(), address: entry.trim() };
}

const looksLikeAddress = (address: string) => /^[^\s@<>,;"]+@[^\s@<>,;"]+$/.test(address);

/**
 * Campo indirizzi: ogni indirizzo completo è un'etichetta con la sua × per
 * toglierlo; si scrive in coda, con i suggerimenti presi dalla posta già
 * ricevuta. Virgola, punto e virgola, Invio o uscire dal campo chiudono
 * l'indirizzo scritto; Backspace a campo vuoto riapre l'ultimo per correggerlo.
 */
function AddressField({
  label,
  value,
  onChange,
  autoFocus,
  children,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  autoFocus?: boolean;
  children?: React.ReactNode;
}) {
  const [text, setText] = useState("");
  const [suggestions, setSuggestions] = useState<string[]>([]);
  const [active, setActive] = useState(0);
  const [focused, setFocused] = useState(false);
  const input = useRef<HTMLInputElement>(null);

  const tokens = splitAddresses(value)
    .map((t) => t.trim())
    .filter(Boolean);
  // Quello che si sta scrivendo è l'ultimo pezzo del valore; il resto sono etichette.
  const typing = text.trim() !== "" && tokens[tokens.length - 1] === text.trim();
  const chips = typing ? tokens.slice(0, -1) : tokens;
  const current = typing ? text : "";
  const query = current.trim();

  useEffect(() => {
    if (query.length < 2) {
      setSuggestions([]);
      return;
    }
    let alive = true;
    const t = window.setTimeout(() => {
      api
        .contacts(query)
        .then((list) => {
          if (alive) {
            setSuggestions(list.filter((s) => !value.includes(s)));
            setActive(0);
          }
        })
        .catch(() => {});
    }, 120);
    return () => {
      alive = false;
      window.clearTimeout(t);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [query]);

  const update = (nextChips: string[], nextText: string) => {
    setText(nextText);
    onChange(joinAddresses([...nextChips, nextText]));
  };

  const write = (raw: string) => {
    const parts = splitAddresses(raw.trimStart());
    const done = parts.slice(0, -1).map((p) => p.trim()).filter(Boolean);
    update([...chips, ...done], parts[parts.length - 1].trimStart());
  };

  // L'indirizzo scritto diventa un'etichetta (il valore non cambia).
  const commit = () => {
    if (query) update([...chips, query], "");
  };

  const pick = (s: string) => {
    update([...chips, s], "");
    setSuggestions([]);
    input.current?.focus();
  };

  const remove = (index: number) => {
    update(
      chips.filter((_, i) => i !== index),
      current,
    );
    input.current?.focus();
  };

  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (suggestions.length) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setActive((a) => Math.min(suggestions.length - 1, a + 1));
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setActive((a) => Math.max(0, a - 1));
        return;
      }
      if ((e.key === "Enter" && !e.ctrlKey) || e.key === "Tab") {
        e.preventDefault();
        pick(suggestions[active]);
        return;
      }
      if (e.key === "Escape") {
        e.stopPropagation();
        setSuggestions([]);
        return;
      }
    }
    if (e.key === "Enter" && !e.ctrlKey && query) {
      e.preventDefault();
      commit();
    } else if (e.key === "Tab" && query) {
      commit();
    } else if (e.key === "Backspace" && current === "" && chips.length > 0) {
      e.preventDefault();
      update(chips.slice(0, -1), chips[chips.length - 1]);
    }
  };

  return (
    <div className="field">
      <label onClick={() => input.current?.focus()}>{label}</label>
      <div className="address-box" onMouseDown={(e) => e.target === e.currentTarget && e.preventDefault()} onClick={() => input.current?.focus()}>
        {chips.map((entry, i) => {
          const { label: name, address } = addressParts(entry);
          return (
            <span
              key={`${i}-${entry}`}
              className={`address-chip ${looksLikeAddress(address) ? "" : "invalid"}`}
              title={looksLikeAddress(address) ? entry : `${entry}: indirizzo non valido`}
            >
              <span className="address-chip-name">{name}</span>
              <button
                type="button"
                aria-label={`Togli ${entry}`}
                title={`Togli ${address}`}
                onClick={(e) => {
                  e.stopPropagation();
                  remove(i);
                }}
              >
                <X />
              </button>
            </span>
          );
        })}
        <input
          ref={input}
          value={current}
          aria-label={label}
          autoFocus={autoFocus}
          onChange={(e) => write(e.target.value)}
          onKeyDown={onKey}
          onFocus={() => setFocused(true)}
          onBlur={() =>
            window.setTimeout(() => {
              setFocused(false);
              setText((t) => (t.trim() && document.activeElement !== input.current ? "" : t));
            }, 150)
          }
          spellCheck={false}
        />
      </div>
      {children ?? <span />}
      {focused && suggestions.length > 0 && (
        <div className="suggestions">
          {suggestions.map((s, i) => (
            <button
              key={s}
              className={i === active ? "active" : ""}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => pick(s)}
            >
              {s}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
