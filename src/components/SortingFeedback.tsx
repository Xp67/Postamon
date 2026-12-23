import { useEffect, useRef, useState } from "react";
import { Bot, Folder, ListFilter, LoaderCircle, Sparkles, ThumbsDown, ThumbsUp, X } from "lucide-react";
import { api, errorText, type JevOutcome, type SortingReport } from "../api";
import { Help } from "./Help";

export type SortingVerdict = "good" | "bad";

interface Props {
  accountId: string;
  folder: string;
  uid: number;
  subject: string;
  onSend: (verdict: SortingVerdict, text: string) => void;
  onClose: () => void;
}

function percent(p: number | null): string {
  return p === null ? "" : ` ${Math.round(p * 100)} %`;
}

/** Le risposte di Jev in una riga: «Tipo: Pubblicità 92 %». */
function jevText(outcomes: JevOutcome[] | null): string {
  if (!outcomes || outcomes.length === 0) return "nessuna risposta";
  return outcomes
    .map((o) => {
      if (o.error) return `${o.question}: non ha risposto`;
      const answer = o.answer ?? "—";
      return `${o.question}: ${answer}${percent(o.confidence)}${o.sure ? "" : " (incerto)"}`;
    })
    .join(" · ");
}

/**
 * Finestra «Smistamento» di un messaggio: com'è stato trattato da regole e
 * Jev, e due righe all'assistente per riconoscerlo meglio, in positivo o in
 * negativo. Le modifiche le propone Claude e le conferma l'utente.
 */
export function SortingFeedback({ accountId, folder, uid, subject, onSend, onClose }: Props) {
  const [report, setReport] = useState<SortingReport | null>(null);
  const [error, setError] = useState("");
  const [verdict, setVerdict] = useState<SortingVerdict | null>(null);
  const [text, setText] = useState("");
  const input = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    let live = true;
    api
      .sortingReport(accountId, folder, uid)
      .then((r) => live && setReport(r))
      .catch((e) => live && setError(errorText(e)));
    return () => {
      live = false;
    };
  }, [accountId, folder, uid]);

  const choose = (v: SortingVerdict) => {
    setVerdict(v);
    window.setTimeout(() => input.current?.focus(), 0);
  };

  const send = () => {
    if (verdict) onSend(verdict, text.trim());
  };

  const past = report?.jevPast[0] ?? null;
  const rulesLine = report
    ? report.rules.length > 0
      ? report.rules.join(", ")
      : "nessuna"
    : "";
  const jevLine = !report
    ? ""
    : report.rulesDecide
      ? "non chiesto: hanno deciso le regole"
      : past
        ? jevText(past.outcomes)
        : report.jevQuestions === 0
          ? "nessuna domanda accesa"
          : "non l'ha guardato";

  return (
    <div
      className="overlay"
      onKeyDown={(e) => {
        if (e.key === "Escape") onClose();
      }}
    >
      <div className="dialog small sorting-dialog" role="dialog" aria-label="Smistamento del messaggio">
        <div className="dialog-head">
          <Sparkles className="claude-mark" />
          <h3 className="sorting-title">
            Smistamento
            <Help>
              Dici all'assistente Claude se questo messaggio è stato smistato bene o male, e come deve essere.
              Claude guarda come l'hanno trattato le regole e Jev, propone la modifica più piccola alle regole o alle domande di
            Jev e la prova sul messaggio; prima di salvarla ti chiede di confermare. Non sposta questo messaggio.
            </Help>
          </h3>
          <button className="btn btn-ghost icon-btn" onClick={onClose} aria-label="Chiudi">
            <X />
          </button>
        </div>
        <div className="dialog-body">
          <p className="sorting-subject">{subject || "(senza oggetto)"}</p>
          {error ? (
            <div className="form-error">{error}</div>
          ) : !report ? (
            <div className="sorting-loading">
              <LoaderCircle className="spin" />
              Guardo com'è stato smistato…
            </div>
          ) : (
            <ul className="sorting-facts">
              <li>
                <Folder />
                <span className="sorting-fact-label">Adesso in</span>
                <span>{report.folder}</span>
              </li>
              <li>
                <ListFilter />
                <span className="sorting-fact-label">Regole</span>
                <span>{rulesLine}</span>
              </li>
              <li>
                <Bot />
                <span className="sorting-fact-label">Jev</span>
                <span>{jevLine}</span>
              </li>
            </ul>
          )}
          <div className="segmented sorting-verdict" role="group" aria-label="Com'è stato riconosciuto">
            <button aria-pressed={verdict === "good"} onClick={() => choose("good")}>
              <ThumbsUp />
              Giusto
            </button>
            <button aria-pressed={verdict === "bad"} onClick={() => choose("bad")}>
              <ThumbsDown />
              Sbagliato
            </button>
          </div>
          <textarea
            ref={input}
            className="input sorting-text"
            rows={4}
            value={text}
            disabled={!verdict}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) send();
            }}
            placeholder={
              verdict === "bad"
                ? "Come doveva essere? Per esempio: è una fattura del fornitore, doveva restare in Posta in arrivo"
                : verdict === "good"
                  ? "Che cosa tenere così? Per esempio: tutte le offerte di questo sito vanno in Pubblicità"
                  : "Scegli prima Giusto o Sbagliato"
            }
          />
        </div>
        <div className="addons-foot">
          <span className="spacer" />
          <button className="btn" onClick={onClose}>
            Annulla
          </button>
          <button className="btn btn-primary" onClick={send} disabled={!verdict} title="Ctrl+Invio">
            <Sparkles />
            Manda a Claude
          </button>
        </div>
      </div>
    </div>
  );
}
