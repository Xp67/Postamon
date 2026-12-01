import { useEffect, useRef, useState } from "react";
import {
  Archive,
  BookUser,
  Ellipsis,
  FileText,
  Folder as FolderIcon,
  Inbox,
  ListFilter,
  ListTodo,
  LoaderCircle,
  MailCheck,
  MessagesSquare,
  Reply,
  Send,
  ShieldAlert,
  Signature,
  Signpost,
  Trash,
  TriangleAlert,
  X,
} from "lucide-react";
import type { Account, Folder, FolderRole, MailRules, TodoCount } from "../api";
import { parseLocal, shortStamp, shownReply } from "../rules";
import { AddonIcon, type AddonEntry } from "./AddonFrame";
import type { RulesTab } from "./RulesDialog";

const ROLE_ICONS: Record<FolderRole, typeof Inbox> = {
  inbox: Inbox,
  sent: Send,
  drafts: FileText,
  trash: Trash,
  junk: ShieldAlert,
  archive: Archive,
};

interface Props {
  /** Casella dello spazio di lavoro aperto. */
  account: Account;
  folders: Folder[];
  /** Cartella aperta (nessuna se è aperta la chat). */
  folder: string | null;
  syncing: boolean;
  error: string | undefined;
  chatActive: boolean;
  chatUnread: number;
  onSelect: (folder: string) => void;
  onOpenChat: () => void;
  contactsActive: boolean;
  onOpenContacts: () => void;
  /** Sezione Jev: domande a TypeSafe sulla posta in arrivo. */
  jevActive: boolean;
  onOpenJev: () => void;
  /** Da fare della casella. */
  todoActive: boolean;
  todoCount: TodoCount | undefined;
  onOpenTodo: () => void;
  onEditSignature: (account: Account) => void;
  /** Regole e risposte della casella, per ricordare quando una risposta automatica è attiva. */
  rules: MailRules | undefined;
  onOpenRules: (tab: RulesTab, replyId?: string) => void;
  onRemoveAccount: (account: Account) => void;
  /** Pagina di Windows dove si sceglie Postamon per i link email. */
  onMailtoSettings: () => void;
  /** Viste degli add-on nella barra laterale. */
  addonViews: AddonEntry[];
  /** Chiave della vista aperta, se è un add-on. */
  activeAddon: string | null;
  onOpenAddon: (key: string) => void;
}

