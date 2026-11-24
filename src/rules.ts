// Regole e risposte automatiche per l'interfaccia: descrizioni in italiano,
// modelli pronti e "vale adesso?", con le stesse regole di
// src-tauri/src/rules.rs.

import type { AutoReply, Folder, MailRule, MailRules, ReplyWhen, RuleCondition, RuleField, RuleOp, TimeSpan } from "./api";

export function newId(): string {
  return crypto.randomUUID().replace(/-/g, "").slice(0, 16);
}

// ---- condizioni ----

export const FIELDS: { value: RuleField; label: string }[] = [
  { value: "from", label: "Mittente" },
  { value: "to", label: "Destinatari (A o Cc)" },
  { value: "subject", label: "Oggetto" },
  { value: "body", label: "Testo" },
  { value: "subjectOrBody", label: "Oggetto o testo" },
  { value: "hasAttachments", label: "Ha allegati" },
  { value: "inContacts", label: "Mittente in rubrica" },
  { value: "notInContacts", label: "Mittente non in rubrica" },
];

export function hasValues(field: RuleField): boolean {
  return field !== "hasAttachments" && field !== "inContacts" && field !== "notInContacts";
}

const OP_LABELS: Record<RuleOp, string> = { contains: "contiene", notContains: "non contiene", is: "è" };

export function opsFor(field: RuleField): { value: RuleOp; label: string }[] {
  if (!hasValues(field)) return [];
  const ops: RuleOp[] = field === "body" || field === "subjectOrBody" ? ["contains", "notContains"] : ["contains", "notContains", "is"];
  return ops.map((value) => ({ value, label: OP_LABELS[value] }));
}

export function placeholderFor(field: RuleField, op: RuleOp): string {
  if (field === "from" || field === "to") {
    return op === "is" ? "indirizzo o nome completo" : "indirizzo, nome o @dominio.it";
  }
  return "parole o frasi, separate da virgole";
}

/** "Saldo, acconto; fattura" → ["Saldo", "acconto", "fattura"] */
export function splitValues(text: string): string[] {
  return text
    .split(/[,;]/)
    .map((s) => s.trim())
    .filter(Boolean);
}

export function conditionText(c: RuleCondition): string {
  switch (c.field) {
    case "hasAttachments":
      return "Con allegati";
    case "inContacts":
      return "Mittente in rubrica";
    case "notInContacts":
      return "Mittente non in rubrica";
  }
  const label = FIELDS.find((f) => f.value === c.field)?.label.replace(" (A o Cc)", "") ?? c.field;
  const values = c.values.map((v) => `«${v}»`);
  const list =
    values.length <= 1
      ? values.join("")
      : `${values.slice(0, -1).join(", ")} ${c.op === "notContains" ? "né" : "o"} ${values[values.length - 1]}`;
  return `${label} ${OP_LABELS[c.op]} ${list}`;
}

export function whenSummary(rule: MailRule): string {
  if (rule.conditions.length === 0) return "Ogni messaggio";
  const first = conditionText(rule.conditions[0]);
  const more = rule.conditions.length - 1;
  if (more === 0) return first;
  return `${first} ${rule.matchAll ? "e" : "o"} ${more === 1 ? "un'altra condizione" : `altre ${more}`}`;
}

export function folderLabel(folders: Folder[], name: string): string {
  return folders.find((f) => f.name === name)?.display ?? name;
}

export function thenSummary(rule: MailRule, folders: Folder[]): string {
  const a = rule.actions;
  const parts: string[] = [];
  if (a.delete) parts.push("nel cestino");
  else if (a.moveTo) parts.push(`in «${folderLabel(folders, a.moveTo)}»`);
  if (a.forwardTo) parts.push(`inoltra a ${a.forwardTo}`);
  if (a.markRead) parts.push("letto");
  if (a.flag) parts.push("contrassegnato");
  if (a.stop) parts.push("ferma le altre");
  return parts.join(" · ");
}

