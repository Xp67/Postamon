import { useEffect, useState } from "react";
import { CalendarRange, Clock, Plus, Power, Trash, X } from "lucide-react";
import type { AutoReply, ReplyWhen, TimeSpan } from "../api";
import {
  PRESET_NAMES,
  dayLabel,
  dayName,
  defaultWhen,
  describeWeek,
  parseLocal,
  presetText,
  type Preset,
} from "../rules";
import { Help } from "./Help";

interface Props {
  reply: AutoReply;
  /** Firma delle risposte della casella, se ce n'è una. */
  signatureName: string | null;
  onChange: (reply: AutoReply) => void;
  onDelete: () => void;
}

const KINDS: { kind: Preset; label: string; icon: typeof Clock }[] = [
  { kind: "period", label: "In un periodo", icon: CalendarRange },
  { kind: "outsideHours", label: "Fuori orario", icon: Clock },
  { kind: "always", label: "Finché è accesa", icon: Power },
];

/** Orario di lavoro della settimana: per ogni giorno una o due fasce, o chiuso. */
function WeekEditor({ week, onChange }: { week: TimeSpan[][]; onChange: (week: TimeSpan[][]) => void }) {
  const setDay = (i: number, spans: TimeSpan[]) => onChange(week.map((d, k) => (k === i ? spans : d)));
  return (
    <div className="week">
      {week.map((spans, i) => (
        <div className="week-row" key={i}>
          <label className="week-day">
            <input
              type="checkbox"
              checked={spans.length > 0}
              onChange={(e) => setDay(i, e.target.checked ? [{ from: "09:00", to: "18:00" }] : [])}
            />
            {dayName(i)}
          </label>
          {spans.length === 0 && <span className="week-closed">chiuso tutto il giorno</span>}
          {spans.map((s, k) => (
            <span className="week-span" key={k}>
              {k > 0 && <span className="week-and">e</span>}
              <input
                type="time"
                className="input"
                value={s.from}
                aria-label={`${dayName(i)}, dalle`}
                onChange={(e) => setDay(i, spans.map((x, n) => (n === k ? { ...x, from: e.target.value } : x)))}
              />
              –
              <input
                type="time"
                className="input"
                value={s.to}
                aria-label={`${dayName(i)}, alle`}
                onChange={(e) => setDay(i, spans.map((x, n) => (n === k ? { ...x, to: e.target.value } : x)))}
              />
              {k > 0 && (
                <button
                  className="btn btn-ghost icon-btn"
                  aria-label="Togli la seconda fascia"
                  onClick={() => setDay(i, spans.filter((_, n) => n !== k))}
                >
                  <X />
                </button>
              )}
            </span>
          ))}
          {spans.length === 1 && (
            <button
              className="btn btn-ghost btn-small week-add"
              onClick={() =>
                setDay(i, [
                  { ...spans[0], to: spans[0].to > "13:00" ? "12:30" : spans[0].to },
                  { from: "14:30", to: "19:00" },
                ])
              }
            >
              <Plus />
              Pausa pranzo
            </button>
          )}
        </div>
      ))}
      <button
        className="btn btn-small week-copy"
        onClick={() => onChange(week.map((d, i) => (i >= 1 && i <= 4 ? week[0].map((s) => ({ ...s })) : d)))}
      >
        Da martedì a venerdì come lunedì
      </button>
    </div>
  );
}

