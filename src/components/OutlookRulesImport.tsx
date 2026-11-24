import { useEffect, useMemo, useState } from "react";
import { Check, Import, LoaderCircle, RotateCw, TriangleAlert, X } from "lucide-react";
import { api, errorText, type Folder, type MailRule, type OutlookRule, type OutlookRuleStore } from "../api";
import { thenSummary, whenSummary } from "../rules";

interface Props {
  accountId: string;
  /** Indirizzo della casella: le regole della stessa casella di Outlook si propongono per prime. */
  email: string;
  folders: Folder[];
  /** Regole già in Postamon: quelle con lo stesso nome partono senza spunta. */
  existing: MailRule[];
  onImport: (picked: OutlookRule[]) => Promise<void>;
  onClose: () => void;
}

type State = { phase: "loading" } | { phase: "error"; message: string } | { phase: "ready"; stores: OutlookRuleStore[] };

/** Regole di Outlook su questo PC, da scegliere e portare in Postamon. */
export function OutlookRulesImport({ accountId, email, folders, existing, onImport, onClose }: Props) {
  const [state, setState] = useState<State>({ phase: "loading" });
  const [store, setStore] = useState(0);
  const [chosen, setChosen] = useState<Set<number>>(new Set());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const present = useMemo(() => new Set(existing.map((r) => r.name.trim().toLowerCase())), [existing]);
  const isPresent = (r: OutlookRule) => present.has(r.rule.name.trim().toLowerCase());

  const pick = (stores: OutlookRuleStore[], i: number) => {
    setStore(i);
    const rules = stores[i]?.rules ?? [];
    setChosen(new Set(rules.flatMap((r, k) => (!r.blocked && !isPresent(r) ? [k] : []))));
  };

  const load = async () => {
    setState({ phase: "loading" });
    try {
      const { stores } = await api.outlookRules(accountId);
      setState({ phase: "ready", stores });
      const own = stores.findIndex((s) => s.store.toLowerCase() === email.toLowerCase());
      pick(stores, Math.max(0, own));
    } catch (e) {
      setState({ phase: "error", message: errorText(e) });
    }
  };

  useEffect(() => {
    void load();
    // Una lettura sola all'apertura; "Riprova" la ripete.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const stores = state.phase === "ready" ? state.stores : [];
  const rules = stores[store]?.rules ?? [];
  const picked = rules.filter((_, k) => chosen.has(k));

  const submit = async () => {
    setBusy(true);
    setError("");
    try {
      await onImport(picked);
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  return (
    <div className="outlook-rules">
      <div className="outlook-rules-head">
        <h4>Regole di Outlook su questo PC</h4>
        {stores.length > 1 && (
          <select className="input" value={store} aria-label="Casella di Outlook" onChange={(e) => pick(stores, Number(e.target.value))}>
            {stores.map((s, i) => (
              <option key={s.store} value={i}>
                {s.store}
              </option>
            ))}
          </select>
        )}
      </div>

      {state.phase === "loading" && (
        <div className="outlook-import-state">
          <LoaderCircle className="spin" />
          <div>Leggo le regole di Outlook…</div>
        </div>
      )}
      {state.phase === "error" && (
        <div className="outlook-import-state">
          <TriangleAlert className="warn" />
          <div>{state.message}</div>
          <button className="btn btn-small" onClick={() => void load()}>
            <RotateCw />
            Riprova
          </button>
        </div>
      )}
      {state.phase === "ready" && stores.length === 0 && (
        <div className="outlook-import-state">
          <div>In Outlook non ci sono regole.</div>
        </div>
      )}

      {rules.length > 0 && (
        <>
          <div className="compose-warning">
            <TriangleAlert />
            <span>
              Se usi ancora Outlook su un PC, lì le sue regole continuano a funzionare: spegni in Outlook quelle che
              importi, o gli inoltri partono due volte.
            </span>
          </div>
          <div className="outlook-rules-list">
            {rules.map((r, k) => {
              const then = thenSummary(r.rule, folders);
              const target = r.missingFolder ? `in «${r.missingFolder}»` : "";
              return (
                <label key={k} className={`orule ${r.blocked ? "blocked" : ""}`}>
                  <input
                    type="checkbox"
                    disabled={!!r.blocked}
                    checked={chosen.has(k)}
                    onChange={(e) =>
                      setChosen((prev) => {
                        const next = new Set(prev);
                        if (e.target.checked) next.add(k);
                        else next.delete(k);
                        return next;
                      })
                    }
                  />
                  <span className="orule-text">
                    <span className="orule-name">
                      {r.rule.name}
                      {!r.rule.enabled && <span className="outlook-tag">Spenta in Outlook</span>}
                      {isPresent(r) && <span className="outlook-tag">Già fra le regole</span>}
                    </span>
                    <span className="orule-sub">
                      {whenSummary(r.rule)} → {[target, then].filter(Boolean).join(" · ")}
                    </span>
                    {r.blocked ? (
                      <span className="orule-blocked">Non si può importare: {r.blocked}</span>
                    ) : (
                      <>
                        {r.missingFolder && (
                          <span className="orule-note">La cartella «{r.missingFolder}» non c'è sul server: si crea importando</span>
                        )}
                        {r.notes.map((n) => (
                          <span key={n} className="orule-note">
                            {n}
                          </span>
                        ))}
                      </>
                    )}
                  </span>
                </label>
              );
            })}
          </div>
        </>
      )}

      {error && <div className="form-error">{error}</div>}
      <div className="card-actions">
        {rules.length > 0 && (
          <button className="btn btn-primary" disabled={picked.length === 0 || busy} onClick={() => void submit()}>
            {busy ? <LoaderCircle className="spin" /> : <Import />}
            {picked.length === 0 ? "Importa" : picked.length === 1 ? "Importa 1 regola" : `Importa ${picked.length} regole`}
          </button>
        )}
        <button className="btn" onClick={onClose} disabled={busy}>
          {rules.length > 0 ? <X /> : <Check />}
          Chiudi
        </button>
      </div>
    </div>
  );
}
