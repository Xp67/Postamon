import { useEffect, useRef, useState } from "react";
import {
  ChevronDown,
  Columns2,
  Download,
  File,
  FileArchive,
  FileImage,
  FileSpreadsheet,
  FileText,
  Flag,
  Forward,
  ImageOff,
  ListFilter,
  ListTodo,
  LoaderCircle,
  Mail,
  MailOpen,
  Reply,
  ReplyAll,
  SquarePen,
  Trash,
  Waypoints,
  TriangleAlert,
  UserPlus,
} from "lucide-react";
import type { Attachment, Contact, ContactInput, Opened, ReplyMode, Summary } from "../api";
import { avatarHue, fileSize, fullDate, initials, senderLabel } from "../format";
import { AddonIcon, type AddonEntry } from "./AddonFrame";
import { contactLabel } from "../book";
import { ContactCard } from "./ContactCard";
import { Help } from "./Help";

interface Props {
  opened: Opened | null;
  summary: Summary | null;
  loading: boolean;
  error: string;
  onReply: (mode: ReplyMode) => void;
  onToggleSeen: () => void;
  onToggleFlag: () => void;
  onDelete: () => void;
  onShowImages: (always: boolean) => void;
  onOpenAttachment: (a: Attachment) => void;
  onSaveAttachment: (a: Attachment) => void;
  onSaveAllAttachments: () => Promise<void>;
  onLink: (url: string) => void;
  /** Link `mailto:` intero, con oggetto e testo se ci sono. */
  onMailto: (link: string) => void;
  /** Pulsanti degli add-on sul messaggio aperto. */
  addonButtons: AddonEntry[];
  onAddonButton: (entry: AddonEntry) => void;
  /** Il mittente nella rubrica della casella, se c'è. */
  contact: Contact | null;
  /** Falso quando il mittente è la casella stessa (posta inviata, bozze). */
  canAddContact: boolean;
  onSaveContact: (contact: ContactInput) => Promise<unknown>;
  onShowContact: (contact: Contact) => void;
  suggestCompany: (address: string) => Promise<string | null>;
  /** Aziende già in rubrica, proposte nel campo "Azienda". */
  companyNames: string[];
  /** Regola nuova per i messaggi di questo mittente (assente se il mittente è la casella stessa). */
  onCreateRule?: () => void;
  /** Aggiunge il messaggio ai da fare. */
  onAddTodo?: () => void;
  /** Finestra «Smistamento»: dire a Claude se regole e Jev l'hanno riconosciuto bene o male. */
  onSorting?: () => void;
  /** Bozza: al posto di Rispondi e Inoltra si riprende a scriverla. */
  onEditDraft?: () => void;
  /** Tiene il messaggio aperto nella colonna accanto, per sceglierne un altro. */
  onPin?: () => void;
  /** Testo quando non c'è un messaggio aperto. */
  emptyText?: string;
}

function attachmentIcon(a: Attachment) {
  if (a.mime.startsWith("image/")) return FileImage;
  if (/zip|rar|7z|compressed/.test(a.mime)) return FileArchive;
  if (/sheet|excel|csv/.test(a.mime)) return FileSpreadsheet;
  if (/pdf|word|text|document/.test(a.mime)) return FileText;
  return File;
}

