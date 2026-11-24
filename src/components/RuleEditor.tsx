import { useEffect, useState } from "react";
import { ArrowDown, ArrowUp, Check, FolderPlus, LoaderCircle, Play, Plus, Trash, X } from "lucide-react";
import { errorText, type ExistingResult, type Folder, type MailRule, type RuleCondition, type RuleField } from "../api";
import { FIELDS, hasValues, newId, opsFor, placeholderFor, splitValues } from "../rules";
import { Help } from "./Help";

interface Props {
  rule: MailRule;
  folders: Folder[];
  /** La regola è salvata così com'è: si può applicare ai messaggi già arrivati. */
  saved: boolean;
  canUp: boolean;
  canDown: boolean;
  onChange: (rule: MailRule) => void;
  onMove: (delta: -1 | 1) => void;
  onDelete: () => void;
  /** Crea la cartella sul server e restituisce il suo nome lì. */
  onCreateFolder: (name: string) => Promise<string>;
  onApplyExisting: (dryRun: boolean) => Promise<ExistingResult>;
}

// Voci della scelta della cartella che non sono cartelle.
const TRASH = "\u0000cestino";
const NEW_FOLDER = "\u0000nuova";

type Mode = "all" | "any" | "every";

/** Parole separate da virgole: il testo resta com'è scritto, alla regola arrivano le parole. */
function ValuesInput({ values, placeholder, onChange }: { values: string[]; placeholder: string; onChange: (v: string[]) => void }) {
  const [text, setText] = useState(values.join(", "));
  return (
    <input
      className="input"
      value={text}
      placeholder={placeholder}
      aria-label="Parole da cercare"
      onChange={(e) => {
        setText(e.target.value);
        onChange(splitValues(e.target.value));
      }}
    />
  );
}

type Applying =
  | { phase: "checking" }
  | { phase: "confirm"; matched: number }
  | { phase: "running" }
  | { phase: "error"; message: string };