export function newRule(from?: { name: string; address: string }): MailRule {
  return {
    id: newId(),
    name: from ? `Da ${from.name || from.address}` : "Nuova regola",
    enabled: true,
    matchAll: true,
    conditions: [{ field: "from", op: from ? "is" : "contains", values: from ? [from.address] : [] }],
    actions: { moveTo: null, delete: false, forwardTo: "", markRead: false, flag: false, stop: false },
  };
}

// ---- date e orari ----

const pad = (n: number) => String(n).padStart(2, "0");

/** "2026-08-08T00:00" → data e ora di questo PC. */
export function parseLocal(s: string): Date | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/.exec(s);
  return m ? new Date(+m[1], +m[2] - 1, +m[3], +m[4], +m[5]) : null;
}

export function toLocalInput(d: Date): string {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function minutes(s: string): number | null {
  const m = /^(\d{1,2}):(\d{2})$/.exec(s.trim());
  if (!m) return null;
  const [h, min] = [+m[1], +m[2]];
  return (h < 24 && min < 60) || (h === 24 && min === 0) ? h * 60 + min : null;
}

export function activeAt(when: ReplyWhen, at: Date): boolean {
  switch (when.kind) {
    case "always":
      return true;
    case "period": {
      const [a, b] = [parseLocal(when.from), parseLocal(when.to)];
      return !!a && !!b && a <= at && at < b;
    }
    case "outsideHours": {
      const day = (at.getDay() + 6) % 7;
      const now = at.getHours() * 60 + at.getMinutes();
      return !(when.week[day] ?? []).some((s) => {
        const [a, b] = [minutes(s.from), minutes(s.to)];
        return a !== null && b !== null && a <= now && now < b;
      });
    }
  }
}

/** Risposta da ricordare nella barra laterale: quella di un periodo in corso, o una accesa a mano. */
export function shownReply(rules: MailRules | undefined, now: Date): AutoReply | null {
  const on = (rules?.replies ?? []).filter((r) => r.enabled);
  return (
    on.find((r) => r.when.kind === "period" && activeAt(r.when, now)) ?? on.find((r) => r.when.kind === "always") ?? null
  );
}

const DAY_NAMES = ["lunedì", "martedì", "mercoledì", "giovedì", "venerdì", "sabato", "domenica"];

export function dayName(i: number): string {
  return DAY_NAMES[i];
}

/** "lunedì 24 agosto", con l'anno se non è quello in corso. */
export function dayLabel(d: Date): string {
  const year = d.getFullYear() !== new Date().getFullYear();
  return d.toLocaleDateString("it-IT", { weekday: "long", day: "numeric", month: "long", ...(year ? { year: "numeric" } : {}) });
}

/** "24 ago, 08:00" */
export function shortStamp(d: Date): string {
  const day = d.toLocaleDateString("it-IT", { day: "numeric", month: "short" });
  return `${day}, ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

const clock = (s: string) => s.replace(/^0(\d)/, "$1");

/** "dal lunedì al venerdì 9:00–12:30 e 14:30–19:00, il sabato 9:00–12:30" */
export function describeWeek(week: TimeSpan[][]): string {
  const key = (spans: TimeSpan[] = []) => spans.map((s) => `${s.from}-${s.to}`).join(",");
  const the = (i: number) => (i === 6 ? "la" : "il");
  const groups: [number, number][] = [];
  for (let i = 0; i < 7; i++) {
    if (!week[i]?.length) continue;
    let j = i;
    while (j + 1 < 7 && week[j + 1]?.length && key(week[j + 1]) === key(week[i])) j++;
    groups.push([i, j]);
    i = j;
  }
  return groups
    .map(([i, j]) => {
      const days =
        i === j
          ? `${the(i)} ${DAY_NAMES[i]}`
          : j === i + 1
            ? `${the(i)} ${DAY_NAMES[i]} e ${the(j)} ${DAY_NAMES[j]}`
            : `dal ${DAY_NAMES[i]} ${j === 6 ? "alla" : "al"} ${DAY_NAMES[j]}`;
      return `${days} ${week[i].map((s) => `${clock(s.from)}–${clock(s.to)}`).join(" e ")}`;
    })
    .join(", ");
}

export function whenText(r: AutoReply): string {
  switch (r.when.kind) {
    case "always":
      return "Finché è accesa";
    case "period": {
      const [a, b] = [parseLocal(r.when.from), parseLocal(r.when.to)];
      return a && b ? `Dal ${shortStamp(a)} al ${shortStamp(b)}` : "Periodo da scegliere";
    }
    case "outsideHours":
      return "Fuori dall'orario di lavoro";
  }
}

export type ReplyTone = "on" | "off" | "wait";

/** Stato da mostrare nell'elenco: attiva adesso, spenta, in attesa del periodo… */
export function replyStatus(r: AutoReply, now: Date): { text: string; tone: ReplyTone } {
  if (!r.enabled) return { text: "Spenta", tone: "off" };
  if (r.when.kind === "period") {
    const [a, b] = [parseLocal(r.when.from), parseLocal(r.when.to)];
    if (a && now < a) return { text: `Comincia ${shortStamp(a)}`, tone: "wait" };
    if (b && now >= b) return { text: "Periodo finito", tone: "off" };
  }
  if (activeAt(r.when, now)) return { text: "Attiva adesso", tone: "on" };
  return { text: "Accesa, si attiva fuori orario", tone: "wait" };
}

// ---- modelli pronti ----

export type Preset = "period" | "outsideHours" | "always";

export const DEFAULT_WEEK: TimeSpan[][] = [
  ...Array.from({ length: 5 }, () => [
    { from: "09:00", to: "12:30" },
    { from: "14:30", to: "19:00" },
  ]),
  [{ from: "09:00", to: "12:30" }],
  [],
];

export function periodText(to: Date): string {
  return `Buongiorno,

grazie per il suo messaggio. Siamo chiusi per ferie e torneremo in ufficio ${dayLabel(to)}: le risponderemo appena possibile.

Cordiali saluti`;
}

export function hoursText(week: TimeSpan[][]): string {
  return `Buongiorno,

grazie per il suo messaggio. Ci ha scritto fuori dal nostro orario di lavoro: le risponderemo appena possibile.

I nostri orari: ${describeWeek(week)}.

Cordiali saluti`;
}

const ABSENT_TEXT = `Buongiorno,

grazie per il suo messaggio. In questi giorni non riesco a leggere la posta: le risponderò appena possibile.

Cordiali saluti`;

export const PRESET_NAMES: Record<Preset, string> = { period: "Ferie", outsideHours: "Fuori orario", always: "Assente" };
const PRESET_DAYS: Record<Preset, number> = { period: 7, outsideHours: 1, always: 3 };

/** Situazione di partenza: un periodo da adesso a fra una settimana, l'orario di un negozio, o accesa. */
export function defaultWhen(kind: Preset, now = new Date()): ReplyWhen {
  if (kind === "period") {
    const from = new Date(now.getFullYear(), now.getMonth(), now.getDate(), now.getHours() + 1);
    const to = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 7, 8);
    return { kind: "period", from: toLocalInput(from), to: toLocalInput(to) };
  }
  if (kind === "outsideHours") return { kind: "outsideHours", week: DEFAULT_WEEK.map((d) => d.map((s) => ({ ...s }))) };
  return { kind: "always" };
}

/** Testo del modello per una situazione, con le sue date e i suoi orari. */
export function presetText(when: ReplyWhen): string {
  switch (when.kind) {
    case "period": {
      const to = parseLocal(when.to);
      return to ? periodText(to) : "";
    }
    case "outsideHours":
      return hoursText(when.week);
    case "always":
      return ABSENT_TEXT;
  }
}

export function presetReply(kind: Preset, now = new Date()): AutoReply {
  const when = defaultWhen(kind, now);
  return {
    id: newId(),
    name: PRESET_NAMES[kind],
    enabled: true,
    when,
    text: presetText(when),
    signature: true,
    everyDays: PRESET_DAYS[kind],
    onlyContacts: false,
  };
}