/** Situazione, testo e opzioni di una risposta automatica. */
export function ReplyEditor({ reply, signatureName, onChange, onDelete }: Props) {
  const [askDelete, setAskDelete] = useState(false);
  useEffect(() => setAskDelete(false), [reply.id]);

  const set = (patch: Partial<AutoReply>) => onChange({ ...reply, ...patch });

  // Il testo del modello segue date e orari finché non lo si cambia a mano;
  // anche dopo, la data o gli orari scritti nel testo si aggiornano da soli.
  const setWhen = (when: ReplyWhen) => {
    let text = reply.text;
    const was = reply.when;
    if (text === presetText(was)) {
      text = presetText(when);
    } else if (was.kind === "period" && when.kind === "period") {
      const [a, b] = [parseLocal(was.to), parseLocal(when.to)];
      if (a && b && text.includes(dayLabel(a))) text = text.replace(dayLabel(a), dayLabel(b));
    } else if (was.kind === "outsideHours" && when.kind === "outsideHours") {
      const [a, b] = [describeWeek(was.week), describeWeek(when.week)];
      if (a && text.includes(a)) text = text.replace(a, b);
    }
    const name = Object.values(PRESET_NAMES).includes(reply.name) && was.kind !== when.kind ? PRESET_NAMES[when.kind] : reply.name;
    set({ when, text, name });
  };

  const w = reply.when;
  return (
    <div className="rule-edit">
      <div className="rule-edit-head">
        <input
          className="input rule-name"
          value={reply.name}
          aria-label="Nome della risposta"
          placeholder="Nome della risposta"
          onChange={(e) => set({ name: e.target.value })}
        />
        <label className="rule-switch">
          <input type="checkbox" checked={reply.enabled} onChange={(e) => set({ enabled: e.target.checked })} />
          Accesa
        </label>
      </div>

      <div className="rule-section">
        <div className="rule-section-head">
          Quando risponde
          <Help align="left">
            La risposta parte se la situazione vale sia quando il messaggio arriva sia quando Postamon lo tratta: un
            messaggio arrivato durante le ferie e trattato al rientro non riceve «siamo in ferie». Se valgono più
            risposte insieme parte quella del periodo, poi quella accesa a mano, poi il fuori orario.
          </Help>
        </div>
        <div className="segmented reply-kind" role="group" aria-label="Situazione">
          {KINDS.map(({ kind, label, icon: Icon }) => (
            <button key={kind} aria-pressed={w.kind === kind} onClick={() => w.kind !== kind && setWhen(defaultWhen(kind))}>
              <Icon />
              {label}
            </button>
          ))}
        </div>
        {w.kind === "period" && (
          <div className="period">
            <label>
              Dal
              <input
                type="datetime-local"
                className="input"
                value={w.from}
                onChange={(e) => setWhen({ ...w, from: e.target.value })}
              />
            </label>
            <label>
              al
              <input type="datetime-local" className="input" value={w.to} onChange={(e) => setWhen({ ...w, to: e.target.value })} />
            </label>
          </div>
        )}
        {w.kind === "outsideHours" && <WeekEditor week={w.week} onChange={(week) => setWhen({ ...w, week })} />}
      </div>

      <div className="rule-section">
        <div className="rule-section-head">
          Testo della risposta
          <Help align="left">
            L'oggetto è «Risposta automatica:» seguito da quello del messaggio arrivato. Non si risponde mai a
            newsletter, avvisi automatici, altre risposte automatiche e indirizzi «noreply».
          </Help>
        </div>
        <textarea className="input reply-text" value={reply.text} rows={8} onChange={(e) => set({ text: e.target.value })} />
        <label className="rule-check">
          <input
            type="checkbox"
            checked={reply.signature && !!signatureName}
            disabled={!signatureName}
            onChange={(e) => set({ signature: e.target.checked })}
          />
          {signatureName ? `Con la firma delle risposte («${signatureName}»)` : "Con la firma (la casella non ha una firma per le risposte)"}
        </label>
        <label className="rule-check">
          <input type="checkbox" checked={reply.onlyContacts} onChange={(e) => set({ onlyContacts: e.target.checked })} />
          Solo a chi è in rubrica
        </label>
        <label className="rule-check reply-days">
          Allo stesso mittente al massimo una risposta ogni
          <input
            type="number"
            className="input"
            min={1}
            max={365}
            value={reply.everyDays}
            onChange={(e) => set({ everyDays: Math.max(1, Math.min(365, Number(e.target.value) || 1)) })}
          />
          {reply.everyDays === 1 ? "giorno" : "giorni"}
        </label>
      </div>

      {askDelete && (
        <div className="compose-warning rule-apply">
          <span className="grow">Eliminare la risposta «{reply.name}»?</span>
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
        <span className="grow" />
        <button className="btn btn-small btn-danger" onClick={() => setAskDelete(true)}>
          <Trash />
          Elimina risposta
        </button>
      </div>
    </div>
  );
}