export function Reader(props: Props) {
  const { opened, summary, loading, error, contact } = props;
  const frame = useRef<HTMLIFrameElement>(null);
  const [hoverUrl, setHoverUrl] = useState("");
  // Pulsante da cui si è aperta la finestrella "Aggiungi alla rubrica".
  const [adding, setAdding] = useState<HTMLElement | null>(null);
  const [savingAll, setSavingAll] = useState(false);

  const saveAll = async () => {
    setSavingAll(true);
    try {
      await props.onSaveAllAttachments();
    } finally {
      setSavingAll(false);
    }
  };

  // Cambiando messaggio la finestrella si chiude.
  useEffect(() => setAdding(null), [opened?.fromAddr, opened?.date, opened?.subject]);

  // Menu della freccia di Rispondi: si chiude cliccando fuori, con Esc o cambiando messaggio.
  const [replyMenu, setReplyMenu] = useState(false);
  const replyBox = useRef<HTMLDivElement>(null);
  useEffect(() => setReplyMenu(false), [opened?.fromAddr, opened?.date, opened?.subject]);
  useEffect(() => {
    if (!replyMenu) return;
    const onDown = (e: MouseEvent) => {
      if (!replyBox.current?.contains(e.target as Node)) setReplyMenu(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setReplyMenu(false);
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [replyMenu]);

  if (!opened) {
    return (
      <div className="reader">
        {loading ? (
          <div className="reader-loading">
            <LoaderCircle className="spin" />
          </div>
        ) : error ? (
          <div className="empty">
            <div>
              <TriangleAlert />
              <div>{error}</div>
            </div>
          </div>
        ) : (
          <div className="empty">
            <div>
              <Mail />
              <div>{props.emptyText ?? "Seleziona un messaggio"}</div>
            </div>
          </div>
        )}
      </div>
    );
  }

  // L'email sta in un iframe senza script: i clic sui link li gestisce
  // l'applicazione, che li apre nel browser o nella finestra di scrittura.
  const wireLinks = () => {
    const doc = frame.current?.contentDocument;
    if (!doc) return;
    const anchorOf = (target: EventTarget | null) =>
      (target as Element | null)?.closest?.("a[href]") as HTMLAnchorElement | null;
    doc.addEventListener("click", (e) => {
      const a = anchorOf(e.target);
      if (!a) return;
      const href = a.getAttribute("href") ?? "";
      if (href.startsWith("#")) return;
      e.preventDefault();
      if (/^https?:/i.test(href)) props.onLink(href);
      else if (/^mailto:/i.test(href)) props.onMailto(href);
    });
    doc.addEventListener("mouseover", (e) => {
      const a = anchorOf(e.target);
      setHoverUrl(a ? (a.getAttribute("href") ?? "") : "");
    });
  };

  const hue = avatarHue(opened.fromAddr);
  const flagged = summary?.flagged ?? false;
  const seen = summary?.seen ?? true;

  return (
    <div className="reader">
      <div className="reader-head selectable">
        <h1 className="reader-subject">{opened.subject || "(senza oggetto)"}</h1>
        <div className="sender">
          <div className="avatar" style={{ background: `hsl(${hue} 42% 42%)` }}>
            {initials(opened.fromName, opened.fromAddr)}
          </div>
          <div className="sender-main">
            <div className="sender-name-line">
              <span className="sender-name">
                {contact ? contactLabel(contact) : senderLabel(opened.fromName, opened.fromAddr)}
              </span>
              {contact ? (
                <button
                  className="in-book"
                  onClick={() => props.onShowContact(contact)}
                  title="Apri il contatto nella rubrica"
                >
                  <span className="contact-mark-mini" />
                  In rubrica
                </button>
              ) : (
                props.canAddContact && (
                  <button
                    className="btn btn-ghost icon-btn add-contact"
                    onClick={(e) => setAdding(e.currentTarget)}
                    title="Aggiungi alla rubrica"
                    aria-label="Aggiungi alla rubrica"
                  >
                    <UserPlus />
                  </button>
                )
              )}
            </div>
            <div className="sender-addr">{opened.fromAddr}</div>
          </div>
          <div className="sender-date">{fullDate(opened.date)}</div>
        </div>
        {(opened.to.length > 0 || opened.cc.length > 0) && (
          <div className="recipients">
            {opened.to.length > 0 && (
              <div>
                <b>A:</b>
                {opened.to.join(", ")}
              </div>
            )}
            {opened.cc.length > 0 && (
              <div>
                <b>Cc:</b>
                {opened.cc.join(", ")}
              </div>
            )}
          </div>
        )}
      </div>

      <div className="toolbar">
        {props.onEditDraft ? (
          <button className="btn btn-primary" onClick={props.onEditDraft} title="Riapri la bozza per finirla e inviarla">
            <SquarePen />
            Continua a scrivere
          </button>
        ) : (
          <>
            <div className="split-btn" ref={replyBox}>
              <button
                className="btn"
                onClick={() => props.onReply("reply")}
                title="Rispondi al mittente, con le persone in Cc"
              >
                <Reply />
                <span className="btn-label">Rispondi</span>
              </button>
              <button
                className="btn split-arrow"
                onClick={() => setReplyMenu(!replyMenu)}
                aria-label="Altri modi di rispondere"
                aria-haspopup="menu"
                aria-expanded={replyMenu}
                title="Altri modi di rispondere"
              >
                <ChevronDown />
              </button>
              {replyMenu && (
                <div className="menu split-menu" role="menu">
                  <button
                    role="menuitem"
                    onClick={() => {
                      setReplyMenu(false);
                      props.onReply("replySender");
                    }}
                  >
                    <Reply />
                    Rispondi senza Cc e Ccn
                  </button>
                </div>
              )}
            </div>
            <button className="btn" onClick={() => props.onReply("replyAll")} title="Rispondi a tutti">
              <ReplyAll />
              <span className="btn-label">Rispondi a tutti</span>
            </button>
            <button className="btn" onClick={() => props.onReply("forward")} title="Inoltra">
              <Forward />
              <span className="btn-label">Inoltra</span>
            </button>
          </>
        )}
        {props.addonButtons.map((entry) => (
          <button
            key={entry.key}
            className="btn"
            onClick={() => props.onAddonButton(entry)}
            title={`${entry.hook.title} · add-on ${entry.addon.manifest?.name ?? entry.addon.id}`}
          >
            <AddonIcon addon={entry.addon} />
            <span className="btn-label">{entry.hook.title}</span>
          </button>
        ))}
        <span className="spacer" />
        {props.onPin && (
          <button
            className="btn btn-ghost icon-btn"
            onClick={props.onPin}
            title="Affianca: tieni aperto questo messaggio accanto e scegline un altro"
            aria-label="Affianca: tieni aperto questo messaggio accanto e scegline un altro"
          >
            <Columns2 />
          </button>
        )}
        {props.onAddTodo && (
          <button
            className="btn btn-ghost icon-btn"
            onClick={props.onAddTodo}
            title="Aggiungi ai da fare"
            aria-label="Aggiungi ai da fare"
          >
            <ListTodo />
          </button>
        )}
        {props.onSorting && (
          <button
            className="btn btn-ghost icon-btn"
            onClick={props.onSorting}
            title="Smistamento: di' a Claude se questo messaggio è stato riconosciuto bene o male"
            aria-label="Smistamento"
          >
            <Waypoints />
          </button>
        )}
        {props.onCreateRule && (
          <button
            className="btn btn-ghost icon-btn"
            onClick={props.onCreateRule}
            title="Crea una regola per i messaggi di questo mittente"
            aria-label="Crea una regola per i messaggi di questo mittente"
          >
            <ListFilter />
          </button>
        )}
        <button
          className="btn btn-ghost icon-btn"
          onClick={props.onToggleSeen}
          title={seen ? "Segna come da leggere" : "Segna come letto"}
          aria-label={seen ? "Segna come da leggere" : "Segna come letto"}
        >
          {seen ? <Mail /> : <MailOpen />}
        </button>
        <button
          className="btn btn-ghost icon-btn"
          onClick={props.onToggleFlag}
          title={flagged ? "Togli il contrassegno" : "Contrassegna"}
          aria-label={flagged ? "Togli il contrassegno" : "Contrassegna"}
          style={flagged ? { color: "var(--danger)" } : undefined}
        >
          <Flag />
        </button>
        <button className="btn btn-danger" onClick={props.onDelete} title="Elimina">
          <Trash />
          <span className="btn-label">Elimina</span>
        </button>
      </div>

      {opened.remoteBlocked && (
        <div className="banner">
          <ImageOff />
          <span className="grow">
            Immagini esterne bloccate
            <Help>
              Le immagini scaricate da internet dicono al mittente quando e dove hai aperto il messaggio. Per questo
              restano bloccate finché non le chiedi tu.
            </Help>
          </span>
          <button className="btn btn-small" onClick={() => props.onShowImages(false)}>
            Mostra immagini
          </button>
          <button className="btn btn-small" onClick={() => props.onShowImages(true)}>
            Sempre da questo mittente
          </button>
        </div>
      )}

      {opened.attachments.length > 0 && (
        <div className="attachments">
          {opened.attachments.length > 1 && (
            <div className="attachments-head">
              <span>
                {opened.attachments.length} allegati ·{" "}
                {fileSize(opened.attachments.reduce((sum, a) => sum + a.size, 0))}
              </span>
              <button className="btn btn-small" onClick={() => void saveAll()} disabled={savingAll}>
                {savingAll ? <LoaderCircle className="spin" /> : <Download />}
                Scarica tutti
              </button>
            </div>
          )}
          {opened.attachments.map((a) => {
            const Icon = attachmentIcon(a);
            return (
              <div className="chip" key={a.index}>
                <button className="chip-open" onClick={() => props.onOpenAttachment(a)} title={`Apri ${a.name}`}>
                  <Icon className="kind" />
                  <span className="chip-text">
                    <span className="chip-name">{a.name}</span>
                    <span className="chip-size">{fileSize(a.size)}</span>
                  </span>
                </button>
                <button
                  className="btn btn-ghost icon-btn"
                  onClick={() => props.onSaveAttachment(a)}
                  title="Salva"
                  aria-label={`Salva ${a.name}`}
                >
                  <Download />
                </button>
              </div>
            );
          })}
        </div>
      )}

      <iframe
        ref={frame}
        className="mail-frame"
        title="Contenuto del messaggio"
        sandbox="allow-same-origin"
        srcDoc={opened.html}
        onLoad={wireLinks}
      />
      {hoverUrl && <div className="link-status">{hoverUrl}</div>}
      {adding && (
        <ContactCard
          anchor={adding}
          title="Aggiungi alla rubrica"
          initial={{ address: opened.fromAddr, name: opened.fromName.trim(), company: "", phone: "", notes: "" }}
          addressLocked
          onSave={props.onSaveContact}
          onClose={() => setAdding(null)}
          suggestCompany={props.suggestCompany}
          companyNames={props.companyNames}
        />
      )}
    </div>
  );
}