/** Barra laterale dello spazio di lavoro di una casella: chat e cartelle. */
export function Sidebar({
  account,
  folders,
  folder,
  syncing,
  error,
  chatActive,
  chatUnread,
  onSelect,
  onOpenChat,
  contactsActive,
  onOpenContacts,
  jevActive,
  onOpenJev,
  todoActive,
  todoCount,
  onOpenTodo,
  onEditSignature,
  rules,
  onOpenRules,
  onRemoveAccount,
  onMailtoSettings,
  addonViews,
  activeAddon,
  onOpenAddon,
}: Props) {
  const [menu, setMenu] = useState(false);
  const [confirmRemove, setConfirmRemove] = useState(false);
  const head = useRef<HTMLDivElement>(null);
  const [now, setNow] = useState(() => new Date());

  // Un periodo di ferie comincia e finisce anche a finestra aperta.
  useEffect(() => {
    const timer = window.setInterval(() => setNow(new Date()), 60_000);
    return () => window.clearInterval(timer);
  }, []);

  const reply = shownReply(rules, now);
  const until = reply?.when.kind === "period" ? parseLocal(reply.when.to) : null;

  useEffect(() => {
    setMenu(false);
    setConfirmRemove(false);
  }, [account.id]);

  useEffect(() => {
    if (!menu) return;
    const close = (e: MouseEvent) => {
      if (!head.current?.contains(e.target as Node)) {
        setMenu(false);
        setConfirmRemove(false);
      }
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, [menu]);

  return (
    <nav className="sidebar" aria-label={`Spazio di ${account.email}`}>
      <div className="account-head workspace-head" ref={head}>
        <div className="account-title">
          <div className="account-name">{account.name || account.email}</div>
          <div className="account-email">{account.email}</div>
        </div>
        {syncing && <LoaderCircle className="spin" size={15} color="var(--ink-3)" aria-label="Aggiornamento" />}
        {error && !syncing && (
          <span className="account-alert" title={`Server non raggiungibile: ${error}`}>
            <TriangleAlert />
          </span>
        )}
        <button className="btn btn-ghost icon-btn" aria-label="Opzioni casella" onClick={() => setMenu(!menu)}>
          <Ellipsis />
        </button>
        {menu && (
          <div className="menu" role="menu">
            <button
              onClick={() => {
                setMenu(false);
                onEditSignature(account);
              }}
            >
              <Signature />
              Firme
            </button>
            <button
              onClick={() => {
                setMenu(false);
                onOpenRules("rules");
              }}
            >
              <ListFilter />
              Regole e risposte automatiche
            </button>
            <button
              onClick={() => {
                setMenu(false);
                onMailtoSettings();
              }}
            >
              <MailCheck />
              Apri i link email con Postamon
            </button>
            {confirmRemove ? (
              <button className="danger" onClick={() => onRemoveAccount(account)}>
                <X />
                Conferma: togli la casella
              </button>
            ) : (
              <button className="danger" onClick={() => setConfirmRemove(true)}>
                <X />
                Togli casella da Postamon
              </button>
            )}
          </div>
        )}
      </div>

      {reply && (
        <button className="autoreply-pill" onClick={() => onOpenRules("replies", reply.id)}>
          <Reply />
          <span className="autoreply-text">
            <span className="autoreply-title">Risposta automatica attiva</span>
            <span className="autoreply-sub">
              {reply.name}
              {until ? ` · fino al ${shortStamp(until)}` : ""}
            </span>
          </span>
        </button>
      )}

      <button className={`folder chat-entry ${chatActive ? "active" : ""}`} onClick={onOpenChat}>
        <MessagesSquare />
        <span className="folder-label">Chat interna</span>
        {chatUnread > 0 && <span className="count">{chatUnread}</span>}
      </button>

      <button className={`folder ${contactsActive ? "active" : ""}`} onClick={onOpenContacts}>
        <BookUser />
        <span className="folder-label">Rubrica</span>
      </button>

      <button
        className={`folder ${todoActive ? "active" : ""}`}
        onClick={onOpenTodo}
        title={todoCount?.due ? `${todoCount.due} in scadenza oggi o già scaduti` : undefined}
      >
        <ListTodo />
        <span className="folder-label">Da fare</span>
        {(todoCount?.open ?? 0) > 0 && <span className={`count ${todoCount?.due ? "count-due" : ""}`}>{todoCount?.open}</span>}
      </button>

      <button className={`folder ${jevActive ? "active" : ""}`} onClick={onOpenJev} title="Domande a Jev di TypeSafe sulla posta in arrivo">
        <Signpost />
        <span className="folder-label">Jev</span>
      </button>

      {addonViews.length > 0 && (
        <>
          <div className="sidebar-section">Add-on</div>
          {addonViews.map((entry) => (
            <button
              key={entry.key}
              className={`folder ${activeAddon === entry.key ? "active" : ""}`}
              onClick={() => onOpenAddon(entry.key)}
              title={entry.hook.title}
            >
              <AddonIcon addon={entry.addon} />
              <span className="folder-label">{entry.hook.title}</span>
            </button>
          ))}
        </>
      )}

      <div className="sidebar-section">Posta</div>
      {folders.map((f) => {
        const Icon = (f.role && ROLE_ICONS[f.role]) || FolderIcon;
        const active =
          !chatActive && !contactsActive && !jevActive && !todoActive && activeAddon === null && folder === f.name;
        const showCount = f.unseen > 0 && f.role !== "sent" && f.role !== "trash" && f.role !== "junk";
        return (
          <button
            key={f.name}
            className={`folder ${active ? "active" : ""}`}
            style={{ paddingLeft: 10 + f.depth * 16 }}
            disabled={!f.selectable}
            onClick={() => onSelect(f.name)}
            title={f.display}
          >
            <Icon />
            <span className="folder-label">{f.display}</span>
            {showCount && <span className="count">{f.unseen}</span>}
          </button>
        );
      })}
    </nav>
  );
}