/** Condizioni e azioni di una regola. */
export function RuleEditor({ rule, folders, saved, canUp, canDown, onChange, onMove, onDelete, onCreateFolder, onApplyExisting }: Props) {
  // Chiavi stabili delle righe, perché ogni campo di parole tiene il suo testo.
  const [keys, setKeys] = useState<string[]>(() => rule.conditions.map(() => newId()));
  const [creating, setCreating] = useState<string | null>(null);
  const [folderBusy, setFolderBusy] = useState(false);
  const [folderError, setFolderError] = useState("");
  const [applying, setApplying] = useState<Applying | null>(null);
  const [askDelete, setAskDelete] = useState(false);

  useEffect(() => {
    setKeys(rule.conditions.map(() => newId()));
    setCreating(null);
    setFolderError("");
    setApplying(null);
    setAskDelete(false);
    // Solo quando si apre un'altra regola.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rule.id]);

  const rowKeys = keys.length === rule.conditions.length ? keys : rule.conditions.map((_, i) => `${rule.id}-${i}`);
  const mode: Mode = rule.conditions.length === 0 ? "every" : rule.matchAll ? "all" : "any";
  const a = rule.actions;
  const set = (patch: Partial<MailRule>) => onChange({ ...rule, ...patch });
  const act = (patch: Partial<MailRule["actions"]>) => onChange({ ...rule, actions: { ...a, ...patch } });

  const setConditions = (conditions: RuleCondition[], nextKeys: string[]) => {
    setKeys(nextKeys);
    set({ conditions });
  };

  const setMode = (m: Mode) => {
    if (m === "every") setConditions([], []);
    else if (rule.conditions.length === 0) {
      onChange({ ...rule, matchAll: m === "all", conditions: [{ field: "from", op: "contains", values: [] }] });
      setKeys([newId()]);
    } else set({ matchAll: m === "all" });
  };

  const changeCondition = (i: number, c: RuleCondition) =>
    setConditions(
      rule.conditions.map((x, k) => (k === i ? c : x)),
      rowKeys,
    );

  const changeField = (i: number, field: RuleField) => {
    const c = rule.conditions[i];
    const op = opsFor(field).some((o) => o.value === c.op) ? c.op : "contains";
    changeCondition(i, { field, op, values: hasValues(field) ? c.values : [] });
    // Il campo delle parole riparte vuoto se prima non c'era.
    if (!hasValues(c.field)) setKeys(rowKeys.map((k, n) => (n === i ? newId() : k)));
  };

  const targets = folders.filter((f) => f.selectable && f.role !== "inbox" && f.role !== "trash" && f.role !== "drafts" && f.role !== "sent");
  const missing = a.moveTo !== null && !folders.some((f) => f.name === a.moveTo);
  const dest = a.delete ? TRASH : (a.moveTo ?? "");

  const pickDest = (value: string) => {
    if (value === NEW_FOLDER) {
      setCreating("");
      setFolderError("");
    } else if (value === TRASH) act({ delete: true, moveTo: null });
    else act({ delete: false, moveTo: value || null });
  };

  const createFolder = async () => {
    if (!creating?.trim()) return;
    setFolderBusy(true);
    setFolderError("");
    try {
      const name = await onCreateFolder(creating.trim());
      act({ delete: false, moveTo: name });
      setCreating(null);
    } catch (e) {
      setFolderError(errorText(e));
    } finally {
      setFolderBusy(false);
    }
  };

  const canApply = a.delete || a.moveTo !== null || a.markRead || a.flag;
  const check = async () => {
    setApplying({ phase: "checking" });
    try {
      const { matched } = await onApplyExisting(true);
      setApplying({ phase: "confirm", matched });
    } catch (e) {
      setApplying({ phase: "error", message: errorText(e) });
    }
  };
  const apply = async () => {
    setApplying({ phase: "running" });
    try {
      await onApplyExisting(false);
      setApplying(null);
    } catch (e) {
      setApplying({ phase: "error", message: errorText(e) });
    }
  };

  return (
    <div className="rule-edit">
      <div className="rule-edit-head">
        <input
          className="input rule-name"
          value={rule.name}
          aria-label="Nome della regola"
          placeholder="Nome della regola"
          onChange={(e) => set({ name: e.target.value })}
        />
        <label className="rule-switch">
          <input type="checkbox" checked={rule.enabled} onChange={(e) => set({ enabled: e.target.checked })} />
          Accesa
        </label>
        <button className="btn btn-ghost icon-btn" disabled={!canUp} onClick={() => onMove(-1)} title="Più in alto: si applica prima">
          <ArrowUp />
        </button>
        <button className="btn btn-ghost icon-btn" disabled={!canDown} onClick={() => onMove(1)} title="Più in basso: si applica dopo">
          <ArrowDown />
        </button>
      </div>

      <div className="rule-section">
        <div className="rule-section-head">Quando arriva un messaggio</div>
        <select className="input rule-mode" value={mode} onChange={(e) => setMode(e.target.value as Mode)}>
          <option value="all">se valgono tutte queste condizioni</option>
          <option value="any">se ne vale almeno una</option>
          <option value="every">sempre, per ogni messaggio</option>
        </select>
        {rule.conditions.map((c, i) => (
          <div className="rule-cond" key={rowKeys[i]}>
            <select className="input" value={c.field} aria-label="Che cosa guardare" onChange={(e) => changeField(i, e.target.value as RuleField)}>
              {FIELDS.map((f) => (
                <option key={f.value} value={f.value}>
                  {f.label}
                </option>
              ))}
            </select>
            {hasValues(c.field) ? (
              <>
                <select
                  className="input rule-op"
                  value={c.op}
                  aria-label="Come"
                  onChange={(e) => changeCondition(i, { ...c, op: e.target.value as RuleCondition["op"] })}
                >
                  {opsFor(c.field).map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </select>
                <ValuesInput
                  values={c.values}
                  placeholder={placeholderFor(c.field, c.op)}
                  onChange={(values) => changeCondition(i, { ...c, values })}
                />
              </>
            ) : (
              <span className="rule-cond-fill" />
            )}
            <button
              className="btn btn-ghost icon-btn"
              aria-label="Togli la condizione"
              title="Togli la condizione"
              disabled={rule.conditions.length === 1}
              onClick={() =>
                setConditions(
                  rule.conditions.filter((_, k) => k !== i),
                  rowKeys.filter((_, k) => k !== i),
                )
              }
            >
              <X />
            </button>
          </div>
        ))}
        {mode !== "every" && (
          <button
            className="btn btn-small rule-add"
            onClick={() =>
              setConditions([...rule.conditions, { field: "subject", op: "contains", values: [] }], [...rowKeys, newId()])
            }
          >
            <Plus />
            Aggiungi condizione
          </button>
        )}
      </div>

      <div className="rule-section">
        <div className="rule-section-head">Allora</div>
        <label className="rule-row">
          <span>Cartella</span>
          <select className="input" value={creating !== null ? NEW_FOLDER : dest} onChange={(e) => pickDest(e.target.value)}>
            <option value="">Resta in Posta in arrivo</option>
            {targets.map((f) => (
              <option key={f.name} value={f.name}>
                {" ".repeat(f.depth)}
                {f.display}
              </option>
            ))}
            {missing && <option value={a.moveTo!}>{a.moveTo} (non c'è più sul server)</option>}
            <option value={TRASH}>Cestino</option>
            <option value={NEW_FOLDER}>Nuova cartella…</option>
          </select>
        </label>
        {creating !== null && (
          <div className="rule-new-folder">
            <FolderPlus />
            <input
              className="input"
              autoFocus
              value={creating}
              placeholder="Nome della cartella nuova"
              onChange={(e) => setCreating(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void createFolder();
                if (e.key === "Escape") {
                  e.stopPropagation();
                  setCreating(null);
                }
              }}
            />
            <button className="btn btn-small btn-primary" disabled={!creating.trim() || folderBusy} onClick={() => void createFolder()}>
              {folderBusy ? <LoaderCircle className="spin" /> : <Check />}
              Crea
            </button>
            <button className="btn btn-small" onClick={() => setCreating(null)}>
              Annulla
            </button>
          </div>
        )}
        {folderError && <div className="form-error">{folderError}</div>}
        <label className="rule-row">
          <span>Inoltra a</span>
          <input
            className="input"
            value={a.forwardTo}
            placeholder="nessuno"
            onChange={(e) => act({ forwardTo: e.target.value })}
          />
        </label>
        <label className="rule-check">
          <input type="checkbox" checked={a.markRead} onChange={(e) => act({ markRead: e.target.checked })} />
          Segna come letto
        </label>
        <label className="rule-check">
          <input type="checkbox" checked={a.flag} onChange={(e) => act({ flag: e.target.checked })} />
          Contrassegna
        </label>
        <div className="rule-check">
          <label>
            <input type="checkbox" checked={a.stop} onChange={(e) => act({ stop: e.target.checked })} />
            Non applicare le regole che seguono
          </label>
          <Help>
            Le regole si guardano dall'alto in basso e ne possono valere più di una per lo stesso messaggio. Con
            questa spunta, quando vale questa regola le successive non si guardano più.
          </Help>
        </div>
      </div>

      {applying?.phase === "confirm" && (
        <div className="compose-warning rule-apply">
          {applying.matched === 0 ? (
            <>
              <span className="grow">Nessun messaggio già in Posta in arrivo corrisponde.</span>
              <button className="btn btn-small" onClick={() => setApplying(null)}>
                Chiudi
              </button>
            </>
          ) : (
            <>
              <span className="grow">
                {applying.matched === 1
                  ? "In Posta in arrivo c'è 1 messaggio che corrisponde."
                  : `In Posta in arrivo ci sono ${applying.matched} messaggi che corrispondono.`}
              </span>
              <button className="btn btn-small btn-primary" onClick={() => void apply()}>
                <Play />
                {applying.matched === 1 ? "Applica" : `Applica a ${applying.matched}`}
              </button>
              <button className="btn btn-small" onClick={() => setApplying(null)}>
                Annulla
              </button>
            </>
          )}
        </div>
      )}
      {applying?.phase === "error" && <div className="form-error">{applying.message}</div>}
      {askDelete && (
        <div className="compose-warning rule-apply">
          <span className="grow">Eliminare la regola «{rule.name}»?</span>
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
        <button
          className="btn btn-small"
          disabled={!saved || !canApply || (applying !== null && applying.phase !== "error")}
          title={!saved ? "Salva prima le modifiche" : !canApply ? "Gli inoltri valgono solo per la posta che arriva" : undefined}
          onClick={() => void check()}
        >
          {applying?.phase === "checking" || applying?.phase === "running" ? <LoaderCircle className="spin" /> : <Play />}
          Applica ai messaggi già arrivati
        </button>
        <Help>
          Le regole valgono per la posta che arriva. Da qui la regola si applica anche ai messaggi che sono già in
          Posta in arrivo: si spostano, si segnano o vanno nel cestino, ma non si inoltrano.
        </Help>
        <span className="grow" />
        <button className="btn btn-small btn-danger" onClick={() => setAskDelete(true)}>
          <Trash />
          Elimina regola
        </button>
      </div>
    </div>
  );
}
