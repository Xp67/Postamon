import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronDown,
  CircleCheck,
  Eraser,
  ExternalLink,
  FolderInput,
  FolderPlus,
  Gauge,
  KeyRound,
  ListChecks,
  LoaderCircle,
  Play,
  Plus,
  ScrollText,
  Signpost,
  Sparkles,
  SquareCheckBig,
  Trash,
  TriangleAlert,
  X,
  Zap,
} from "lucide-react";
import {
  api,
  errorText,
  type Account,
  type Folder,
  type JevActions,
  type JevAnswer,
  type JevConfig,
  type JevKeyStatus,
  type JevKeyTest,
  type JevLogEntry,
  type JevOutcome,
  type JevQuestion,
  type JevReaction,
} from "../api";
import { listDate } from "../format";
import {
  DUE_OPTIONS,
  KINDS,
  answerActions,
  archiveFolder,
  blankAnswer,
  changeKind,
  cost,
  dueLabel,
  hasActions,
  noReaction,
  offersFolder,
  pct,
  pendingTrials,
  presetQuestion,
  promoFolder,
  questionSummary,
  recommendedQuestions,
  targetFolders,
  type Preset,
} from "../jev";
import { Help } from "./Help";

const CONSOLE_URL = "https://console.typesafe.ai";
const TRIAL_SIZES = [10, 25, 50];
/** Voce della scelta della cartella che non è una cartella. */
const NEW_FOLDER = "\u0000nuova";

/** Modifiche non salvate di ogni casella: restano se si passa a un'altra sezione e si torna. */
const drafts = new Map<string, JevConfig>();

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/** "oggi 10:42", "ieri 10:42", "21 ott, 10:42" */
function when(seconds: number): string {
  const d = new Date(seconds * 1000);
  const time = d.toLocaleTimeString("it-IT", { hour: "2-digit", minute: "2-digit" });
  const day = listDate(seconds);
  if (day === time) return `oggi ${time}`;
  if (day === "ieri") return `ieri ${time}`;
  return `${d.toLocaleDateString("it-IT", { day: "numeric", month: "short" })}, ${time}`;
}

const PRESETS: { kind: Preset; label: string; icon: typeof Gauge }[] = [
  { kind: "folders", label: "Smista nelle cartelle", icon: FolderInput },
  { kind: "yesNo", label: "Sì o no", icon: SquareCheckBig },
  { kind: "score", label: "Punteggio", icon: Gauge },
];

type Tab = "questions" | "results";

interface Props {
  account: Account;
  folders: Folder[];
  onFolders: (folders: Folder[]) => void;
  onToast: (text: string, kind?: "info" | "error") => void;
}

