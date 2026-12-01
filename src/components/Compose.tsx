import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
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
  TriangleAlert,
  X,
} from "lucide-react";
import {
  api,
  errorText,
  type Account,
  type Attachment,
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

export function Compose({ accounts, initial, onClose, onSent, onDraftSaved }: Props) {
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
    <div className="overlay">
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

/** Campo indirizzi con i suggerimenti presi dalla posta già ricevuta. */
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
  const [suggestions, setSuggestions] = useState<string[]>([]);
  const [active, setActive] = useState(0);
  const [focused, setFocused] = useState(false);
  const lastToken = value.split(/[,;]/).pop()?.trim() ?? "";

  useEffect(() => {
    if (lastToken.length < 2) {
      setSuggestions([]);
      return;
    }
    let alive = true;
    const t = window.setTimeout(() => {
      api
        .contacts(lastToken)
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
  }, [lastToken]);

  const pick = (s: string) => {
    const cut = Math.max(value.lastIndexOf(","), value.lastIndexOf(";"));
    const head = cut >= 0 ? value.slice(0, cut + 1) + " " : "";
    onChange(`${head}${s}, `);
    setSuggestions([]);
  };

  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (!suggestions.length) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive((a) => Math.min(suggestions.length - 1, a + 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((a) => Math.max(0, a - 1));
    } else if (e.key === "Enter" || e.key === "Tab") {
      e.preventDefault();
      pick(suggestions[active]);
    } else if (e.key === "Escape") {
      e.stopPropagation();
      setSuggestions([]);
    }
  };

  return (
    <div className="field">
      <label>{label}</label>
      <input
        value={value}
        autoFocus={autoFocus}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={onKey}
        onFocus={() => setFocused(true)}
        onBlur={() => window.setTimeout(() => setFocused(false), 150)}
        spellCheck={false}
      />
      {children ?? <span />}
      {focused && suggestions.length > 0 && (
        <div className="suggestions">
          {suggestions.map((s, i) => (
            <button key={s} className={i === active ? "active" : ""} onMouseDown={(e) => e.preventDefault()} onClick={() => pick(s)}>
              {s}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
