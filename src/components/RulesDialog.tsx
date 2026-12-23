import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  CalendarRange,
  Check,
  Clock,
  Import,
  ListFilter,
  LoaderCircle,
  Plus,
  Power,
  ScrollText,
  Trash,
  TriangleAlert,
  X,
} from "lucide-react";
import {
  api,
  errorText,
  type Account,
  type AutoReply,
  type Folder,
  type MailRule,
  type MailRules,
  type OutlookRule,
  type RuleLogEntry,
} from "../api";
import { listDate } from "../format";
import { newId, newRule, presetReply, replyStatus, thenSummary, whenSummary, whenText, type Preset } from "../rules";
import { Help } from "./Help";
import { OutlookRulesImport } from "./OutlookRulesImport";
import { ReplyEditor } from "./ReplyEditor";
import { RuleEditor } from "./RuleEditor";

export type RulesTab = "rules" | "replies" | "log";

/** Come si apre la finestra: scheda, ed eventualmente una regola nuova per un mittente o una risposta da mostrare. */
export interface RulesOpen {
  accountId: string;
  tab: RulesTab;
  ruleFrom?: { name: string; address: string };
  replyId?: string;
}

interface Props {
  account: Account;
  folders: Folder[];
  initial: RulesOpen;
  onClose: () => void;
  onSaved: (rules: MailRules) => void;
  onFolders: (folders: Folder[]) => void;
  onToast: (text: string, kind?: "info" | "error") => void;
}

const same = (a: MailRules | null, b: MailRules | null) => JSON.stringify(a) === JSON.stringify(b);

const PRESETS: { kind: Preset; label: string; icon: typeof Clock }[] = [
  { kind: "period", label: "Ferie o chiusura", icon: CalendarRange },
  { kind: "outsideHours", label: "Fuori orario", icon: Clock },
  { kind: "always", label: "Assente", icon: Power },
];

