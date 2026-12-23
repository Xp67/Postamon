import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { downloadDir, join } from "@tauri-apps/api/path";
import { open as openDialog, save } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { CircleCheck, CircleArrowUp, RefreshCw, RotateCw, Sparkles, SquarePen, TriangleAlert } from "lucide-react";
import {
  api,
  errorText,
  type Account,
  type Attachment,
  type ChatConversation,
  type ChatEventFor,
  type ChatStatusFor,
  type ClaudeAnswer,
  type ClaudeOpen,
  type ClaudeRequest,
  type ClaudeStatus,
  type ComposeContext,
  type Contact,
  type Company,
  type CompanyInput,
  type ContactInput,
  type CraftStatus,
  type Folder,
  type InstalledAddon,
  type MailRules,
  type Mailto,
  type MailUpdated,
  type MessagePage,
  type MsgRef,
  type Opened,
  type ReplyMode,
  type SendReport,
  type Summary,
  type SyncError,
  type TodoCount,
  type UpdateInfo,
  type WebProgress,
} from "./api";
import { AccountForm } from "./components/AccountForm";
import { companyIndex } from "./book";
import { AddressBook } from "./components/AddressBook";
import {
  AddonFrame,
  AddonIcon,
  AddonPanel,
  addonEntries,
  type AddonDraft,
  type AddonEntry,
  type AddonMessageRef,
} from "./components/AddonFrame";
import { AddonsDialog } from "./components/AddonsDialog";
import { ArtCraftSetup } from "./components/ArtCraftSetup";
import { ChatView } from "./components/ChatView";
import { ClaudePanel } from "./components/ClaudePanel";
import { ClaudeRequestDialog } from "./components/ClaudeRequestDialog";
import { Compose, type ComposeInit } from "./components/Compose";
import { Help } from "./components/Help";
import { MessageList } from "./components/MessageList";
import { Rail } from "./components/Rail";
import { Reader } from "./components/Reader";
import { JevView } from "./components/JevView";
import { TodoView } from "./components/TodoView";
import { RulesDialog, type RulesOpen } from "./components/RulesDialog";
import { SortingFeedback, type SortingVerdict } from "./components/SortingFeedback";
import { SideSheet } from "./components/SideSheet";
import { SignaturesDialog } from "./components/SignaturesDialog";
import { Sidebar } from "./components/Sidebar";
import { Viewer, type ViewerState } from "./components/Viewer";
import { showBadge } from "./badge";

const PAGE = 200;
const CLAUDE_OPEN_KEY = "postamon.claude-open";
const CLAUDE_FOLLOW_KEY = "postamon.claude-segui";

function claudeWasOpen(): boolean {
  try {
    return localStorage.getItem(CLAUDE_OPEN_KEY) === "1";
  } catch {
    return false;
  }
}

/** Claude segue il messaggio aperto, se l'utente non l'ha spento. */
function claudeFollows(): boolean {
  try {
    return localStorage.getItem(CLAUDE_FOLLOW_KEY) !== "0";
  } catch {
    return true;
  }
}

type Current = { accountId: string; folder: string };
/** Un messaggio preciso: casella, cartella e uid. */
type MessageKey = { accountId: string; folder: string; uid: number };
/** Messaggio tenuto aperto nella colonna accanto. */
type Side = MessageKey & { opened: Opened | null; summary: Summary | null; loading: boolean; error: string };
type ToastKind = "info" | "warn" | "error";

const sameMessage = (a: MessageKey | null | undefined, b: MessageKey | null | undefined) =>
  !!a && !!b && a.accountId === b.accountId && a.folder === b.folder && a.uid === b.uid;
/** Cosa mostra lo spazio di lavoro: la posta, la chat, la rubrica o la vista di un add-on. */
type View = "mail" | "chat" | "contacts" | "jev" | "todo" | `addon:${string}`;