/** Sezione Jev di una casella: domande e risposte, risultati, chiave di TypeSafe. */
export function JevView({ account, folders, onFolders, onToast }: Props) {
  const [saved, setSaved] = useState<JevConfig | null>(null);
  const [draft, setDraft] = useState<JevConfig | null>(null);
  const [tab, setTab] = useState<Tab>("questions");
  const [questionId, setQuestionId] = useState<string | null>(null);
  const [resultId, setResultId] = useState<number | null>(null);
  const [keyOpen, setKeyOpen] = useState(false);
  const [key, setKey] = useState<JevKeyStatus | null>(null);
  const [log, setLog] = useState<JevLogEntry[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [flash, setFlash] = useState(false);
  const [trying, setTrying] = useState(false);
  const [trialError, setTrialError] = useState("");
  const [confirm, setConfirm] = useState<"apply" | "clear" | null>(null);

  useEffect(() => {
    void (async () => {
      try {
        const loaded = await api.jevGet(account.id);
        const kept = drafts.get(account.id) ?? loaded;
        setSaved(loaded);
        setDraft(kept);
        setQuestionId(kept.questions[0]?.id ?? null);
      } catch (e) {
        setError(errorText(e));
      }
    })();
    void api
      .jevKeyStatus()
      .then((s) => {
        setKey(s);
        if (!s.saved) setKeyOpen(true);
      })
      .catch((e) => setError(errorText(e)));
  }, [account.id]);

  const dirty = saved !== null && draft !== null && !same(saved, draft);

  // Le modifiche non salvate restano per quando si torna nella sezione.
  const latest = useRef({ dirty, draft });
  latest.current = { dirty, draft };
  useEffect(
    () => () => {
      const { dirty: d, draft: kept } = latest.current;
      if (d && kept) drafts.set(account.id, kept);
      else drafts.delete(account.id);
    },
    [account.id],
  );

  // Claude ha salvato le domande (dopo la conferma): si vedono subito, a meno di
  // modifiche non salvate qui, che restano e lo dicono.
  useEffect(() => {
    const unlisten = listen<{ accountId: string }>("jev-changed", ({ payload }) => {
      if (payload.accountId !== account.id) return;
      void api.jevGet(account.id).then((loaded) => {
        setSaved(loaded);
        if (latest.current.dirty) {
          setError("Claude ha appena salvato le domande: se salvi qui, le tue modifiche sostituiscono le sue");
          return;
        }
        setDraft(loaded);
        drafts.delete(account.id);
        setQuestionId((id) => (loaded.questions.some((q) => q.id === id) ? id : (loaded.questions[0]?.id ?? null)));
      });
    });
    return () => void unlisten.then((f) => f());
  }, [account.id]);

  const loadLog = useCallback(async () => {
    try {
      setLog(await api.jevLog(account.id));
    } catch (e) {
      setError(errorText(e));
    }
  }, [account.id]);

  useEffect(() => {
    void loadLog();
    const unlisten = listen<{ accountId: string }>("jev-log", ({ payload }) => {
      if (payload.accountId === account.id) void loadLog();
    });
    return () => void unlisten.then((f) => f());
  }, [account.id, loadLog]);

  const save = async () => {
    if (!draft) return;
    setBusy(true);
    setError("");
    try {
      const clean = await api.jevSave(account.id, draft);
      setSaved(clean);
      setDraft(clean);
      drafts.delete(account.id);
      setFlash(true);
      window.setTimeout(() => setFlash(false), 2000);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const questions = draft?.questions ?? [];
  const question = questions.find((q) => q.id === questionId) ?? null;
  const setQuestions = (list: JevQuestion[]) => setDraft((d) => d && { ...d, questions: list });
  const update = (q: JevQuestion) => setQuestions(questions.map((x) => (x.id === q.id ? q : x)));

  const addQuestion = (kind: Preset) => {
    const q = presetQuestion(kind, folders);
    setQuestions([...questions, q]);
    setQuestionId(q.id);
    setTab("questions");
    setKeyOpen(false);
  };

  const [preparing, setPreparing] = useState(false);
  /**
   * Spam e pubblicità più le tre domande dei da fare, sulle cartelle della
   * casella (quelle che mancano si creano). Se ci sono già, si rifanno.
   */
  const addRecommended = async () => {
    setPreparing(true);
    try {
      const made: string[] = [];
      const ensure = async (found: Folder | undefined, name: string) => {
        if (found) return found.name;
        const created = await createFolder(name);
        made.push(name);
        return created;
      };
      const promo = await ensure(promoFolder(folders), "Promozioni");
      const offers = await ensure(offersFolder(folders), "Offerte");
      const archive = await ensure(archiveFolder(folders), "Archivio");
      const junk = folders.find((f) => f.role === "junk")?.name ?? null;
      const list = recommendedQuestions({ promo, offers, archive, junk });
      const names = new Set(list.map((q) => q.name));
      setDraft((d) => d && { ...d, questions: [...d.questions.filter((q) => !names.has(q.name)), ...list] });
      setQuestionId(list[0].id);
      setTab("questions");
      setKeyOpen(false);
      const folderNote =
        made.length === 0
          ? ""
          : ` e ${made.length === 1 ? "cartella" : "cartelle"} ${made.map((n) => `«${n}»`).join(", ")} ${made.length === 1 ? "creata" : "create"}`;
      onToast(`Domande consigliate pronte${folderNote}: controllale e salva`);
    } catch (e) {
      onToast(errorText(e), "error");
    } finally {
      setPreparing(false);
    }
  };

  const moveQuestion = (id: string, delta: -1 | 1) => {
    const i = questions.findIndex((q) => q.id === id);
    const j = i + delta;
    if (i < 0 || j < 0 || j >= questions.length) return;
    const list = [...questions];
    [list[i], list[j]] = [list[j], list[i]];
    setQuestions(list);
  };

  const createFolder = async (name: string) => {
    const created = await api.createFolder(account.id, name);
    onFolders(created.folders);
    return created.name;
  };

  /** Come per la posta vera: tutte le domande accese, più quella aperta anche se spenta. */
  const runTrial = async (q: JevQuestion, limit: number) => {
    setTrying(true);
    setTrialError("");
    try {
      const asked = questions.filter((x) => x.enabled || x.id === q.id);
      const entries = await api.jevTry(account.id, asked, limit);
      await loadLog();
      setTab("results");
      setKeyOpen(false);
      setResultId(entries[0]?.id ?? null);
      const sure = entries.filter((e) => (e.outcomes ?? []).some((o) => o.sure)).length;
      onToast(`Prova su ${entries.length} messaggi: Jev è sicuro su ${sure}`);
    } catch (e) {
      setTrialError(errorText(e));
    } finally {
      setTrying(false);
    }
  };

  const apply = async (ids: number[]) => {
    const done = await api.jevApply(account.id, ids);
    await loadLog();
    const failed = done.filter((e) => e.errors.length > 0).length;
    const ok = done.length - failed;
    const text = `${ok === 1 ? "1 prova applicata" : `${ok} prove applicate`}${failed > 0 ? `, ${failed} non riuscite` : ""}`;
    onToast(text, failed > 0 ? "error" : "info");
  };

  const clearLog = async () => {
    try {
      await api.jevLogClear(account.id);
      setResultId(null);
      await loadLog();
    } catch (e) {
      onToast(errorText(e), "error");
    }
  };

  const entries = useMemo(() => log ?? [], [log]);
  const pending = useMemo(() => pendingTrials(entries), [entries]);
  const tokens = useMemo(() => entries.reduce((n, e) => n + e.tokens, 0), [entries]);
  const result = entries.find((e) => e.id === resultId) ?? null;

  const openTab = (t: Tab) => {
    setTab(t);
    setKeyOpen(false);
    setConfirm(null);
  };

  return (
    <>
      <section className="sheet jev-list-sheet">
        <div className="list-head">
          <div className="list-title">
            <h2>Jev</h2>
            <span className="sub">{account.email}</span>
          </div>
          <div className="segmented" role="group" aria-label="Che cosa mostrare">
            <button aria-pressed={tab === "questions"} onClick={() => openTab("questions")}>
              <ListChecks />
              Domande{questions.length > 0 ? ` (${questions.length})` : ""}
            </button>
            <button aria-pressed={tab === "results"} onClick={() => openTab("results")}>
              <ScrollText />
              Risultati
              {pending.length > 0 && <span className="tab-dot" title="Prove da applicare" />}
            </button>
          </div>
        </div>

        <div className="list jev-list">
          {tab === "questions" ? (
            questions.length === 0 ? (
              draft === null && !error ? (
                <div className="empty">
                  <LoaderCircle className="spin" />
                </div>
              ) : null
            ) : (
              <div className="jev-items">
                <div className="rules-list-head">
                  Dall'alto in basso
                  <Help align="left">
                    Le domande accese si fanno a ogni messaggio che arriva in Posta in arrivo, dopo le regole: se
                    una regola l'ha già spostato, Jev non si chiama. Se due risposte spostano il messaggio vince la
                    domanda più in alto.
                  </Help>
                </div>
                {questions.map((q) => (
                  <div
                    key={q.id}
                    role="button"
                    tabIndex={0}
                    className={`sig-item rules-item ${!keyOpen && q.id === questionId ? "active" : ""} ${q.enabled ? "" : "off"}`}
                    onClick={() => {
                      setQuestionId(q.id);
                      setKeyOpen(false);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        setQuestionId(q.id);
                        setKeyOpen(false);
                      }
                    }}
                  >
                    <input
                      type="checkbox"
                      checked={q.enabled}
                      aria-label={q.enabled ? "Spegni" : "Accendi"}
                      title={q.enabled ? "Accesa: togli la spunta per spegnerla" : "Spenta: metti la spunta per accenderla"}
                      onClick={(e) => e.stopPropagation()}
                      onChange={(e) => update({ ...q, enabled: e.target.checked })}
                    />
                    <span className="rules-item-text">
                      <span className="sig-item-name">{q.name || "Senza nome"}</span>
                      <span className="sig-item-used">{questionSummary(q, folders)}</span>
                    </span>
                  </div>
                ))}
              </div>
            )
          ) : log === null ? (
            <div className="empty">
              <LoaderCircle className="spin" />
            </div>
          ) : entries.length === 0 ? (
            <div className="empty">
              <div>
                <ScrollText />
                <div>Qui compaiono le risposte di Jev sui messaggi, anche quelle delle prove.</div>
              </div>
            </div>
          ) : (
            <>
              <div className="jev-results-head">
                <span className="grow" title={`${tokens.toLocaleString("it-IT")} token mandati a TypeSafe`}>
                  {entries.length === 1 ? "1 risultato" : `${entries.length} risultati`} · {cost(tokens)}
                </span>
                {pending.length > 0 && (
                  <button className="btn btn-small btn-primary" onClick={() => setConfirm("apply")}>
                    <Play />
                    Applica le prove ({pending.length})
                  </button>
                )}
                <button className="btn btn-ghost icon-btn" title="Svuota i risultati" aria-label="Svuota i risultati" onClick={() => setConfirm("clear")}>
                  <Eraser />
                </button>
              </div>
              {confirm && (
                <div className="compose-warning jev-confirm">
                  <span className="grow">
                    {confirm === "apply"
                      ? `Applicare ${pending.length === 1 ? "la prova" : `le ${pending.length} prove`} a Posta in arrivo?`
                      : "Svuotare tutti i risultati di questa casella?"}
                  </span>
                  <button
                    className={`btn btn-small ${confirm === "apply" ? "btn-primary" : "btn-danger"}`}
                    onClick={() => {
                      const what = confirm;
                      setConfirm(null);
                      if (what === "apply") void apply(pending.map((e) => e.id)).catch((e) => onToast(errorText(e), "error"));
                      else void clearLog();
                    }}
                  >
                    {confirm === "apply" ? <Play /> : <Eraser />}
                    {confirm === "apply" ? "Applica" : "Svuota"}
                  </button>
                  <button className="btn btn-small" onClick={() => setConfirm(null)}>
                    Annulla
                  </button>
                </div>
              )}
              {entries.map((e) => (
                <ResultRow
                  key={e.id}
                  entry={e}
                  active={!keyOpen && e.id === resultId}
                  onSelect={() => {
                    setResultId(e.id);
                    setKeyOpen(false);
                  }}
                />
              ))}
            </>
          )}
        </div>

        <div className="jev-list-foot">
          {tab === "questions" && (
            <div className="jev-add">
              <button className="btn btn-small" disabled={preparing} onClick={() => void addRecommended()}>
                {preparing ? <LoaderCircle className="spin" /> : <Sparkles />}
                Domande consigliate
              </button>
              {PRESETS.map(({ kind, label, icon: Icon }) => (
                <button key={kind} className="btn btn-small" onClick={() => addQuestion(kind)}>
                  <Icon />
                  {label}
                </button>
              ))}
            </div>
          )}
          <button className={`jev-key-row ${keyOpen ? "active" : ""}`} onClick={() => setKeyOpen(!keyOpen)}>
            <KeyRound />
            <span className="jev-key-text">
              <span className="jev-key-title">Chiave TypeSafe</span>
              <span className="jev-key-sub">{key === null ? "…" : key.saved ? `Salvata · ${key.hint}` : "Da aggiungere"}</span>
            </span>
            <span className={`jev-key-dot ${key?.saved ? "on" : ""}`} />
          </button>
        </div>
      </section>

      <section className="sheet jev-detail">
        {key && !key.saved && !keyOpen && (
          <div className="compose-warning">
            <TriangleAlert />
            <span className="grow">Senza la chiave di TypeSafe le domande non partono.</span>
            <button className="btn btn-small" onClick={() => setKeyOpen(true)}>
              <KeyRound />
              Aggiungi la chiave
            </button>
          </div>
        )}
        <div className="jev-pane">
          {keyOpen ? (
            <KeyPane status={key} onStatus={setKey} onToast={onToast} />
          ) : tab === "questions" ? (
            question ? (
              <QuestionEditor
                question={question}
                folders={folders}
                canUp={questions[0]?.id !== question.id}
                canDown={questions[questions.length - 1]?.id !== question.id}
                trying={trying}
                trialError={trialError}
                onChange={update}
                onMove={(delta) => moveQuestion(question.id, delta)}
                onDelete={() => {
                  const rest = questions.filter((x) => x.id !== question.id);
                  setQuestions(rest);
                  setQuestionId(rest[0]?.id ?? null);
                }}
                onCreateFolder={createFolder}
                onTry={(limit) => void runTrial(question, limit)}
              />
            ) : draft === null ? (
              <div className="empty">{error ? <div className="form-error">{error}</div> : <LoaderCircle className="spin" />}</div>
            ) : (
              <div className="empty">
                <div>
                  <Signpost />
                  <div>Una domanda a Jev su ogni messaggio che arriva: in quale cartella va, se è urgente, se è una fattura.</div>
                  <div className="rules-empty-actions">
                    <button className="btn btn-small btn-primary" disabled={preparing} onClick={() => void addRecommended()}>
                      {preparing ? <LoaderCircle className="spin" /> : <Sparkles />}
                      Domande consigliate
                    </button>
                    <Help>
                      Spam e pubblicità: lo spam va in Posta indesiderata e la pubblicità in Promozioni, tutti e due
                      già letti. Restano le offerte con dati pensati per te. Con chi è in rubrica serve più sicurezza e
                      la reazione scende di un gradino. Poi tre domande sui da fare: se la mail chiede qualcosa, che
                      cosa (l'inizio del titolo) ed entro quando (la scadenza).
                    </Help>
                    {PRESETS.map(({ kind, label, icon: Icon }) => (
                      <button key={kind} className="btn btn-small" onClick={() => addQuestion(kind)}>
                        <Icon />
                        {label}
                      </button>
                    ))}
                  </div>
                </div>
              </div>
            )
          ) : result ? (
            <ResultDetail entry={result} folders={folders} onApply={() => apply([result.id])} />
          ) : (
            <div className="empty">
              <div>
                <ScrollText />
                <div>Scegli un risultato per vedere che cosa ha risposto Jev.</div>
              </div>
            </div>
          )}
        </div>
        {draft !== null && (tab === "questions" || dirty) && (
          <div className="rules-foot">
            {error ? (
              <div className="form-error grow">{error}</div>
            ) : (
              <span className="grow rules-foot-status">{dirty ? "Modifiche non salvate" : flash ? "Salvato" : ""}</span>
            )}
            <button className="btn" disabled={!dirty || busy} onClick={() => setDraft(saved)}>
              Annulla modifiche
            </button>
            <button className="btn btn-primary" disabled={!dirty || busy} onClick={() => void save()}>
              {busy ? <LoaderCircle className="spin" /> : <Check />}
              Salva
            </button>
          </div>
        )}
      </section>
    </>
  );
}

// ---- domanda ----

function QuestionEditor({
  question: q,
  folders,
  canUp,
  canDown,
  trying,
  trialError,
  onChange,
  onMove,
  onDelete,
  onCreateFolder,
  onTry,
}: {
  question: JevQuestion;
  folders: Folder[];
  canUp: boolean;
  canDown: boolean;
  trying: boolean;
  trialError: string;
  onChange: (q: JevQuestion) => void;
  onMove: (delta: -1 | 1) => void;
  onDelete: () => void;
  onCreateFolder: (name: string) => Promise<string>;
  onTry: (limit: number) => void;
}) {
  const [askDelete, setAskDelete] = useState(false);
  const [size, setSize] = useState(TRIAL_SIZES[0]);
  /** La risposta con i dettagli aperti. */
  const [open, setOpen] = useState<number | null>(null);

  useEffect(() => {
    setAskDelete(false);
    setOpen(null);
  }, [q.id]);

  const set = (patch: Partial<JevQuestion>) => onChange({ ...q, ...patch });
  const setAnswer = (i: number, patch: Partial<JevAnswer>) =>
    set({ answers: q.answers.map((a, k) => (k === i ? { ...a, ...patch } : a)) });
  const moveAnswer = (i: number, delta: -1 | 1) => {
    const j = i + delta;
    if (j < 0 || j >= q.answers.length) return;
    const list = [...q.answers];
    [list[i], list[j]] = [list[j], list[i]];
    set({ answers: list });
    if (open === i) setOpen(j);
    else if (open === j) setOpen(i);
  };

  const placeholder =
    q.kind === "noul"
      ? "Il messaggio è una fattura o una nota di credito."
      : q.kind === "score"
        ? "Quanto è urgente rispondere a questo messaggio?"
        : "In quale cartella va questo messaggio?";

  return (
    <div className="rule-edit jev-edit">
      <div className="rule-edit-head">
        <input
          className="input rule-name"
          value={q.name}
          aria-label="Nome della domanda"
          placeholder="Nome della domanda"
          onChange={(e) => set({ name: e.target.value })}
        />
        <label className="rule-switch">
          <input type="checkbox" checked={q.enabled} onChange={(e) => set({ enabled: e.target.checked })} />
          Accesa
        </label>
        <button className="btn btn-ghost icon-btn" disabled={!canUp} onClick={() => onMove(-1)} title="Più in alto: vince sulle altre">
          <ArrowUp />
        </button>
        <button className="btn btn-ghost icon-btn" disabled={!canDown} onClick={() => onMove(1)} title="Più in basso">
          <ArrowDown />
        </button>
      </div>

      <div className="rule-section">
        <div className="rule-section-head">Tipo</div>
        <div className="segmented jev-kind" role="group" aria-label="Tipo di domanda">
          {KINDS.map((k) => (
            <button key={k.value} aria-pressed={q.kind === k.value} onClick={() => onChange(changeKind(q, k.value))}>
              {k.label}
            </button>
          ))}
        </div>
      </div>

      <div className="rule-section">
        <div className="rule-section-head">
          Domanda per Jev
          <Help>
            Jev legge mittente, destinatari, oggetto, se ci sono allegati e il testo nuovo del messaggio, senza le
            citazioni. Il nome della domanda non lo vede: scrivi qui tutto quello che serve.
            {q.kind === "noul" && " Per il sì o no va bene una frase: Jev dice quanto è probabile che sia vera."}
          </Help>
        </div>
        <textarea
          className="input jev-instructions"
          rows={Math.min(8, Math.max(3, Math.ceil(q.instructions.length / 105) + 1))}
          value={q.instructions}
          placeholder={placeholder}
          onChange={(e) => set({ instructions: e.target.value })}
        />
      </div>

      <div className="rule-section">
        <div className="rule-section-head">
          {q.kind === "score" ? "Gradini, dal più basso" : "Risposte possibili"}
          <Help>
            Jev sceglie sempre una di queste. La descrizione gli dice quando vale: più è chiara, più è sicuro. Il
            riquadro a destra dice che cosa fa Postamon con quella risposta: un clic lo apre.
            {q.kind === "choice" && " Per smistare tieni una risposta «Altro» che lascia il messaggio dov'è."}
          </Help>
        </div>
        {q.answers.map((a, i) => {
          const summary = answerActions(a, folders);
          return (
            <div key={i} className={`jev-answer-block ${open === i ? "open" : ""}`}>
              <div className={`jev-answer ${q.kind}`}>
                {q.kind === "score" && <span className="jev-step">{i + 1}</span>}
                <input
                  className="input jev-answer-label"
                  value={a.label}
                  readOnly={q.kind === "noul"}
                  aria-label="Risposta"
                  placeholder="Risposta"
                  onChange={(e) => setAnswer(i, { label: e.target.value })}
                />
                <input
                  className="input jev-answer-desc"
                  value={a.description}
                  aria-label="Quando vale"
                  placeholder={q.kind === "noul" ? (i === 0 ? "Quando è sì" : "Quando è no") : "Quando vale"}
                  onChange={(e) => setAnswer(i, { description: e.target.value })}
                />
                <button
                  type="button"
                  className={`jev-answer-acts ${summary ? "" : "none"}`}
                  aria-expanded={open === i}
                  title={summary || "Che cosa fa Postamon con questa risposta"}
                  onClick={() => setOpen(open === i ? null : i)}
                >
                  <span className="jev-answer-acts-text">{summary || "Niente"}</span>
                  <ChevronDown />
                </button>
                {q.kind === "score" && (
                  <>
                    <button className="btn btn-ghost icon-btn" disabled={i === 0} onClick={() => moveAnswer(i, -1)} aria-label="Più in basso sulla scala" title="Più in basso sulla scala">
                      <ArrowUp />
                    </button>
                    <button
                      className="btn btn-ghost icon-btn"
                      disabled={i === q.answers.length - 1}
                      onClick={() => moveAnswer(i, 1)}
                      aria-label="Più in alto sulla scala"
                      title="Più in alto sulla scala"
                    >
                      <ArrowDown />
                    </button>
                  </>
                )}
                {q.kind !== "noul" && (
                  <button
                    className="btn btn-ghost icon-btn"
                    aria-label="Togli la risposta"
                    title="Togli la risposta"
                    disabled={q.answers.length <= 2}
                    onClick={() => {
                      setOpen(null);
                      set({ answers: q.answers.filter((_, k) => k !== i) });
                    }}
                  >
                    <X />
                  </button>
                )}
              </div>
              {open === i && (
                <div className="jev-reaction">
                  <div className="jev-reaction-row">
                    <span className="jev-reaction-head">Allora</span>
                    <ReactionFields
                      r={a}
                      folders={folders}
                      label={`Cartella per «${a.label || "la risposta"}»`}
                      onCreateFolder={onCreateFolder}
                      onChange={(r) => setAnswer(i, { moveTo: r.moveTo, markRead: r.markRead, flag: r.flag, todo: r.todo })}
                    />
                  </div>
                  <div className="jev-reaction-row">
                    <span className="jev-reaction-head">Il da fare</span>
                    <label className="jev-inline">
                      Scadenza
                      <select
                        className="input"
                        value={a.dueDays ?? ""}
                        onChange={(e) => setAnswer(i, { dueDays: e.target.value === "" ? null : Number(e.target.value) })}
                      >
                        {DUE_OPTIONS.map((o) => (
                          <option key={o.label} value={o.days ?? ""}>
                            {o.label}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label className="jev-inline">
                      Inizio del titolo
                      <input
                        className="input jev-todo-title"
                        value={a.todoTitle}
                        maxLength={60}
                        placeholder="come «Rispondere»"
                        onChange={(e) => setAnswer(i, { todoTitle: e.target.value })}
                      />
                    </label>
                    <Help>
                      Valgono per il da fare che nasce dalla mail, anche se a crearlo è un'altra domanda: così una
                      domanda dice «entro quando» e un'altra «che cosa». La scadenza si conta dal giorno in cui è
                      arrivata la mail; se più risposte ne danno una vince la più vicina. Il titolo diventa
                      «Rispondere: oggetto della mail».
                    </Help>
                  </div>
                  <div className="jev-reaction-row">
                    <span className="jev-reaction-head">In rubrica</span>
                    <label className="rule-check">
                      <input
                        type="checkbox"
                        checked={a.contacts !== null}
                        onChange={(e) => setAnswer(i, { contacts: e.target.checked ? noReaction() : null })}
                      />
                      Se il mittente è in rubrica, fai altro
                    </label>
                    <Help>
                      Serve per le risposte da scartare, come spam e pubblicità: con chi conosci Postamon è più
                      morbido. I colleghi, cioè chi scrive dallo stesso dominio della casella, contano come in
                      rubrica, ma con queste risposte la loro mail non esce da Posta in arrivo: resta lì da leggere.
                    </Help>
                  </div>
                  {a.contacts && (
                    <div className="jev-reaction-row">
                      <span className="jev-reaction-head" />
                      <ReactionFields
                        r={a.contacts}
                        folders={folders}
                        label={`Cartella per «${a.label || "la risposta"}» se il mittente è in rubrica`}
                        onCreateFolder={onCreateFolder}
                        onChange={(r) => setAnswer(i, { contacts: r })}
                      />
                    </div>
                  )}
                </div>
              )}
            </div>
          );
        })}
        {q.kind !== "noul" && (
          <button
            className="btn btn-small rule-add"
            disabled={q.answers.length >= (q.kind === "score" ? 10 : 32)}
            onClick={() => set({ answers: [...q.answers, blankAnswer()] })}
          >
            <Plus />
            {q.kind === "score" ? "Aggiungi gradino" : "Aggiungi risposta"}
          </button>
        )}
      </div>

      <div className="rule-section">
        <div className="rule-section-head">
          Sicurezza minima
          <Help>
            Jev dice quanto è sicuro della risposta. Sotto questa soglia Postamon non fa niente: il messaggio resta
            dov'è e nei risultati compare come incerto. Per chi è in rubrica puoi chiedere più sicurezza: con i
            contatti si sbaglia meno volentieri.
          </Help>
        </div>
        <div className="jev-threshold">
          <input
            type="range"
            min={50}
            max={99}
            step={1}
            value={Math.round(q.threshold * 100)}
            aria-label="Sicurezza minima"
            onChange={(e) => set({ threshold: Number(e.target.value) / 100 })}
          />
          <span className="jev-threshold-value">{pct(q.threshold)}</span>
        </div>
        <label className="rule-check">
          <input
            type="checkbox"
            checked={q.contactThreshold !== null}
            onChange={(e) => set({ contactThreshold: e.target.checked ? Math.min(0.99, Math.max(q.threshold, 0.9)) : null })}
          />
          Per chi è in rubrica serve un'altra sicurezza
        </label>
        {q.contactThreshold !== null && (
          <div className="jev-threshold">
            <input
              type="range"
              min={50}
              max={99}
              step={1}
              value={Math.round(q.contactThreshold * 100)}
              aria-label="Sicurezza minima per chi è in rubrica"
              onChange={(e) => set({ contactThreshold: Number(e.target.value) / 100 })}
            />
            <span className="jev-threshold-value">{pct(q.contactThreshold)}</span>
          </div>
        )}
        <div className="rule-check">
          <label>
            <input type="checkbox" checked={q.hold} onChange={(e) => set({ hold: e.target.checked })} />
            Se Jev non è sicuro, la mail resta in Posta in arrivo
          </label>
          <Help>
            Vale anche se un'altra domanda è sicura e la sposterebbe: la mail resta in Posta in arrivo, da leggere,
            così lì trovi solo le incerte. Contrassegno e da fare delle risposte sicure valgono comunque.
          </Help>
        </div>
      </div>

      {trialError && <div className="form-error">{trialError}</div>}
      {askDelete && (
        <div className="compose-warning rule-apply">
          <span className="grow">Eliminare la domanda «{q.name}»?</span>
          <button className="btn btn-small btn-danger" onClick={onDelete}>
            <Trash />
            Elimina
          </button>
          <button className="btn btn-small" onClick={() => setAskDelete(false)}>
            Annulla
          </button>
        </div>
      )}

      <div className="rule-edit-foot">
        <select className="input jev-trial-size" value={size} aria-label="Su quanti messaggi" onChange={(e) => setSize(Number(e.target.value))}>
          {TRIAL_SIZES.map((n) => (
            <option key={n} value={n}>
              {n} mail
            </option>
          ))}
        </select>
        <button className="btn btn-small" disabled={trying} onClick={() => onTry(size)}>
          {trying ? <LoaderCircle className="spin" /> : <Play />}
          Prova
        </button>
        <Help>
          Jev risponde a tutte le domande accese (e a questa), anche prima di salvare, sulle ultime mail di Posta in
          arrivo che non ha ancora visto: quelle già chieste, anche le incerte rimaste lì, si saltano. Niente si
          sposta e nessun da fare nasce: i risultati vanno in «Risultati», da dove si applicano. Costa come la
          posta vera, circa 0,00006 $ a messaggio.
        </Help>
        <span className="grow" />
        <button className="btn btn-small btn-danger" onClick={() => setAskDelete(true)}>
          <Trash />
          Elimina domanda
        </button>
      </div>
    </div>
  );
}

/** Cartella, letto, contrassegna, da fare: la reazione a una risposta. */
function ReactionFields({
  r,
  folders,
  label,
  onChange,
  onCreateFolder,
}: {
  r: JevReaction;
  folders: Folder[];
  label: string;
  onChange: (r: JevReaction) => void;
  onCreateFolder: (name: string) => Promise<string>;
}) {
  const pick = { moveTo: r.moveTo, markRead: r.markRead, flag: r.flag, todo: r.todo };
  return (
    <div className="jev-reaction-fields">
      <FolderPick value={r.moveTo} folders={folders} label={label} onCreateFolder={onCreateFolder} onChange={(moveTo) => onChange({ ...pick, moveTo })} />
      <label className="rule-check">
        <input type="checkbox" checked={r.markRead} onChange={(e) => onChange({ ...pick, markRead: e.target.checked })} />
        Segna come letto
      </label>
      <label className="rule-check">
        <input type="checkbox" checked={r.flag} onChange={(e) => onChange({ ...pick, flag: e.target.checked })} />
        Contrassegna
      </label>
      <label className="rule-check">
        <input type="checkbox" checked={r.todo} onChange={(e) => onChange({ ...pick, todo: e.target.checked })} />
        Aggiungi ai da fare
      </label>
    </div>
  );
}

/** Scelta della cartella, con la cartella nuova creata sul server. */
function FolderPick({
  value,
  folders,
  label,
  onChange,
  onCreateFolder,
}: {
  value: string | null;
  folders: Folder[];
  label: string;
  onChange: (name: string | null) => void;
  onCreateFolder: (name: string) => Promise<string>;
}) {
  const [creating, setCreating] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const missing = value !== null && !folders.some((f) => f.name === value);

  const create = async () => {
    if (!creating?.trim()) return;
    setBusy(true);
    setError("");
    try {
      onChange(await onCreateFolder(creating.trim()));
      setCreating(null);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="jev-folder-pick">
      <select
        className="input jev-folder"
        aria-label={label}
        value={creating !== null ? NEW_FOLDER : (value ?? "")}
        onChange={(e) => {
          if (e.target.value === NEW_FOLDER) {
            setCreating("");
            setError("");
          } else {
            setCreating(null);
            onChange(e.target.value || null);
          }
        }}
      >
        <option value="">Resta dov'è</option>
        {targetFolders(folders).map((f) => (
          <option key={f.name} value={f.name}>
            {"  ".repeat(f.depth)}
            {f.display}
          </option>
        ))}
        {missing && <option value={value!}>{value} (non c'è più sul server)</option>}
        <option value={NEW_FOLDER}>Nuova cartella…</option>
      </select>
      {creating !== null && (
        <div className="rule-new-folder jev-new-folder">
          <FolderPlus />
          <input
            className="input"
            autoFocus
            value={creating}
            placeholder="Nome della cartella nuova"
            onChange={(e) => setCreating(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void create();
              if (e.key === "Escape") {
                e.stopPropagation();
                setCreating(null);
              }
            }}
          />
          <button className="btn btn-small btn-primary" disabled={!creating.trim() || busy} onClick={() => void create()}>
            {busy ? <LoaderCircle className="spin" /> : <Check />}
            Crea
          </button>
          <button className="btn btn-small" onClick={() => setCreating(null)}>
            Annulla
          </button>
        </div>
      )}
      {error && <div className="form-error">{error}</div>}
    </div>
  );
}

// ---- risultati ----

function ResultRow({ entry: e, active, onSelect }: { entry: JevLogEntry; active: boolean; onSelect: () => void }) {
  return (
    <button className={`jev-result ${active ? "selected" : ""}`} onClick={onSelect}>
      <span className="log-head">
        <span className="log-from">{e.fromName || e.fromAddr || "Senza mittente"}</span>
        <span className="log-time">{when(e.at)}</span>
      </span>
      <span className="log-subject">{e.subject || "(senza oggetto)"}</span>
      <span className="jev-chips">
        {e.status !== "live" && <span className={`jev-tag ${e.status}`}>{e.status === "trial" ? "Prova" : "Applicata"}</span>}
        {(e.outcomes ?? []).map((o) => (
          <span key={o.questionId} className={`jev-chip ${o.error ? "err" : o.sure ? "sure" : "unsure"}`} title={o.question}>
            {o.answer ?? "Nessuna risposta"}
            {o.confidence != null && ` ${pct(o.confidence)}`}
          </span>
        ))}
        {e.errors.length > 0 && (
          <span className="jev-chip err" title={e.errors.join("\n")}>
            <TriangleAlert />
          </span>
        )}
      </span>
    </button>
  );
}

/** «Resta in Posta in arrivo: Jev non è sicuro di «Spam e pubblicità»». */
const heldText = (held: string[]) =>
  `Resta in Posta in arrivo: Jev non è sicuro di ${held.map((n) => `«${n}»`).join(" e ")}`;

/** «Resta in Posta in arrivo: per Jev è «Pubblicità», ma la manda un collega». */
const colleagueText = (answer: string) => `Resta in Posta in arrivo: per Jev è «${answer}», ma la manda un collega`;

/** Le azioni di una prova, in parole: «Sposta in «Fatture»», «Segna come letto». */
function plannedLines(a: Partial<JevActions> | null, folders: Folder[]): string[] {
  if (!a) return [];
  const lines: string[] = [];
  if (a.markRead) lines.push("Segna come letto");
  if (a.flag) lines.push("Contrassegna");
  if (a.moveTo) lines.push(`Sposta in «${folders.find((f) => f.name === a.moveTo)?.display ?? a.moveTo}»`);
  if (a.todo) {
    const title = a.todoTitle ? `, titolo «${a.todoTitle}: …»` : "";
    const due = a.dueDays != null ? `, scadenza ${dueLabel(a.dueDays)}` : "";
    lines.push(`Aggiungi ai da fare${title}${due}`);
  }
  return lines;
}

function ResultDetail({ entry, folders, onApply }: { entry: JevLogEntry; folders: Folder[]; onApply: () => Promise<void> }) {
  const [applying, setApplying] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    setApplying(false);
    setError("");
  }, [entry.id]);

  const outcomes = entry.outcomes ?? [];
  const planned = plannedLines(entry.actions, folders);
  const held = entry.actions?.held ?? [];
  const colleague = entry.actions?.colleague ?? null;
  const stays = held.length > 0 || colleague !== null;
  const from = entry.fromName ? `${entry.fromName} <${entry.fromAddr}>` : entry.fromAddr;

  return (
    <div className="jev-result-detail">
      <div className="jev-result-top">
        <h3>{entry.subject || "(senza oggetto)"}</h3>
        <div className="jev-result-meta">
          {from} · {when(entry.at)}
          {entry.status !== "live" && <span className={`jev-tag ${entry.status}`}>{entry.status === "trial" ? "Prova" : "Applicata"}</span>}
        </div>
      </div>

      {outcomes.map((o) => (
        <OutcomeCard key={o.questionId} o={o} />
      ))}

      <div className="rule-section">
        <div className="rule-section-head">{entry.status === "trial" ? "Applicando la prova" : "Che cosa è successo"}</div>
        {colleague !== null && <div className="jev-nothing">{colleagueText(colleague)}.</div>}
        {held.length > 0 && <div className="jev-nothing">{heldText(held)}.</div>}
        {stays && planned.length === 0 && entry.done.length === 0 ? null : entry.status === "trial" ? (
          planned.length > 0 ? (
            <ul className="log-done jev-planned">
              {planned.map((l) => (
                <li key={l}>
                  <Play />
                  {l}
                </li>
              ))}
            </ul>
          ) : (
            <div className="jev-nothing">Niente: il messaggio resta dov'è.</div>
          )
        ) : entry.done.length === 0 && entry.errors.length === 0 ? (
          <div className="jev-nothing">Niente: il messaggio è rimasto dov'era.</div>
        ) : null}
        {(entry.done.length > 0 || entry.errors.length > 0) && (
          <ul className="log-done">
            {entry.done.map((d, i) => (
              <li key={`d${i}`}>
                <Check />
                {d}
              </li>
            ))}
            {entry.errors.map((d, i) => (
              <li key={`e${i}`} className="err">
                <TriangleAlert />
                {d}
              </li>
            ))}
          </ul>
        )}
        {entry.status === "trial" && hasActions(entry.actions) && (
          <button
            className="btn btn-primary jev-apply"
            disabled={applying}
            onClick={() => {
              setApplying(true);
              setError("");
              onApply()
                .catch((e) => setError(errorText(e)))
                .finally(() => setApplying(false));
            }}
          >
            {applying ? <LoaderCircle className="spin" /> : <Play />}
            Applica
          </button>
        )}
        {error && <div className="form-error">{error}</div>}
      </div>

      {(entry.model || entry.tokens > 0) && (
        <div className="jev-meta">
          {[entry.model, entry.tokens > 0 ? `${entry.tokens.toLocaleString("it-IT")} token ≈ ${cost(entry.tokens)}` : ""]
            .filter(Boolean)
            .join(" · ")}
        </div>
      )}
    </div>
  );
}

function OutcomeCard({ o }: { o: JevOutcome }) {
  const probs = o.probabilities ?? [];
  return (
    <div className="jev-outcome">
      <div className="jev-outcome-head">
        <span className="jev-outcome-q">{o.question}</span>
        <span className={`jev-chip ${o.error ? "err" : o.sure ? "sure" : "unsure"}`}>
          {o.answer ?? "Nessuna risposta"}
          {o.confidence != null && ` · ${pct(o.confidence)}`}
          {!o.error && !o.sure && " · incerto"}
        </span>
      </div>
      {o.error ? (
        <div className="jev-outcome-err">{o.error}</div>
      ) : (
        <div className="jev-meter" title={`Sicurezza ${pct(o.confidence)}, soglia ${pct(o.threshold)}`}>
          <span className={o.sure ? "sure" : "unsure"} style={{ width: `${Math.round((o.confidence ?? 0) * 100)}%` }} />
          <i style={{ left: `${Math.round(o.threshold * 100)}%` }} />
        </div>
      )}
      {probs.length > 1 && (
        <ul className="jev-probs">
          {probs.slice(0, 6).map((p) => (
            <li key={p.answer}>
              <span className="jev-prob-name">{p.answer}</span>
              <span className="jev-prob-bar">
                <span style={{ width: `${Math.round(p.p * 100)}%` }} />
              </span>
              <span className="jev-prob-val">{pct(p.p)}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

// ---- chiave ----

function KeyPane({
  status,
  onStatus,
  onToast,
}: {
  status: JevKeyStatus | null;
  onStatus: (s: JevKeyStatus) => void;
  onToast: (text: string, kind?: "info" | "error") => void;
}) {
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState<"save" | "test" | "delete" | null>(null);
  const [error, setError] = useState("");
  const [test, setTest] = useState<JevKeyTest | null>(null);
  const [askDelete, setAskDelete] = useState(false);

  const runTest = async () => {
    setBusy("test");
    setError("");
    setTest(null);
    try {
      setTest(await api.jevKeyTest());
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const save = async () => {
    if (!value.trim()) return;
    setBusy("save");
    setError("");
    setTest(null);
    try {
      onStatus(await api.jevKeySave(value));
      setValue("");
    } catch (e) {
      setError(errorText(e));
      setBusy(null);
      return;
    }
    await runTest();
  };

  const remove = async () => {
    setBusy("delete");
    setError("");
    setTest(null);
    try {
      onStatus(await api.jevKeyDelete());
      onToast("Chiave di TypeSafe tolta");
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
      setAskDelete(false);
    }
  };

  return (
    <div className="jev-key">
      <div className="jev-key-head">
        <KeyRound />
        <h3>Chiave TypeSafe</h3>
        <Help>
          La chiave si crea su console.typesafe.ai, alla voce API Keys, e resta nella Gestione credenziali di
          Windows. Si paga a consumo: 0,042 $ per milione di token mandati, le risposte sono gratis. Una mail costa
          circa 0,00006 $, mille mail circa 6 centesimi. A TypeSafe vanno mittente, destinatari, oggetto e testo
          delle mail che Jev guarda.
        </Help>
      </div>
      {status &&
        (status.saved ? (
          <div className="jev-key-state on">
            <CircleCheck />
            Salvata · termina con {status.hint}
            {status.fromInstalled && " · presa dal Postamon installato"}
          </div>
        ) : (
          <div className="jev-key-state">Nessuna chiave salvata</div>
        ))}
      <div className="jev-key-form">
        <input
          className="input"
          type="password"
          autoComplete="off"
          spellCheck={false}
          aria-label="Chiave TypeSafe"
          placeholder={status?.saved ? "Incolla una chiave nuova per cambiarla" : "Incolla qui la chiave"}
          value={value}
          onChange={(e) => setValue(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") void save();
          }}
        />
        <button className="btn btn-primary" disabled={!value.trim() || busy !== null} onClick={() => void save()}>
          {busy === "save" ? <LoaderCircle className="spin" /> : <Check />}
          Salva
        </button>
      </div>
      <div className="jev-key-actions">
        <button className="btn" disabled={!status?.saved || busy !== null} onClick={() => void runTest()}>
          {busy === "test" ? <LoaderCircle className="spin" /> : <Zap />}
          Prova la chiave
        </button>
        <button className="btn" onClick={() => void openUrl(CONSOLE_URL)}>
          <ExternalLink />
          Apri console.typesafe.ai
        </button>
        {status?.saved &&
          !status.fromInstalled &&
          (askDelete ? (
            <button className="btn btn-danger" disabled={busy !== null} onClick={() => void remove()}>
              {busy === "delete" ? <LoaderCircle className="spin" /> : <Trash />}
              Conferma: togli la chiave
            </button>
          ) : (
            <button className="btn btn-danger" onClick={() => setAskDelete(true)}>
              <Trash />
              Togli la chiave
            </button>
          ))}
      </div>
      {test && (
        <div className="jev-key-ok">
          <CircleCheck />
          <span>
            Funziona: «{test.answer}» in {(test.millis / 1000).toLocaleString("it-IT", { maximumFractionDigits: 1 })} s · {test.model} ·{" "}
            {test.tokens} token
          </span>
        </div>
      )}
      {error && <div className="form-error">{error}</div>}
    </div>
  );
}