/** Regole, risposte automatiche e registro di una casella. */
export function RulesDialog({ account, folders, initial, onClose, onSaved, onFolders, onToast }: Props) {
  const [saved, setSaved] = useState<MailRules | null>(null);
  const [draft, setDraft] = useState<MailRules | null>(null);
  const [tab, setTab] = useState<RulesTab>(initial.tab);
  const [ruleId, setRuleId] = useState<string | null>(null);
  const [replyId, setReplyId] = useState<string | null>(initial.replyId ?? null);
  const [importing, setImporting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [flash, setFlash] = useState(false);
  const [error, setError] = useState("");
  const [askClose, setAskClose] = useState(false);
  const [signatureName, setSignatureName] = useState<string | null>(null);
  const [now, setNow] = useState(() => new Date());

  useEffect(() => {
    void (async () => {
      try {
        const loaded = await api.rules(account.id);
        setSaved(loaded);
        if (initial.ruleFrom) {
          const r = newRule(initial.ruleFrom);
          setDraft({ ...loaded, rules: [...loaded.rules, r] });
          setRuleId(r.id);
        } else {
          setDraft(loaded);
          setRuleId(loaded.rules[0]?.id ?? null);
        }
        if (!initial.replyId) setReplyId(loaded.replies[0]?.id ?? null);
      } catch (e) {
        setError(errorText(e));
      }
    })();
    const sigId = account.signatureReply;
    if (sigId) void api.signatures().then((all) => setSignatureName(all.find((s) => s.id === sigId)?.name ?? null));
    // Una lettura all'apertura: la finestra è di una casella sola.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Gli stati "attiva adesso" cambiano con l'ora.
  useEffect(() => {
    const timer = window.setInterval(() => setNow(new Date()), 30_000);
    return () => window.clearInterval(timer);
  }, []);

  const dirty = !same(saved, draft);

  // Claude ha salvato regole o risposte (dopo la conferma): si vedono subito, a meno
  // di modifiche non salvate qui, che restano e lo dicono.
  const dirtyNow = useRef(dirty);
  dirtyNow.current = dirty;
  useEffect(() => {
    const unlisten = listen<{ accountId: string }>("rules-changed", ({ payload }) => {
      if (payload.accountId !== account.id) return;
      void api.rules(account.id).then((loaded) => {
        setSaved(loaded);
        onSaved(loaded);
        if (dirtyNow.current) setError("Claude ha appena salvato regole o risposte: se salvi qui, le tue modifiche sostituiscono le sue");
        else setDraft(loaded);
      });
    });
    return () => void unlisten.then((f) => f());
  }, [account.id, onSaved]);

  const save = useCallback(
    async (cfg: MailRules | null = draft): Promise<boolean> => {
      if (!cfg) return false;
      setBusy(true);
      setError("");
      try {
        const clean = await api.saveRules(account.id, cfg);
        setSaved(clean);
        setDraft(clean);
        onSaved(clean);
        setFlash(true);
        window.setTimeout(() => setFlash(false), 2000);
        return true;
      } catch (e) {
        setError(errorText(e));
        return false;
      } finally {
        setBusy(false);
      }
    },
    [account.id, draft, onSaved],
  );

  const close = () => (dirty ? setAskClose(true) : onClose());

  const rules = draft?.rules ?? [];
  const replies = draft?.replies ?? [];
  const rule = rules.find((r) => r.id === ruleId) ?? null;
  const reply = replies.find((r) => r.id === replyId) ?? null;
  const savedRule = (r: MailRule) => JSON.stringify(saved?.rules.find((x) => x.id === r.id)) === JSON.stringify(r);
  const activeReplies = replies.filter((r) => replyStatus(r, now).tone === "on").length;

  const setRules = (list: MailRule[]) => setDraft((d) => d && { ...d, rules: list });
  const setReplies = (list: AutoReply[]) => setDraft((d) => d && { ...d, replies: list });
  const updateRule = (r: MailRule) => setRules(rules.map((x) => (x.id === r.id ? r : x)));
  const updateReply = (r: AutoReply) => setReplies(replies.map((x) => (x.id === r.id ? r : x)));

  const moveRule = (id: string, delta: -1 | 1) => {
    const i = rules.findIndex((r) => r.id === id);
    const j = i + delta;
    if (i < 0 || j < 0 || j >= rules.length) return;
    const list = [...rules];
    [list[i], list[j]] = [list[j], list[i]];
    setRules(list);
  };

  const createFolder = async (name: string) => {
    const created = await api.createFolder(account.id, name);
    onFolders(created.folders);
    return created.name;
  };

  const importOutlook = async (picked: OutlookRule[]) => {
    if (!draft) return;
    // Cartelle che sul server non ci sono ancora: una volta per nome.
    const made = new Map<string, string>();
    for (const p of picked) {
      const key = p.missingFolder?.toLowerCase();
      if (p.missingFolder && key && !made.has(key)) made.set(key, await createFolder(p.missingFolder));
    }
    const added = picked.map((p) => ({
      ...p.rule,
      id: newId(),
      actions: { ...p.rule.actions, moveTo: p.missingFolder ? made.get(p.missingFolder.toLowerCase())! : p.rule.actions.moveTo },
    }));
    const next = { ...draft, rules: [...draft.rules, ...added] };
    setDraft(next);
    setImporting(false);
    setRuleId(added[0]?.id ?? ruleId);
    if (await save(next)) {
      onToast(added.length === 1 ? "Importata 1 regola da Outlook" : `Importate ${added.length} regole da Outlook`);
    }
  };

  const applyExisting = async (r: MailRule, dryRun: boolean) => {
    const result = await api.applyRuleToExisting(account.id, r.id, dryRun);
    if (!dryRun) {
      onToast(
        result.applied === 1
          ? `«${r.name}» applicata a 1 messaggio`
          : `«${r.name}» applicata a ${result.applied} messaggi`,
      );
    }
    return result;
  };

  const addRule = () => {
    const r = newRule();
    setRules([...rules, r]);
    setRuleId(r.id);
    setImporting(false);
  };

  const addReply = (kind: Preset) => {
    const r = presetReply(kind);
    setReplies([...replies, r]);
    setReplyId(r.id);
  };

  return (
    <div
      className="overlay"
      onKeyDown={(e) => {
        if (e.key === "Escape") close();
      }}
    >
      <div className="dialog rules-dialog">
        <div className="dialog-head">
          <ListFilter />
          <h3>{account.email}</h3>
          <div className="tabs" role="tablist">
            <button role="tab" aria-selected={tab === "rules"} className={tab === "rules" ? "active" : ""} onClick={() => setTab("rules")}>
              Regole{rules.length > 0 ? ` (${rules.length})` : ""}
            </button>
            <button
              role="tab"
              aria-selected={tab === "replies"}
              className={tab === "replies" ? "active" : ""}
              onClick={() => setTab("replies")}
            >
              Risposte automatiche
              {activeReplies > 0 && <span className="tab-dot" title="Una risposta automatica è attiva adesso" />}
            </button>
            <button role="tab" aria-selected={tab === "log"} className={tab === "log" ? "active" : ""} onClick={() => setTab("log")}>
              Registro
            </button>
          </div>
          <button className="btn btn-ghost icon-btn" onClick={close} aria-label="Chiudi">
            <X />
          </button>
        </div>

        {askClose && (
          <div className="compose-warning">
            <TriangleAlert />
            <span className="grow">Ci sono modifiche non salvate.</span>
            <button className="btn btn-small btn-primary" onClick={() => void save().then((ok) => ok && onClose())}>
              <Check />
              Salva
            </button>
            <button className="btn btn-small btn-danger" onClick={onClose}>
              <Trash />
              Scarta
            </button>
            <button className="btn btn-small" onClick={() => setAskClose(false)}>
              Continua a modificare
            </button>
          </div>
        )}

        {draft === null ? (
          <div className="empty">{error ? <div className="form-error">{error}</div> : <LoaderCircle className="spin" />}</div>
        ) : tab === "log" ? (
          <RulesLog accountId={account.id} />
        ) : (
          <div className="sig-body rules-body">
            <div className="sig-list">
              <div className="rules-list-head">
                {tab === "rules" ? "Dall'alto in basso" : "Risposte"}
                {tab === "rules" ? (
                  <Help align="left">
                    Postamon applica le regole ai messaggi che arrivano in Posta in arrivo mentre è aperto, su questo
                    PC o su un altro con le stesse regole: ogni messaggio una volta sola. Se Postamon è chiuso, i
                    messaggi arrivati nel frattempo passano dalle regole alla riapertura.
                  </Help>
                ) : (
                  <Help align="left">
                    Le risposte automatiche le manda Postamon: partono quando Postamon è aperto su un PC acceso. Per
                    le ferie lascia Postamon aperto su un PC che resta acceso. Ogni risposta ha la sua copia in
                    Posta inviata, e il registro dice a chi è partita.
                  </Help>
                )}
              </div>
              {tab === "rules"
                ? rules.map((r) => (
                    <ListItem
                      key={r.id}
                      active={!importing && r.id === ruleId}
                      enabled={r.enabled}
                      name={r.name || "Senza nome"}
                      sub={[whenSummary(r), thenSummary(r, folders)].filter(Boolean).join(" → ")}
                      onSelect={() => {
                        setRuleId(r.id);
                        setImporting(false);
                      }}
                      onToggle={(enabled) => updateRule({ ...r, enabled })}
                    />
                  ))
                : replies.map((r) => {
                    const status = replyStatus(r, now);
                    return (
                      <ListItem
                        key={r.id}
                        active={r.id === replyId}
                        enabled={r.enabled}
                        name={r.name || "Senza nome"}
                        sub={whenText(r)}
                        status={status}
                        onSelect={() => setReplyId(r.id)}
                        onToggle={(enabled) => updateReply({ ...r, enabled })}
                      />
                    );
                  })}
              <div className="sig-list-actions rules-list-actions">
                {tab === "rules" ? (
                  <>
                    <button className="btn btn-small" onClick={addRule}>
                      <Plus />
                      Nuova regola
                    </button>
                    <button className="btn btn-small" onClick={() => setImporting(true)}>
                      <Import />
                      Importa da Outlook
                    </button>
                  </>
                ) : (
                  PRESETS.map(({ kind, label, icon: Icon }) => (
                    <button key={kind} className="btn btn-small" onClick={() => addReply(kind)}>
                      <Icon />
                      {label}
                    </button>
                  ))
                )}
              </div>
            </div>

            <div className="sig-edit rules-edit">
              {tab === "rules" ? (
                importing ? (
                  <OutlookRulesImport
                    accountId={account.id}
                    email={account.email}
                    folders={folders}
                    existing={rules}
                    onImport={importOutlook}
                    onClose={() => setImporting(false)}
                  />
                ) : rule ? (
                  <RuleEditor
                    rule={rule}
                    folders={folders}
                    saved={savedRule(rule)}
                    canUp={rules[0]?.id !== rule.id}
                    canDown={rules[rules.length - 1]?.id !== rule.id}
                    onChange={updateRule}
                    onMove={(delta) => moveRule(rule.id, delta)}
                    onDelete={() => {
                      const rest = rules.filter((x) => x.id !== rule.id);
                      setRules(rest);
                      setRuleId(rest[0]?.id ?? null);
                    }}
                    onCreateFolder={createFolder}
                    onApplyExisting={(dryRun) => applyExisting(rule, dryRun)}
                  />
                ) : (
                  <div className="empty">
                    <div>
                      <ListFilter />
                      <div>Con le regole i messaggi che arrivano si smistano nelle cartelle o si inoltrano da soli.</div>
                      <div className="rules-empty-actions">
                        <button className="btn btn-small" onClick={addRule}>
                          <Plus />
                          Nuova regola
                        </button>
                        <button className="btn btn-small" onClick={() => setImporting(true)}>
                          <Import />
                          Importa da Outlook
                        </button>
                      </div>
                    </div>
                  </div>
                )
              ) : reply ? (
                <ReplyEditor
                  reply={reply}
                  signatureName={signatureName}
                  onChange={updateReply}
                  onDelete={() => {
                    const rest = replies.filter((x) => x.id !== reply.id);
                    setReplies(rest);
                    setReplyId(rest[0]?.id ?? null);
                  }}
                />
              ) : (
                <div className="empty">
                  <div>
                    <Clock />
                    <div>Una risposta automatica per le ferie, fuori dall'orario di lavoro o quando sei assente.</div>
                    <div className="rules-empty-actions">
                      {PRESETS.map(({ kind, label, icon: Icon }) => (
                        <button key={kind} className="btn btn-small" onClick={() => addReply(kind)}>
                          <Icon />
                          {label}
                        </button>
                      ))}
                    </div>
                  </div>
                </div>
              )}
            </div>
          </div>
        )}

        {draft !== null && tab !== "log" && (
          <div className="rules-foot">
            {error ? <div className="form-error grow">{error}</div> : <span className="grow rules-foot-status">{dirty ? "Modifiche non salvate" : flash ? "Salvato" : ""}</span>}
            <button className="btn" disabled={!dirty || busy} onClick={() => setDraft(saved)}>
              Annulla modifiche
            </button>
            <button className="btn btn-primary" disabled={!dirty || busy} onClick={() => void save()}>
              {busy ? <LoaderCircle className="spin" /> : <Check />}
              Salva
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

function ListItem({
  active,
  enabled,
  name,
  sub,
  status,
  onSelect,
  onToggle,
}: {
  active: boolean;
  enabled: boolean;
  name: string;
  sub: string;
  status?: { text: string; tone: string };
  onSelect: () => void;
  onToggle: (enabled: boolean) => void;
}) {
  return (
    <div
      role="button"
      tabIndex={0}
      className={`sig-item rules-item ${active ? "active" : ""} ${enabled ? "" : "off"}`}
      onClick={onSelect}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onSelect();
        }
      }}
    >
      <input
        type="checkbox"
        checked={enabled}
        aria-label={enabled ? "Spegni" : "Accendi"}
        title={enabled ? "Accesa: togli la spunta per spegnerla" : "Spenta: metti la spunta per accenderla"}
        onClick={(e) => e.stopPropagation()}
        onChange={(e) => onToggle(e.target.checked)}
      />
      <span className="rules-item-text">
        <span className="sig-item-name">{name}</span>
        <span className="sig-item-used">{sub}</span>
        {status && <span className={`rules-status ${status.tone}`}>{status.text}</span>}
      </span>
    </div>
  );
}

/** "oggi 10:42", "ieri 10:42", "21 ott, 10:42" */
function logDate(seconds: number): string {
  const d = new Date(seconds * 1000);
  const time = d.toLocaleTimeString("it-IT", { hour: "2-digit", minute: "2-digit" });
  const day = listDate(seconds);
  if (day === time) return `oggi ${time}`;
  if (day === "ieri") return `ieri ${time}`;
  return `${d.toLocaleDateString("it-IT", { day: "numeric", month: "short" })}, ${time}`;
}

/** Che cosa hanno fatto regole e risposte, dal più recente. */
function RulesLog({ accountId }: { accountId: string }) {
  const [list, setList] = useState<RuleLogEntry[] | null>(null);
  const [error, setError] = useState("");

  const load = useCallback(async () => {
    try {
      setList(await api.rulesLog(accountId));
    } catch (e) {
      setError(errorText(e));
    }
  }, [accountId]);

  useEffect(() => {
    void load();
    const unlisten = listen<{ accountId: string }>("rules-log", ({ payload }) => {
      if (payload.accountId === accountId) void load();
    });
    return () => void unlisten.then((f) => f());
  }, [accountId, load]);

  const rows = useMemo(() => list ?? [], [list]);
  if (error) return <div className="empty"><div className="form-error">{error}</div></div>;
  if (list === null) return <div className="empty"><LoaderCircle className="spin" /></div>;
  if (rows.length === 0) {
    return (
      <div className="empty">
        <div>
          <ScrollText />
          <div>Qui compaiono i messaggi spostati, inoltrati o a cui è partita una risposta automatica.</div>
        </div>
      </div>
    );
  }
  return (
    <div className="rules-log">
      {rows.map((e) => (
        <div key={e.id} className="log-item">
          <div className="log-head">
            <span className="log-from">{e.fromName || e.fromAddr}</span>
            <span className="log-time">{logDate(e.at)}</span>
          </div>
          <div className="log-subject">{e.subject || "(senza oggetto)"}</div>
          <ul className="log-done">
            {e.done.map((d, i) => (
              <li key={`d${i}`}>
                <Check />
                {d}
              </li>
            ))}
            {e.errors.map((d, i) => (
              <li key={`e${i}`} className="err">
                <TriangleAlert />
                {d}
              </li>
            ))}
          </ul>
          {e.rules.length > 0 && <div className="log-rules">{e.rules.join(" · ")}</div>}
        </div>
      ))}
    </div>
  );
}