export default function App() {
  const [accounts, setAccounts] = useState<Account[] | null>(null);
  const [folders, setFolders] = useState<Record<string, Folder[]>>({});
  const [current, setCurrent] = useState<Current | null>(null);
  const [page, setPage] = useState<MessagePage | null>(null);
  const [selectedUid, setSelectedUid] = useState<number | null>(null);
  const [opened, setOpened] = useState<Opened | null>(null);
  const [opening, setOpening] = useState(false);
  const [openError, setOpenError] = useState("");
  // Secondo messaggio, aperto accanto a quello che si legge.
  const [side, setSide] = useState<Side | null>(null);
  const sideKey = useRef<MessageKey | null>(null);
  const [syncing, setSyncing] = useState<Record<string, boolean>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [lastSync, setLastSync] = useState<Date | null>(null);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [compose, setCompose] = useState<ComposeInit | null>(null);
  const [addingAccount, setAddingAccount] = useState(false);
  const [signatureFor, setSignatureFor] = useState<Account | null>(null);
  const [mailRules, setMailRules] = useState<Record<string, MailRules>>({});
  const [rulesOpen, setRulesOpen] = useState<RulesOpen | null>(null);
  // Finestra «Smistamento» di un messaggio e il messaggio che ne parte per Claude.
  const [sortingOpen, setSortingOpen] = useState<(MessageKey & { subject: string; from: string }) | null>(null);
  const [claudeAsk, setClaudeAsk] = useState<{ id: number; text: string } | null>(null);
  const [toast, setToast] = useState<{ text: string; kind: ToastKind } | null>(null);
  const [craftStatus, setCraftStatus] = useState<CraftStatus | null>(null);
  const [craftSetup, setCraftSetup] = useState(false);
  const [view, setView] = useState<View>("mail");
  // Chat da leggere per casella (ogni casella è uno spazio di lavoro con la sua chat).
  const [chatUnread, setChatUnread] = useState<Record<string, number>>({});
  // Rubrica di ogni casella (persone e schede delle aziende) e contatto aperto nella vista Rubrica.
  const [books, setBooks] = useState<Record<string, Contact[]>>({});
  const [companies, setCompanies] = useState<Record<string, Company[]>>({});
  const [contactSel, setContactSel] = useState<number | null>(null);
  // Dove si era rimasti in ogni spazio di lavoro, per tornarci.
  const places = useRef<Record<string, { folder: string; view: View }>>({});
  const [addons, setAddons] = useState<InstalledAddon[]>([]);
  const [addonsOpen, setAddonsOpen] = useState(false);
  // Add-on aperto dal pulsante sul messaggio, legato a quel messaggio.
  const [addonPanel, setAddonPanel] = useState<{ entry: AddonEntry; message: AddonMessageRef } | null>(null);
  // Cresce a ogni "Ricarica" degli add-on in sviluppo: le loro pagine ripartono.
  const [addonReload, setAddonReload] = useState(0);
  const [viewer, setViewer] = useState<ViewerState | null>(null);
  // Nuova versione di Postamon già scaricata, in attesa del riavvio.
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [updating, setUpdating] = useState(false);
  // Messaggio a cui appartiene l'allegato aperto nell'anteprima.
  const viewerSource = useRef<{ accountId: string; folder: string; uid: number } | null>(null);
  // Pannello Claude: resta montato dopo la prima apertura, così una risposta
  // in corso non si perde chiudendolo.
  const [claudeOpen, setClaudeOpen] = useState(claudeWasOpen);
  const [claudeFollow, setClaudeFollow] = useState(claudeFollows);
  // Messaggio tolto o aggiunto a mano: vale finché resta aperto quello.
  const [claudeOverride, setClaudeOverride] = useState<{ key: string; on: boolean } | null>(null);
  const [claudeMounted, setClaudeMounted] = useState(claudeOpen);
  const [claudeStatus, setClaudeStatus] = useState<ClaudeStatus | null>(null);
  // Azioni chieste da Claude che aspettano la conferma.
  const [claudeRequests, setClaudeRequests] = useState<ClaudeRequest[]>([]);
  const [answering, setAnswering] = useState(false);

  // Le callback degli eventi del motore leggono lo stato attuale da qui.
  const currentRef = useRef<Current | null>(null);
  const limitRef = useRef(PAGE);
  const selectedRef = useRef<number | null>(null);
  const toastTimer = useRef<number | undefined>(undefined);

  const showToast = useCallback((text: string, kind: ToastKind = "info") => {
    setToast({ text, kind });
    window.clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToast(null), kind === "info" ? 3500 : 7000);
  }, []);

  const loadFolders = useCallback(async (accountId: string) => {
    try {
      const list = await api.folders(accountId);
      setFolders((prev) => ({ ...prev, [accountId]: list }));
    } catch {
      // casella appena tolta
    }
  }, []);

  const loadBook = useCallback(async (accountId: string) => {
    try {
      const [list, cards] = await Promise.all([api.addressBook(accountId), api.companies(accountId)]);
      setBooks((prev) => ({ ...prev, [accountId]: list }));
      setCompanies((prev) => ({ ...prev, [accountId]: cards }));
    } catch {
      // casella appena tolta
    }
  }, []);

  const loadRules = useCallback(async (accountId: string) => {
    try {
      const rules = await api.rules(accountId);
      setMailRules((prev) => ({ ...prev, [accountId]: rules }));
    } catch {
      // casella appena tolta
    }
  }, []);

  const saveContact = useCallback(
    async (accountId: string, input: ContactInput) => {
      const { contact: saved, companyShared } = await api.saveContact(accountId, input);
      setBooks((prev) => ({
        ...prev,
        [accountId]: [...(prev[accountId] ?? []).filter((c) => c.id !== saved.id), saved],
      }));
      // L'azienda può essere passata ai colleghi o la sua scheda aver preso il
      // nome nuovo: si rilegge la rubrica.
      void loadBook(accountId);
      if (companyShared > 0) {
        const domain = saved.address.slice(saved.address.lastIndexOf("@"));
        showToast(
          companyShared === 1
            ? `«${saved.company}» anche per un altro contatto di ${domain}`
            : `«${saved.company}» anche per altri ${companyShared} contatti di ${domain}`,
        );
      }
      return saved;
    },
    [loadBook, showToast],
  );

  const saveCompany = useCallback(
    async (accountId: string, input: CompanyInput) => {
      const { company, contactsRenamed } = await api.saveCompany(accountId, input);
      await loadBook(accountId);
      if (contactsRenamed > 0) {
        showToast(
          contactsRenamed === 1
            ? `Nome aggiornato anche per la persona di «${company.name}»`
            : `Nome aggiornato anche per le ${contactsRenamed} persone di «${company.name}»`,
        );
      }
      return company;
    },
    [loadBook, showToast],
  );

  const importContacts = useCallback(
    async (accountId: string, list: ContactInput[]) => {
      const { added, completed } = await api.importContacts(accountId, list);
      await loadBook(accountId);
      const parts = [
        added === 1 ? "1 contatto nuovo" : `${added} contatti nuovi`,
        ...(completed ? [completed === 1 ? "1 completato" : `${completed} completati`] : []),
      ];
      showToast(`Importati da Outlook: ${parts.join(", ")}`);
    },
    [loadBook, showToast],
  );

  const deleteContact = useCallback(
    async (accountId: string, contact: Contact) => {
      try {
        await api.deleteContact(accountId, contact.id);
        setBooks((prev) => ({ ...prev, [accountId]: (prev[accountId] ?? []).filter((c) => c.id !== contact.id) }));
        setContactSel((id) => (id === contact.id ? null : id));
      } catch (e) {
        showToast(errorText(e), "error");
      }
    },
    [showToast],
  );

  // Mittente → contatto, per la rubrica della casella aperta.
  const bookIndex = useMemo(() => {
    const map = new Map<string, Contact>();
    for (const c of books[current?.accountId ?? ""] ?? []) map.set(c.address, c);
    return map;
  }, [books, current?.accountId]);
  const contactOf = useCallback((address: string) => bookIndex.get(address.toLowerCase()), [bookIndex]);
  // Il messaggio accanto può essere di un'altra casella: si guarda la sua rubrica.
  const contactIn = useCallback(
    (accountId: string, address: string) =>
      accountId === current?.accountId
        ? contactOf(address)
        : (books[accountId] ?? []).find((c) => c.address === address.toLowerCase()),
    [books, contactOf, current?.accountId],
  );
  // Aziende già in rubrica, proposte nel campo "Azienda" della finestrella.
  const companyNamesOf = useCallback(
    (id: string) => {
      const { companies: all } = companyIndex(books[id] ?? [], companies[id] ?? []);
      return [...all.values()].map((c) => c.name).sort((a, b) => a.localeCompare(b, "it"));
    },
    [books, companies],
  );

  const loadMessages = useCallback(async (accountId: string, folder: string) => {
    const result = await api.messages(accountId, folder, limitRef.current);
    const cur = currentRef.current;
    if (cur && cur.accountId === accountId && cur.folder === folder) setPage(result);
  }, []);

  const clearError = (accountId: string) =>
    setErrors((e) => {
      if (!(accountId in e)) return e;
      const next = { ...e };
      delete next[accountId];
      return next;
    });

  const syncFolder = useCallback(
    async (accountId: string, folder: string, refreshFolders: boolean) => {
      setSyncing((s) => ({ ...s, [accountId]: true }));
      try {
        await api.sync(accountId, folder, refreshFolders);
        clearError(accountId);
        setLastSync(new Date());
      } catch (e) {
        setErrors((er) => ({ ...er, [accountId]: errorText(e) }));
      } finally {
        setSyncing((s) => ({ ...s, [accountId]: false }));
      }
      await loadFolders(accountId);
      const cur = currentRef.current;
      if (cur && cur.accountId === accountId && cur.folder === folder) await loadMessages(accountId, folder);
    },
    [loadFolders, loadMessages],
  );

  const selectFolder = useCallback(
    (accountId: string, folder: string, sync = true) => {
      const next = { accountId, folder };
      currentRef.current = next;
      limitRef.current = PAGE;
      selectedRef.current = null;
      setCurrent(next);
      setPage(null);
      setSelectedUid(null);
      setOpened(null);
      setOpenError("");
      void loadMessages(accountId, folder);
      if (sync) void syncFolder(accountId, folder, false);
    },
    [loadMessages, syncFolder],
  );

  // Avvio: caselle, cartelle dall'archivio, poi aggiornamento dal server.
  useEffect(() => {
    void (async () => {
      const list = await api.accounts();
      setAccounts(list);
      list.forEach((a) => {
        void loadBook(a.id);
        void loadRules(a.id);
      });
      await Promise.all(list.map((a) => loadFolders(a.id)));
      if (list.length > 0) {
        selectFolder(list[0].id, "INBOX", false);
        for (const a of list) void syncFolder(a.id, "INBOX", true);
      }
      // Se sul PC mancano le app ArtCraft si propone di installarle.
      const status = await api.craftStatus();
      setCraftStatus(status);
      if (list.length > 0 && status.missing.length > 0) setCraftSetup(true);
    })();
  }, [loadFolders, loadBook, loadRules, selectFolder, syncFolder]);

  // Simbolo sull'icona nella barra delle applicazioni: i contatori delle cartelle
  // cambiano a ogni messaggio letto o arrivato, la rubrica a ogni contatto.
  useEffect(() => {
    if (!accounts) return;
    void api
      .unreadBadge()
      .then((b) => showBadge(b.contacts, b.others))
      .catch(() => {});
  }, [accounts, folders, books]);

  // Messaggi da leggere nelle chat delle caselle, per i numeri sulle icone.
  useEffect(() => {
    if (!accounts) return;
    const refreshOne = async (accountId: string) => {
      try {
        const status = await api.internoStatus(accountId);
        const list = status.configured
          ? await api.internoGet<ChatConversation[]>(accountId, "/api/conversations")
          : [];
        setChatUnread((u) => ({ ...u, [accountId]: list.reduce((n, c) => n + c.unread, 0) }));
      } catch {
        // server della chat non raggiungibile: si lascia il numero com'era
      }
    };
    const refreshAll = () => accounts.forEach((a) => void refreshOne(a.id));
    refreshAll();
    const unlisten = [
      listen<ChatEventFor>("interno-event", ({ payload }) => void refreshOne(payload.accountId)),
      listen<ChatStatusFor>("interno-status", ({ payload }) => void refreshOne(payload.accountId)),
    ];
    const timer = window.setInterval(refreshAll, 30_000);
    return () => {
      window.clearInterval(timer);
      unlisten.forEach((u) => void u.then((f) => f()));
    };
  }, [accounts]);

  // Si annota dove si è nello spazio di lavoro aperto.
  useEffect(() => {
    if (current) places.current[current.accountId] = { folder: current.folder, view };
  }, [current, view]);

  const switchWorkspace = useCallback(
    (accountId: string) => {
      if (currentRef.current?.accountId === accountId) return;
      const place = places.current[accountId] ?? { folder: "INBOX", view: "mail" as View };
      setView(place.view);
      selectFolder(accountId, place.folder);
    },
    [selectFolder],
  );

  const reloadAddons = useCallback(async (frames = false) => {
    try {
      setAddons(await api.addonsInstalled());
    } catch {
      // si tiene l'elenco di prima
    }
    if (frames) setAddonReload((n) => n + 1);
  }, []);

  useEffect(() => {
    void reloadAddons();
  }, [reloadAddons]);

  const closeAddonPanel = useCallback(() => setAddonPanel(null), []);
  const closeAddons = useCallback(() => setAddonsOpen(false), []);

  // Aggiornamenti: il motore li scarica in sottofondo e avvisa quando sono pronti.
  useEffect(() => {
    void api.updateStatus().then((s) => setUpdate(s.ready));
    const unlisten = listen<UpdateInfo>("update-ready", ({ payload }) => setUpdate(payload));
    return () => void unlisten.then((f) => f());
  }, []);

  const installUpdate = useCallback(async () => {
    setUpdating(true);
    try {
      // Se va a buon fine Postamon si chiude qui e l'installer lo riapre.
      await api.updateInstall();
    } catch (e) {
      setUpdating(false);
      setUpdate(null);
      showToast(errorText(e), "error");
    }
  }, [showToast]);

  // Avanzamento del primo download dell'app che mostra l'anteprima.
  useEffect(() => {
    const unlisten = listen<WebProgress>("craft-progress", ({ payload }) =>
      setViewer((v) => (v && !v.preview ? { ...v, progress: payload } : v)),
    );
    return () => void unlisten.then((f) => f());
  }, []);

  // Segnali del controllo periodico in sottofondo.
  useEffect(() => {
    const unlisten = [
      listen<MailUpdated>("mail-updated", ({ payload }) => {
        void loadFolders(payload.accountId);
        const cur = currentRef.current;
        if (cur && cur.accountId === payload.accountId && cur.folder === payload.folder) {
          void loadMessages(cur.accountId, cur.folder);
        }
      }),
      listen<SyncError>("sync-error", ({ payload }) =>
        setErrors((e) => ({ ...e, [payload.accountId]: payload.message })),
      ),
      listen<MailUpdated>("sync-ok", ({ payload }) => {
        clearError(payload.accountId);
        setLastSync(new Date());
      }),
    ];
    return () => unlisten.forEach((u) => void u.then((f) => f()));
  }, [loadFolders, loadMessages]);

  // Aggiorna lo spazio di lavoro aperto (le altre caselle le controlla il
  // motore in sottofondo ogni minuto).
  const refresh = useCallback(() => {
    const cur = currentRef.current;
    if (cur) void syncFolder(cur.accountId, cur.folder, true);
  }, [syncFolder]);

  const openMessage = useCallback(
    async (uid: number, allowRemote = false) => {
      const cur = currentRef.current;
      if (!cur) return;
      selectedRef.current = uid;
      setSelectedUid(uid);
      setOpening(true);
      setOpenError("");
      if (!allowRemote) setOpened(null);
      try {
        const result = await api.open(cur.accountId, cur.folder, uid, allowRemote);
        if (selectedRef.current !== uid || currentRef.current !== cur) return;
        setOpened(result);
        setPage((p) => p && { ...p, items: p.items.map((m) => (m.uid === uid ? { ...m, seen: true } : m)) });
        void loadFolders(cur.accountId);
      } catch (e) {
        if (selectedRef.current === uid) setOpenError(errorText(e));
      } finally {
        if (selectedRef.current === uid) setOpening(false);
      }
    },
    [loadFolders],
  );

  // ---- messaggio accanto ----

  const openSide = useCallback(
    async (key: MessageKey, allowRemote = false) => {
      sideKey.current = key;
      setSide((s) => {
        const same = sameMessage(s, key);
        return { ...key, opened: same && allowRemote ? s!.opened : null, summary: same ? s!.summary : null, loading: true, error: "" };
      });
      try {
        const result = await api.open(key.accountId, key.folder, key.uid, allowRemote);
        if (!sameMessage(sideKey.current, key)) return;
        setSide((s) =>
          s && sameMessage(s, key)
            ? { ...s, opened: result, loading: false, summary: s.summary && { ...s.summary, seen: true } }
            : s,
        );
        void loadFolders(key.accountId);
      } catch (e) {
        if (!sameMessage(sideKey.current, key)) return;
        setSide((s) => (s && sameMessage(s, key) ? { ...s, loading: false, error: errorText(e) } : s));
      }
    },
    [loadFolders],
  );

  const closeSide = useCallback(() => {
    sideKey.current = null;
    setSide(null);
  }, []);

  /** Cambia un messaggio nell'elenco aperto e nella colonna accanto. */
  const patchMessage = useCallback((key: MessageKey, patch: Partial<Summary>) => {
    const cur = currentRef.current;
    if (cur && cur.accountId === key.accountId && cur.folder === key.folder) {
      setPage((p) => p && { ...p, items: p.items.map((m) => (m.uid === key.uid ? { ...m, ...patch } : m)) });
    }
    setSide((s) => (s && s.summary && sameMessage(s, key) ? { ...s, summary: { ...s.summary, ...patch } } : s));
  }, []);

  // L'elenco ricaricato porta lo stato aggiornato (letto, contrassegno,
  // risposto) anche del messaggio accanto, se è della stessa cartella.
  useEffect(() => {
    const key = sideKey.current;
    const cur = currentRef.current;
    if (!key || !cur || key.accountId !== cur.accountId || key.folder !== cur.folder) return;
    const fresh = page?.items.find((m) => m.uid === key.uid);
    if (fresh) setSide((s) => (s && sameMessage(s, key) && s.summary !== fresh ? { ...s, summary: fresh } : s));
  }, [page]);

  const newMessage = useCallback(
    (fields: Partial<Mailto> & { attachments?: string[] } = {}) => {
      if (!accounts?.length) return;
      const account = accounts.find((a) => a.id === currentRef.current?.accountId) ?? accounts[0];
      setCompose({
        accountId: account.id,
        to: fields.to ?? "",
        cc: fields.cc ?? "",
        bcc: fields.bcc ?? "",
        subject: fields.subject ?? "",
        body: fields.body ?? "",
        quote: "",
        signatureId: account.signatureNew,
        inReplyTo: null,
        references: null,
        reply: null,
        forward: null,
        forwardAttachments: [],
        attachments: fields.attachments,
      });
    },
    [accounts],
  );

  // Link email aperti con Postamon da Windows (browser, documenti, altri
  // programmi): diventano un nuovo messaggio nello spazio di lavoro aperto.
  // Con un messaggio già in scrittura il link aspetta che lo si chiuda.
  const [mailtoSignal, setMailtoSignal] = useState(0);
  const composeOpen = compose !== null;
  const composeOpenRef = useRef(composeOpen);
  composeOpenRef.current = composeOpen;
  useEffect(() => {
    const unlisten = listen("mailto", () => {
      if (composeOpenRef.current) showToast("Il link email si apre quando chiudi il messaggio che stai scrivendo");
      setMailtoSignal((n) => n + 1);
    });
    return () => void unlisten.then((f) => f());
  }, [showToast]);
  useEffect(() => {
    if (!accounts?.length || composeOpen) return;
    void api.mailtoTake().then((link) => link && newMessage(link));
  }, [accounts, composeOpen, mailtoSignal, newMessage]);

  // File condivisi da Esplora risorse (tasto destro → "Condividi con Postamon"):
  // un nuovo messaggio con i file allegati, come per i link email.
  const [shareSignal, setShareSignal] = useState(0);
  useEffect(() => {
    const unlisten = listen("share", () => {
      if (composeOpenRef.current) showToast("I file condivisi si allegano a un nuovo messaggio quando chiudi quello che stai scrivendo");
      setShareSignal((n) => n + 1);
    });
    return () => void unlisten.then((f) => f());
  }, [showToast]);
  useEffect(() => {
    if (!accounts?.length || composeOpen) return;
    void api.shareTake().then((files) => {
      if (!files.length) return;
      // Con un file solo l'oggetto è il suo nome.
      const name = files.length === 1 ? (files[0].split(/[\\/]/).pop() ?? "") : "";
      newMessage({ subject: name, attachments: files });
    });
  }, [accounts, composeOpen, shareSignal, newMessage]);

  // ---- Claude ----

  const refreshClaude = useCallback(async () => {
    try {
      const status = await api.claudeStatus();
      setClaudeStatus(status);
      return status;
    } catch (e) {
      showToast(errorText(e), "error");
      return null;
    }
  }, [showToast]);

  const toggleClaude = () => {
    const open = !claudeOpen;
    setClaudeOpen(open);
    if (open) setClaudeMounted(true);
    try {
      localStorage.setItem(CLAUDE_OPEN_KEY, open ? "1" : "0");
    } catch {
      // si riapre chiuso
    }
  };

  useEffect(() => {
    if (claudeOpen && !claudeStatus) void refreshClaude();
  }, [claudeOpen, claudeStatus, refreshClaude]);

  const loadClaudeRequests = useCallback(() => {
    void api
      .claudeRequests()
      .then(setClaudeRequests)
      .catch(() => {});
  }, []);

  useEffect(() => {
    loadClaudeRequests();
    const unlisten = listen("claude-request", loadClaudeRequests);
    return () => void unlisten.then((f) => f());
  }, [loadClaudeRequests]);

  const answerClaude = async (request: ClaudeRequest, answer: ClaudeAnswer) => {
    setAnswering(true);
    try {
      const outcome = await api.claudeAnswer(request.id, answer);
      if (answer === "edit" && request.kind === "send") setCompose(request.detail.draft);
      // Dopo la prima riga ci sono i dati per Claude (per esempio l'id della cartella creata).
      else if (answer === "accept") showToast(outcome.split("\n")[0]);
    } catch (e) {
      showToast(errorText(e), "error");
    } finally {
      setClaudeRequests((list) => list.filter((r) => r.id !== request.id));
      setAnswering(false);
      loadClaudeRequests();
    }
  };

  // Claude sa cosa sta guardando l'utente («riassumi questo messaggio»), a
  // meno che il messaggio aperto sia stato tolto o che non lo segua più.
  const selectedKey = current && selectedUid !== null ? `${current.accountId}/${current.folder}/${selectedUid}` : null;
  const openKey = view === "mail" ? selectedKey : null;
  const claudeFocus = openKey !== null && (claudeOverride?.key === openKey ? claudeOverride.on : claudeFollow);
  // Togliere o includere vale per il messaggio aperto: aprendone un altro si torna alla regola.
  useEffect(() => {
    setClaudeOverride((o) => (o && o.key !== selectedKey ? null : o));
  }, [selectedKey]);
  // Il messaggio in scrittura va a Claude solo col pannello aperto accanto; la bozza
  // da cui viene sempre, così Claude non la cambia sul server mentre è aperta qui.
  const [composeLive, setComposeLive] = useState<{ live: ComposeContext; draft: MsgRef | null } | null>(null);
  useEffect(() => {
    if (!composeOpen) setComposeLive(null);
  }, [composeOpen]);
  const onComposeLive = useCallback((live: ComposeContext, draft: MsgRef | null) => setComposeLive({ live, draft }), []);
  useEffect(() => {
    // Si scrive di continuo: il contesto parte quando ci si ferma un attimo.
    const timer = window.setTimeout(() => {
      void api
        .claudeContext({
          accountId: current?.accountId ?? null,
          folder: view === "mail" ? (current?.folder ?? null) : null,
          uid: claudeFocus ? selectedUid : null,
          composeOpen,
          compose: composeOpen && claudeOpen && composeLive ? composeLive.live : null,
          composeDraft: composeOpen ? (composeLive?.draft ?? null) : null,
        })
        .catch(() => {});
    }, 250);
    return () => window.clearTimeout(timer);
  }, [current, view, selectedUid, composeOpen, claudeFocus, claudeOpen, composeLive]);

  // Con il pannello Claude aperto la finestra di scrittura si ferma al suo bordo, così
  // si scrive e si parla con Claude insieme.
  const [claudeInset, setClaudeInset] = useState<number | null>(null);
  useEffect(() => {
    if (!composeOpen || !claudeOpen) {
      setClaudeInset(null);
      return;
    }
    const panel = document.querySelector<HTMLElement>(".claude-panel");
    if (!panel) return;
    const measure = () => setClaudeInset(Math.max(0, window.innerWidth - panel.getBoundingClientRect().left));
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(panel);
    window.addEventListener("resize", measure);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", measure);
    };
  }, [composeOpen, claudeOpen, claudeMounted]);

  // Claude può cambiare regole e domande di Jev: il numero delle risposte accese si aggiorna.
  useEffect(() => {
    const unlisten = listen<{ accountId: string }>("rules-changed", ({ payload }) => void loadRules(payload.accountId));
    return () => void unlisten.then((f) => f());
  }, [loadRules]);

  /** Manda a Claude, nel pannello, quello che l'utente ha scritto nella finestra «Smistamento». */
  const askSorting = (verdict: SortingVerdict, note: string) => {
    if (!sortingOpen) return;
    const s = sortingOpen;
    const account = accounts?.find((a) => a.id === s.accountId);
    const lines = [
      verdict === "good"
        ? "Questo messaggio è stato smistato bene: fai in modo che i messaggi come questo continuino a essere riconosciuti così."
        : "Questo messaggio è stato smistato male: va riconosciuto in un altro modo.",
    ];
    if (note) lines.push(verdict === "good" ? `Che cosa tenere: ${note}` : `Come deve essere: ${note}`);
    lines.push(
      `Messaggio: «${s.subject || "(senza oggetto)"}» di ${s.from} (casella ${account?.email ?? s.accountId}, cartella ${s.folder}, uid ${s.uid}).`,
    );
    setClaudeAsk({ id: Date.now(), text: lines.join("\n") });
    setSortingOpen(null);
    if (!claudeOpen) toggleClaude();
  };

  /** Apre il pannello Claude (dalla finestra di scrittura) e porta il cursore nella sua casella. */
  const openClaude = () => {
    if (!claudeOpen) toggleClaude();
    window.setTimeout(() => document.querySelector<HTMLTextAreaElement>(".claude-panel textarea")?.focus(), 60);
  };

  // Da fare: quanti sono aperti, per il numero nella barra laterale.
  const [todoCounts, setTodoCounts] = useState<Record<string, TodoCount>>({});
  const refreshTodoCount = useCallback((accountId: string) => {
    void api
      .todosCount(accountId)
      .then((c) => setTodoCounts((prev) => ({ ...prev, [accountId]: c })))
      .catch(() => {});
  }, []);
  const workspaceId = current?.accountId ?? accounts?.[0]?.id ?? null;
  useEffect(() => {
    if (!workspaceId) return;
    refreshTodoCount(workspaceId);
    // Le scadenze di oggi cambiano anche a finestra aperta.
    const timer = window.setInterval(() => refreshTodoCount(workspaceId), 10 * 60_000);
    return () => window.clearInterval(timer);
  }, [workspaceId, refreshTodoCount]);
  useEffect(() => {
    const unlisten = listen<{ accountId: string }>("todos-changed", ({ payload }) => refreshTodoCount(payload.accountId));
    return () => void unlisten.then((f) => f());
  }, [refreshTodoCount]);

  const addTodo = async (key: MessageKey) => {
    try {
      const t = await api.todoFromMessage(key.accountId, key.folder, key.uid);
      showToast(`Nei da fare: «${t.title}»`);
    } catch (e) {
      showToast(errorText(e), "error");
    }
  };

  const followOpenMessage = (on: boolean) => {
    setClaudeFollow(on);
    setClaudeOverride(null);
    try {
      localStorage.setItem(CLAUDE_FOLLOW_KEY, on ? "1" : "0");
    } catch {
      // alla prossima apertura torna a seguirlo
    }
  };

  // Messaggio preparato da Claude: si apre nella finestra di scrittura.
  useEffect(() => {
    const unlisten = listen<ComposeInit>("claude-compose", ({ payload }) => {
      if (composeOpenRef.current) showToast("Claude ha preparato un messaggio, ma ne stai già scrivendo uno", "warn");
      else setCompose(payload);
    });
    return () => void unlisten.then((f) => f());
  }, [showToast]);

  // Claude mostra una cartella, un messaggio o la pagina di un add-on.
  const addonsRef = useRef(addons);
  addonsRef.current = addons;
  useEffect(() => {
    const unlisten = [
      listen<ClaudeOpen>("claude-open", ({ payload }) => {
        if (payload.addon) {
          const entry = addonEntries(addonsRef.current, "sidebar-view").find((e) => e.addon.id === payload.addon);
          if (entry) setView(`addon:${entry.key}`);
          return;
        }
        if (!payload.accountId) return;
        setView("mail");
        selectFolder(payload.accountId, payload.folder ?? "INBOX");
        if (payload.uid != null) void openMessage(payload.uid);
      }),
      listen("addons-changed", () => void reloadAddons()),
    ];
    return () => unlisten.forEach((u) => void u.then((f) => f()));
  }, [selectFolder, openMessage, reloadAddons]);

  // Scorciatoie: Ctrl+N nuovo messaggio, F5 aggiorna.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (compose || addingAccount || signatureFor || addonsOpen || addonPanel || claudeRequests.length > 0) return;
      if (e.ctrlKey && e.key.toLowerCase() === "n") {
        e.preventDefault();
        newMessage();
      } else if (e.key === "F5") {
        e.preventDefault();
        refresh();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [compose, addingAccount, signatureFor, addonsOpen, addonPanel, claudeRequests, newMessage, refresh]);

  // ---- richieste degli add-on ----
  // Funzioni normali, non memorizzate: il riquadro dell'add-on legge sempre le
  // ultime, quindi vedono il messaggio in scrittura di adesso.

  const composeFromAddon = (draft: AddonDraft) => {
    if (compose) throw new Error("C'è già un messaggio in scrittura: chiudilo prima");
    if (!accounts?.length) throw new Error("Nessuna casella configurata");
    const account = accounts.find((a) => a.id === currentRef.current?.accountId) ?? accounts[0];
    setCompose({
      accountId: account.id,
      to: draft.to,
      cc: draft.cc,
      bcc: "",
      subject: draft.subject,
      body: draft.body,
      quote: "",
      signatureId: account.signatureNew,
      inReplyTo: null,
      references: null,
      reply: null,
      forward: null,
      forwardAttachments: [],
    });
  };

  const replyFromAddon = async (message: AddonMessageRef, body: string, all: boolean) => {
    if (compose) throw new Error("C'è già un messaggio in scrittura: chiudilo prima");
    const data = await api.composeFrom(message.accountId, message.folder, message.uid, all ? "replyAll" : "reply");
    // Il testo dell'add-on va sopra la firma e la citazione.
    setCompose({ ...data, body: body.trimEnd() });
  };

  const openAddonButton = (entry: AddonEntry, key: MessageKey) => {
    setAddonPanel({ entry, message: key });
  };

  const selected = page?.items.find((m) => m.uid === selectedUid) ?? null;

  // I comandi sul messaggio valgono per quello letto e per quello accanto:
  // ricevono il messaggio su cui agire.

  const reply = async (key: MessageKey, mode: ReplyMode) => {
    try {
      const data = await api.composeFrom(key.accountId, key.folder, key.uid, mode);
      setCompose(data);
    } catch (e) {
      showToast(errorText(e), "error");
    }
  };

  /** Riapre una bozza nella finestra di scrittura. */
  const continueDraft = async (key: MessageKey) => {
    if (compose) {
      showToast("C'è già un messaggio in scrittura: chiudilo prima", "warn");
      return;
    }
    try {
      setCompose(await api.openDraft(key.accountId, key.folder, key.uid));
    } catch (e) {
      showToast(errorText(e), "error");
    }
  };

  const toggleSeen = async (key: MessageKey, summary: Summary | null) => {
    if (!summary) return;
    const seen = !summary.seen;
    try {
      await api.setSeen(key.accountId, key.folder, key.uid, seen);
      patchMessage(key, { seen });
      void loadFolders(key.accountId);
    } catch (e) {
      showToast(errorText(e), "error");
    }
  };

  const toggleFlag = async (key: MessageKey, summary: Summary | null) => {
    if (!summary) return;
    const flagged = !summary.flagged;
    try {
      await api.setFlagged(key.accountId, key.folder, key.uid, flagged);
      patchMessage(key, { flagged });
    } catch (e) {
      showToast(errorText(e), "error");
    }
  };

  /** Toglie dall'elenco aperto un messaggio sparito; se era quello letto passa al seguente. */
  const dropFromList = (key: MessageKey) => {
    const cur = currentRef.current;
    if (!cur || cur.accountId !== key.accountId || cur.folder !== key.folder) return;
    const items = page?.items ?? [];
    const idx = items.findIndex((m) => m.uid === key.uid);
    setPage((p) => {
      if (!p || !p.items.some((m) => m.uid === key.uid)) return p;
      return { ...p, items: p.items.filter((m) => m.uid !== key.uid), cached: p.cached - 1, total: Math.max(0, p.total - 1) };
    });
    if (selectedRef.current !== key.uid) return;
    const next = idx >= 0 ? (items[idx + 1] ?? items[idx - 1] ?? null) : null;
    if (next) void openMessage(next.uid);
    else {
      selectedRef.current = null;
      setSelectedUid(null);
      setOpened(null);
    }
  };

  const deleteMessage = async (key: MessageKey) => {
    try {
      await api.remove(key.accountId, key.folder, key.uid);
      dropFromList(key);
      if (sameMessage(sideKey.current, key)) closeSide();
      void loadFolders(key.accountId);
    } catch (e) {
      showToast(errorText(e), "error");
    }
  };

  const loadOlder = async () => {
    const cur = currentRef.current;
    if (!cur || !page) return;
    setLoadingOlder(true);
    try {
      if (page.cached <= page.items.length) await api.loadOlder(cur.accountId, cur.folder);
      limitRef.current += PAGE;
      await loadMessages(cur.accountId, cur.folder);
    } catch (e) {
      showToast(errorText(e), "error");
    } finally {
      setLoadingOlder(false);
    }
  };

  const showImages = async (message: Opened | null, always: boolean, reopen: () => Promise<void>) => {
    if (!message) return;
    if (always && message.fromAddr) {
      try {
        await api.trustSender(message.fromAddr);
      } catch (e) {
        showToast(errorText(e), "error");
      }
    }
    await reopen();
  };

  const openAttachment = async (key: MessageKey, a: Attachment) => {
    try {
      await api.openAttachment(key.accountId, key.folder, key.uid, a.index);
    } catch (e) {
      showToast(errorText(e), "warn");
    }
  };

  // Allegato aperto dentro Postamon con l'app ArtCraft adatta; i tipi che
  // nessuna app ArtCraft apre vanno al programma predefinito di Windows.
  const previewAttachment = async (key: MessageKey, a: Attachment) => {
    const source = { ...key };
    viewerSource.current = source;
    setViewer({ attachment: a, preview: null, progress: null, error: "" });
    try {
      const preview = await api.preview(source.accountId, source.folder, source.uid, a.index);
      if (viewerSource.current !== source) {
        if (preview) void api.previewClose(preview.token);
        return;
      }
      if (!preview) {
        viewerSource.current = null;
        setViewer(null);
        await openAttachment(source, a);
        return;
      }
      setViewer((v) => v && { ...v, preview });
    } catch (e) {
      if (viewerSource.current === source) setViewer((v) => v && { ...v, error: errorText(e) });
    }
  };

  const closeViewer = useCallback(() => {
    setViewer((v) => {
      if (v?.preview) void api.previewClose(v.preview.token);
      return null;
    });
    viewerSource.current = null;
  }, []);

  const openViewerNative = async () => {
    const src = viewerSource.current;
    if (!src || !viewer) return;
    try {
      await api.openNative(src.accountId, src.folder, src.uid, viewer.attachment.index);
    } catch (e) {
      showToast(errorText(e), "error");
    }
  };

  const saveAttachment = async (key: MessageKey, a: Attachment) => {
    let defaultPath = a.name;
    try {
      defaultPath = await join(await downloadDir(), a.name);
    } catch {
      // cartella Download non trovata: si propone solo il nome
    }
    const path = await save({ title: "Salva allegato", defaultPath });
    if (!path) return;
    try {
      await api.saveAttachment(key.accountId, key.folder, key.uid, a.index, path);
      showToast(`Salvato: ${a.name}`);
    } catch (e) {
      showToast(errorText(e), "error");
    }
  };

  const saveAllAttachments = async (key: MessageKey) => {
    let defaultPath: string | undefined;
    try {
      defaultPath = await downloadDir();
    } catch {
      // cartella Download non trovata: decide la finestra di Windows
    }
    const dir = await openDialog({ title: "Scarica tutti gli allegati in…", directory: true, defaultPath });
    if (typeof dir !== "string") return;
    try {
      const count = await api.saveAllAttachments(key.accountId, key.folder, key.uid, dir);
      const where = dir.split(/[\\/]/).filter(Boolean).pop() ?? dir;
      showToast(`Salvati ${count} allegati in ${where}`);
    } catch (e) {
      showToast(errorText(e), "error");
    }
  };

  /** Il messaggio letto passa nella colonna accanto: dall'elenco se ne sceglie un altro. */
  const pinMain = () => {
    const cur = currentRef.current;
    if (!cur || selectedUid === null) return;
    const key = { accountId: cur.accountId, folder: cur.folder, uid: selectedUid };
    if (opened) {
      sideKey.current = key;
      setSide({ ...key, opened, summary: selected, loading: false, error: "" });
    } else {
      void openSide(key);
    }
    selectedRef.current = null;
    setSelectedUid(null);
    setOpened(null);
    setOpening(false);
    setOpenError("");
  };

  // Bozza partita o sostituita da una più nuova: chi la mostrava passa alla
  // nuova versione, o la lascia se è partita.
  const replaceDraft = (accountId: string, previous: MsgRef, next: MsgRef | null) => {
    const old = { accountId, ...previous };
    const cur = currentRef.current;
    const shown =
      !!cur && cur.accountId === accountId && cur.folder === previous.folder && selectedRef.current === previous.uid;
    if (sameMessage(sideKey.current, old)) {
      if (next) void openSide({ accountId, ...next });
      else closeSide();
    }
    if (shown && next && next.folder === previous.folder) void openMessage(next.uid);
    else if (shown) dropFromList(old);
  };

  const onDraftSaved = (accountId: string, saved: MsgRef | null, previous: MsgRef | null, closing: boolean) => {
    if (previous) replaceDraft(accountId, previous, saved);
    if (!saved) {
      showToast("Salvato in Bozze, ma Postamon non lo ritrova: salvandolo di nuovo può restarne una copia in più", "warn");
    } else if (closing) showToast("Salvato in Bozze");
    void loadFolders(accountId);
  };

  const onSent = (report: SendReport, draft: MsgRef | null) => {
    const accountId = compose?.accountId ?? currentRef.current?.accountId;
    setCompose(null);
    if (report.warning) showToast(report.warning, "warn");
    else showToast("Messaggio inviato");
    if (draft && accountId) replaceDraft(accountId, draft, null);
    if (accountId) void loadFolders(accountId);
  };

  const onAccountAdded = async (account: Account) => {
    setAddingAccount(false);
    const list = await api.accounts();
    setAccounts(list);
    void loadBook(account.id);
    await loadFolders(account.id);
    setView("mail");
    selectFolder(account.id, "INBOX", false);
    void syncFolder(account.id, "INBOX", true);
  };

  const removeAccount = async (account: Account) => {
    try {
      await api.removeAccount(account.id);
      const list = await api.accounts();
      setAccounts(list);
      setFolders((f) => {
        const next = { ...f };
        delete next[account.id];
        return next;
      });
      setBooks((b) => {
        const next = { ...b };
        delete next[account.id];
        return next;
      });
      setCompanies((c) => {
        const next = { ...c };
        delete next[account.id];
        return next;
      });
      delete places.current[account.id];
      if (sideKey.current?.accountId === account.id) closeSide();
      if (currentRef.current?.accountId === account.id) {
        if (list.length) {
          setView("mail");
          selectFolder(list[0].id, "INBOX");
        } else {
          currentRef.current = null;
          setCurrent(null);
        }
      }
    } catch (e) {
      showToast(errorText(e), "error");
    }
  };

  if (accounts === null) return null;

  if (accounts.length === 0) {
    return (
      <div className="setup">
        <AccountForm first onAdded={(a) => void onAccountAdded(a)} />
      </div>
    );
  }

  const currentAccount = accounts.find((a) => a.id === current?.accountId) ?? accounts[0];
  const workspaceFolders = folders[currentAccount.id] ?? [];
  const currentFolder = workspaceFolders.find((f) => f.name === current?.folder);
  const workspaceSyncing = syncing[currentAccount.id] ?? false;
  const unseen = currentFolder?.unseen ?? 0;
  const showRecipient = currentFolder?.role === "sent" || currentFolder?.role === "drafts";
  const addonButtons = addonEntries(addons, "message-button");
  const addonViews = addonEntries(addons, "sidebar-view");
  // Vista di add-on aperta; se nel frattempo è stato disattivato si torna alla posta.
  const addonView = view.startsWith("addon:") ? addonViews.find((e) => `addon:${e.key}` === view) : undefined;
  // Numero sull'icona di ogni casella: posta in arrivo da leggere più chat.
  const badges = Object.fromEntries(
    accounts.map((a) => [
      a.id,
      (folders[a.id]?.find((f) => f.role === "inbox")?.unseen ?? 0) + (chatUnread[a.id] ?? 0),
    ]),
  );

  const mainKey: MessageKey | null =
    current && selectedUid !== null ? { accountId: current.accountId, folder: current.folder, uid: selectedUid } : null;
  const roleOf = (key: MessageKey) => folders[key.accountId]?.find((f) => f.name === key.folder)?.role ?? null;
  // Colonna accanto solo nella posta: rubrica, chat e add-on la nascondono senza chiuderla.
  const sideShown = side !== null && view === "mail";
  const sideWhere = side
    ? [
        folders[side.accountId]?.find((f) => f.name === side.folder)?.display ?? side.folder,
        side.accountId !== currentAccount.id ? accounts.find((a) => a.id === side.accountId)?.email : "",
      ]
        .filter(Boolean)
        .join(" · ")
    : "";

  /** Lettore del messaggio `key`: quello scelto nell'elenco o quello accanto. */
  const readerFor = (
    key: MessageKey | null,
    message: Opened | null,
    summary: Summary | null,
    loading: boolean,
    error: string,
    place: "main" | "side",
  ) => {
    const account = accounts.find((a) => a.id === key?.accountId) ?? currentAccount;
    const fromOther = !!message?.fromAddr && message.fromAddr.toLowerCase() !== account.email.toLowerCase();
    const reopen = async () => {
      if (!key) return;
      if (place === "main") await openMessage(key.uid, true);
      else await openSide(key, true);
    };
    return (
      <Reader
        opened={message}
        summary={summary}
        loading={loading}
        error={error}
        emptyText={place === "main" && sideShown ? "Scegli dall'elenco il messaggio da mettere accanto" : undefined}
        onReply={(mode) => key && void reply(key, mode)}
        onEditDraft={key && roleOf(key) === "drafts" ? () => void continueDraft(key) : undefined}
        onPin={place === "main" ? pinMain : undefined}
        onToggleSeen={() => key && void toggleSeen(key, summary)}
        onToggleFlag={() => key && void toggleFlag(key, summary)}
        onDelete={() => key && void deleteMessage(key)}
        onShowImages={(always) => void showImages(message, always, reopen)}
        onOpenAttachment={(a) => key && void previewAttachment(key, a)}
        onSaveAttachment={(a) => key && void saveAttachment(key, a)}
        onSaveAllAttachments={async () => {
          if (key) await saveAllAttachments(key);
        }}
        onLink={(url) => void openUrl(url)}
        onMailto={(link) => void api.mailtoParse(link).then((m) => m && newMessage(m))}
        addonButtons={addonButtons}
        onAddonButton={(entry) => key && openAddonButton(entry, key)}
        contact={message ? (contactIn(account.id, message.fromAddr) ?? null) : null}
        canAddContact={fromOther}
        onSaveContact={(input) => saveContact(account.id, input)}
        suggestCompany={(address) => api.companyFor(account.id, address)}
        companyNames={companyNamesOf(account.id)}
        onShowContact={(c) => {
          if (account.id !== currentAccount.id) switchWorkspace(account.id);
          setContactSel(c.id);
          setView("contacts");
        }}
        onAddTodo={key && message ? () => void addTodo(key) : undefined}
        onSorting={
          key && message && fromOther && roleOf(key) !== "drafts" && roleOf(key) !== "sent"
            ? () =>
                setSortingOpen({
                  ...key,
                  subject: message.subject,
                  from: message.fromName ? `${message.fromName} <${message.fromAddr}>` : message.fromAddr,
                })
            : undefined
        }
        onCreateRule={
          message && fromOther
            ? () =>
                setRulesOpen({
                  accountId: account.id,
                  tab: "rules",
                  ruleFrom: { name: message.fromName, address: message.fromAddr },
                })
            : undefined
        }
      />
    );
  };

  return (
    <div className="app">
      <Rail
        accounts={accounts}
        current={currentAccount.id}
        badges={badges}
        onSelect={switchWorkspace}
        onAdd={() => setAddingAccount(true)}
        onAddons={() => setAddonsOpen(true)}
      />
      <header className="topbar">
        <button className="btn btn-primary" onClick={() => newMessage()}>
          <SquarePen />
          Nuovo messaggio
        </button>
        <button className="btn" onClick={refresh} disabled={workspaceSyncing}>
          <RefreshCw className={workspaceSyncing ? "spin" : ""} />
          Aggiorna
        </button>
        <div className="topbar-status">
          {workspaceSyncing
            ? "Aggiornamento in corso…"
            : lastSync
              ? `Aggiornato alle ${lastSync.toLocaleTimeString("it-IT", { hour: "2-digit", minute: "2-digit" })}`
              : ""}
        </div>
        {update && (
          <div className="update-ready" role="status">
            <CircleArrowUp />
            <span>Postamon {update.version} è pronto</span>
            {update.notes && <Help align="left">{update.notes}</Help>}
            <button className="btn btn-primary btn-small" onClick={() => void installUpdate()} disabled={updating}>
              <RotateCw className={updating ? "spin" : ""} />
              {updating ? "Aggiornamento…" : "Riavvia e aggiorna"}
            </button>
          </div>
        )}
        <button
          className={`btn claude-toggle ${claudeOpen ? "active" : ""}`}
          onClick={toggleClaude}
          aria-pressed={claudeOpen}
        >
          <Sparkles />
          Claude
        </button>
      </header>

      <div className={`workspace ${claudeOpen ? "with-claude" : ""} ${sideShown ? "with-side" : ""}`}>
        <Sidebar
          account={currentAccount}
          folders={workspaceFolders}
          folder={current?.folder ?? null}
          syncing={workspaceSyncing}
          error={errors[currentAccount.id]}
          onSelect={(folder) => {
            setView("mail");
            selectFolder(currentAccount.id, folder);
          }}
          onEditSignature={setSignatureFor}
          rules={mailRules[currentAccount.id]}
          onOpenRules={(tab, replyId) => setRulesOpen({ accountId: currentAccount.id, tab, replyId })}
          onRemoveAccount={(a) => void removeAccount(a)}
          onMailtoSettings={() => void api.mailtoSettings().catch((e) => showToast(errorText(e), "error"))}
          chatActive={view === "chat"}
          chatUnread={chatUnread[currentAccount.id] ?? 0}
          onOpenChat={() => setView("chat")}
          contactsActive={view === "contacts"}
          onOpenContacts={() => setView("contacts")}
          jevActive={view === "jev"}
          onOpenJev={() => setView("jev")}
          todoActive={view === "todo"}
          todoCount={todoCounts[currentAccount.id]}
          onOpenTodo={() => setView("todo")}
          addonViews={addonViews}
          activeAddon={addonView?.key ?? null}
          onOpenAddon={(key) => setView(`addon:${key}`)}
        />
        {view === "contacts" ? (
          <AddressBook
            account={currentAccount}
            contacts={books[currentAccount.id] ?? null}
            companies={companies[currentAccount.id] ?? []}
            selectedId={contactSel}
            onSelect={setContactSel}
            onSave={(input) => saveContact(currentAccount.id, input)}
            suggestCompany={(address) => api.companyFor(currentAccount.id, address)}
            onDelete={(c) => deleteContact(currentAccount.id, c)}
            onSaveCompany={(input) => saveCompany(currentAccount.id, input)}
            onImport={(list) => importContacts(currentAccount.id, list)}
            onWrite={(to) => newMessage({ to })}
          />
        ) : view === "todo" ? (
          <TodoView
            key={currentAccount.id}
            account={currentAccount}
            onOpenMessage={(folder, uid) => {
              setView("mail");
              selectFolder(currentAccount.id, folder);
              void openMessage(uid);
            }}
            onToast={showToast}
          />
        ) : view === "jev" ? (
          <JevView
            key={currentAccount.id}
            account={currentAccount}
            folders={workspaceFolders}
            onFolders={(list) => setFolders((prev) => ({ ...prev, [currentAccount.id]: list }))}
            onToast={showToast}
          />
        ) : view === "chat" ? (
          <ChatView
            key={currentAccount.id}
            account={currentAccount}
            dropEnabled={!compose && !viewer && !addonsOpen && !addonPanel}
            onToast={showToast}
          />
        ) : addonView ? (
          <section className="sheet addon-view">
            <div className="addon-view-head">
              <AddonIcon addon={addonView.addon} size={18} />
              <h2>{addonView.hook.title}</h2>
              <span className="addon-by">
                {addonView.addon.manifest?.name !== addonView.hook.title && addonView.addon.manifest?.name}
              </span>
              {addonView.addon.dev && (
                <button className="btn btn-small" onClick={() => void reloadAddons(true)}>
                  <RotateCw />
                  Ricarica
                </button>
              )}
            </div>
            <AddonFrame
              key={`${addonView.key}:${addonReload}`}
              addon={addonView.addon}
              hook={addonView.hook}
              message={null}
              onCompose={composeFromAddon}
              onReply={async () => {
                throw new Error("Qui non c'è un messaggio a cui rispondere");
              }}
              onToast={showToast}
              onClose={() => setView("mail")}
            />
          </section>
        ) : (
          <>
        <section className="sheet">
          <MessageList
            title={currentFolder?.display ?? "Posta in arrivo"}
            subtitle={[currentAccount?.email, unseen > 0 ? `${unseen} da leggere` : ""].filter(Boolean).join(" · ")}
            page={page}
            showRecipient={showRecipient}
            contactOf={contactOf}
            selectedUid={selectedUid}
            besideUid={
              side && side.accountId === currentAccount.id && side.folder === current?.folder ? side.uid : null
            }
            loadingOlder={loadingOlder}
            onSelect={(uid) => void openMessage(uid)}
            onActivate={
              currentFolder?.role === "drafts"
                ? (uid) => void continueDraft({ accountId: currentAccount.id, folder: currentFolder.name, uid })
                : undefined
            }
            onDelete={(uid) => current && void deleteMessage({ ...current, uid })}
            onLoadOlder={() => void loadOlder()}
          />
        </section>
        <section className="sheet">
          {readerFor(mainKey, opened, selected, opening, openError, "main")}
        </section>
        {sideShown && side && (
          <SideSheet where={sideWhere} onClose={closeSide}>
            {readerFor(side, side.opened, side.summary, side.loading, side.error, "side")}
          </SideSheet>
        )}
          </>
        )}
        {claudeMounted && (
          <ClaudePanel
            open={claudeOpen}
            status={claudeStatus}
            onRefresh={refreshClaude}
            openSubject={view === "mail" && opened ? opened.subject : null}
            composeSubject={composeOpen && composeLive ? composeLive.live.subject : null}
            ask={claudeAsk}
            onAsked={() => setClaudeAsk(null)}
            focused={claudeFocus}
            follow={claudeFollow}
            onFollow={followOpenMessage}
            onFocus={(on) => openKey && setClaudeOverride({ key: openKey, on })}
            onToast={showToast}
            onClose={toggleClaude}
          />
        )}
      </div>

      {claudeRequests.length > 0 && (
        <ClaudeRequestDialog
          key={claudeRequests[0].id}
          request={claudeRequests[0]}
          total={claudeRequests.length}
          busy={answering}
          canEdit={!compose}
          onAnswer={(answer) => void answerClaude(claudeRequests[0], answer)}
        />
      )}

      {addonPanel && (
        <AddonPanel
          addon={addonPanel.entry.addon}
          hook={addonPanel.entry.hook}
          message={addonPanel.message}
          reloadKey={addonReload}
          onReload={() => void reloadAddons(true)}
          onCompose={(draft) => {
            composeFromAddon(draft);
            setAddonPanel(null);
          }}
          onReply={async (body, all) => {
            await replyFromAddon(addonPanel.message, body, all);
            setAddonPanel(null);
          }}
          onToast={showToast}
          onClose={closeAddonPanel}
        />
      )}

      {addonsOpen && (
        <AddonsDialog installed={addons} onChanged={reloadAddons} onToast={showToast} onClose={closeAddons} />
      )}

      {compose && (
        // Ogni spazio di lavoro scrive dalla sua casella.
        <Compose
          accounts={accounts.filter((a) => a.id === compose.accountId)}
          initial={compose}
          onClose={() => setCompose(null)}
          onSent={onSent}
          onDraftSaved={(saved, previous, closing) => onDraftSaved(compose.accountId, saved, previous, closing)}
          onOpenClaude={openClaude}
          claudeInset={claudeInset}
          onLive={onComposeLive}
        />
      )}

      {viewer && (
        <Viewer
          state={viewer}
          craftMissing={(craftStatus?.missing.length ?? 0) > 0}
          onClose={closeViewer}
          onSave={() => viewerSource.current && void saveAttachment(viewerSource.current, viewer.attachment)}
          onOpenNative={() => void openViewerNative()}
          onOpenSystem={() => viewerSource.current && void openAttachment(viewerSource.current, viewer.attachment)}
          onInstallCraft={() => setCraftSetup(true)}
        />
      )}

      {craftSetup && craftStatus && (
        <ArtCraftSetup
          status={craftStatus}
          onClose={(installed) => {
            setCraftSetup(false);
            if (installed) showToast("ArtCraft è installato");
            void api.craftStatus().then(setCraftStatus);
          }}
        />
      )}

      {addingAccount && (
        <div className="overlay">
          <AccountForm onAdded={(a) => void onAccountAdded(a)} onCancel={() => setAddingAccount(false)} />
        </div>
      )}

      {signatureFor && accounts && (
        <SignaturesDialog
          accounts={accounts}
          accountId={signatureFor.id}
          onClose={() => setSignatureFor(null)}
          onAccounts={setAccounts}
        />
      )}

      {sortingOpen && (
        <SortingFeedback
          key={`${sortingOpen.accountId}/${sortingOpen.folder}/${sortingOpen.uid}`}
          accountId={sortingOpen.accountId}
          folder={sortingOpen.folder}
          uid={sortingOpen.uid}
          subject={sortingOpen.subject}
          onSend={askSorting}
          onClose={() => setSortingOpen(null)}
        />
      )}

      {rulesOpen && accounts?.some((a) => a.id === rulesOpen.accountId) && (
        <RulesDialog
          account={accounts.find((a) => a.id === rulesOpen.accountId)!}
          folders={folders[rulesOpen.accountId] ?? []}
          initial={rulesOpen}
          onClose={() => setRulesOpen(null)}
          onSaved={(rules) => setMailRules((prev) => ({ ...prev, [rulesOpen.accountId]: rules }))}
          onFolders={(list) => setFolders((prev) => ({ ...prev, [rulesOpen.accountId]: list }))}
          onToast={showToast}
        />
      )}

      {toast && (
        <div className={`toast ${toast.kind}`} role="status">
          {toast.kind === "info" ? <CircleCheck /> : <TriangleAlert />}
          {toast.text}
        </div>
      )}
    </div>
  );
}
