// Domande pronte e testi della sezione Jev (motore in src-tauri/src/jev).

import type { Folder, JevActions, JevAnswer, JevKind, JevLogEntry, JevQuestion, JevReaction } from "./api";
import { newId } from "./rules";

/** Prezzo di TypeSafe: 0,042 $ per milione di token mandati, le risposte sono gratis. */
const DOLLARS_PER_TOKEN = 0.042 / 1_000_000;

export const KINDS: { value: JevKind; label: string }[] = [
  { value: "choice", label: "Scelta" },
  { value: "noul", label: "Sì o no" },
  { value: "score", label: "Punteggio" },
];

export const kindLabel = (k: JevKind) => KINDS.find((x) => x.value === k)?.label ?? k;

/** Scadenze proposte per i da fare, in giorni dall'arrivo della mail. */
export const DUE_OPTIONS: { days: number | null; label: string }[] = [
  { days: null, label: "Nessuna" },
  { days: 0, label: "Lo stesso giorno" },
  { days: 1, label: "Il giorno dopo" },
  { days: 3, label: "Entro 3 giorni" },
  { days: 7, label: "Entro una settimana" },
  { days: 14, label: "Entro due settimane" },
  { days: 30, label: "Entro un mese" },
];

export function dueLabel(days: number | null | undefined): string {
  if (days == null) return "";
  return DUE_OPTIONS.find((o) => o.days === days)?.label.toLowerCase() ?? `entro ${days} giorni`;
}

export const noReaction = (): JevReaction => ({ moveTo: null, markRead: false, flag: false, todo: false });

export function blankAnswer(label = ""): JevAnswer {
  return { label, description: "", ...noReaction(), dueDays: null, todoTitle: "", contacts: null };
}

function answer(label: string, description: string, patch: Partial<JevAnswer> = {}): JevAnswer {
  return { ...blankAnswer(label), description, ...patch };
}

/** Le cartelle in cui ha senso spostare un messaggio arrivato. */
export function targetFolders(folders: Folder[]): Folder[] {
  return folders.filter(
    (f) => f.selectable && f.role !== "inbox" && f.role !== "trash" && f.role !== "drafts" && f.role !== "sent",
  );
}

/** Una cartella per la pubblicità che c'è già, se c'è. */
export function promoFolder(folders: Folder[]): Folder | undefined {
  return folders.find((f) => f.selectable && /promozion|pubblicit|newsletter/i.test(f.display));
}

/** Una cartella per le offerte su misura che c'è già, se c'è. */
export function offersFolder(folders: Folder[]): Folder | undefined {
  return folders.find((f) => f.selectable && /^offert/i.test(f.display));
}

/** L'archivio della casella, se c'è. */
export function archiveFolder(folders: Folder[]): Folder | undefined {
  return (
    folders.find((f) => f.selectable && f.role === "archive") ??
    folders.find((f) => f.selectable && /^archivi/i.test(f.display))
  );
}

export type Preset = "folders" | "yesNo" | "score";

/** Una domanda nuova già impostata. */
export function presetQuestion(kind: Preset, folders: Folder[]): JevQuestion {
  const base = { id: newId(), enabled: true, contactThreshold: null, hold: false };
  if (kind === "folders") {
    const answers = targetFolders(folders)
      .filter((f) => f.role !== "junk")
      .slice(0, 31)
      .map((f) => ({ ...blankAnswer(f.display), moveTo: f.name }));
    const rest = answer("Altro", "Nessuna delle altre cartelle: il messaggio resta in Posta in arrivo");
    return {
      ...base,
      hold: true,
      name: "Smista nelle cartelle",
      kind: "choice",
      instructions: "In quale cartella va questo messaggio?",
      answers: answers.length > 0 ? [...answers, rest] : [blankAnswer(), rest],
      threshold: 0.75,
    };
  }
  if (kind === "yesNo") {
    return {
      ...base,
      name: "Sì o no",
      kind: "noul",
      instructions: "",
      answers: [{ ...blankAnswer("Sì"), flag: true }, blankAnswer("No")],
      threshold: 0.8,
    };
  }
  return {
    ...base,
    name: "Urgenza",
    kind: "score",
    instructions: "Quanto è urgente rispondere a questo messaggio?",
    answers: [blankAnswer("Bassa"), blankAnswer("Media"), { ...blankAnswer("Alta"), flag: true }],
    threshold: 0.65,
  };
}

/** Le cartelle in cui le domande consigliate smistano la posta (nomi sul server). */
export interface RecommendedFolders {
  promo: string;
  offers: string;
  archive: string;
  /** Posta indesiderata, se c'è. */
  junk: string | null;
}

/**
 * Le domande consigliate, per tenere vuota Posta in arrivo: ogni mail di cui
 * Jev è sicuro va in una cartella (spam, pubblicità, offerte per me, archivio)
 * e lì restano solo le incerte. Con chi è in rubrica è più morbido, e quello
 * che gira un collega è posta normale anche se è pubblicità (in ogni caso il
 * motore non sposta mai spam e pubblicità dei colleghi). Poi le tre domande che
 * fanno nascere un da fare con titolo e scadenza.
 */
export function recommendedQuestions({ promo, offers, archive, junk }: RecommendedFolders): JevQuestion[] {
  // Per chi è in rubrica: in Promozioni ma da leggere (e quindi con l'avviso).
  const toPromo: JevReaction = { ...noReaction(), moveTo: promo };
  const spam: JevQuestion = {
    id: newId(),
    name: "Spam e pubblicità",
    enabled: true,
    hold: true,
    kind: "choice",
    instructions:
      "Che tipo di messaggio è? Separa la posta che mi serve dalla pubblicità e dallo spam. Una comunicazione " +
      "commerciale vale come «Offerta per me» solo se contiene dati concreti pensati per me o per la mia azienda: " +
      "prezzi o condizioni su prodotti che ho chiesto o comprato, un preventivo, il mio codice cliente, le scadenze " +
      "dei miei contratti. Se è la stessa per tutti è «Pubblicità». Quello che mi manda o mi inoltra un collega " +
      "(lo dice la riga «Da:») è «Posta normale» anche se dentro c'è pubblicità: di solito me lo gira da guardare " +
      "o da controllare.",
    answers: [
      answer(
        "Spam",
        "truffe, phishing, richieste di password o di pagamenti sospetti, mittenti sconosciuti che vendono cose che non c'entrano niente con me, catene",
        { moveTo: junk ?? promo, markRead: true, contacts: toPromo },
      ),
      answer(
        "Pubblicità",
        "newsletter, promozioni, sconti e offerte uguali per tutti, inviti a fiere ed eventi commerciali, sondaggi, auguri commerciali",
        { moveTo: promo, markRead: true, contacts: toPromo },
      ),
      answer(
        "Offerta per me",
        "comunicazione commerciale con dati concreti per me: prezzi, condizioni o disponibilità su prodotti che ho chiesto, un preventivo, il mio codice cliente, le scadenze dei miei contratti",
        { moveTo: offers },
      ),
      answer(
        "Posta normale",
        "messaggi scritti da persone (clienti, fornitori, colleghi), anche quando un collega mi gira una pubblicità o una bozza da guardare; ordini, fatture, consegne, avvisi su account e pagamenti che mi riguardano",
        { moveTo: archive },
      ),
    ],
    threshold: 0.8,
    contactThreshold: 0.9,
  };
  const todo: JevQuestion = {
    id: newId(),
    name: "Da fare: c'è qualcosa?",
    enabled: true,
    // Nel dubbio se c'è qualcosa da fare la mail resta sotto gli occhi.
    hold: true,
    kind: "noul",
    instructions:
      "In questa mail qualcuno mi chiede di fare qualcosa, o c'è un impegno da non dimenticare: rispondere con " +
      "informazioni, preparare un preventivo, pagare, chiamare, spedire, firmare, presentarmi a un appuntamento, " +
      "guardare o controllare qualcosa che mi mandano. Se un collega mi gira una pubblicità, una bozza o un testo, " +
      "anche senza scrivere niente, vuole che lo guardi: è «Sì».",
    answers: [
      answer("Sì", "c'è un'azione che tocca a me", { todo: true }),
      answer("No", "è solo informativa o pubblicitaria, un ringraziamento o una conferma che non chiede niente"),
    ],
    threshold: 0.75,
    contactThreshold: null,
  };
  const what: JevQuestion = {
    id: newId(),
    name: "Da fare: che cosa",
    enabled: true,
    hold: false,
    kind: "choice",
    instructions: "Che cosa devo fare per questa mail?",
    answers: [
      answer("Rispondere", "rispondere con informazioni, conferme o chiarimenti", { todoTitle: "Rispondere" }),
      answer("Preventivo", "preparare o mandare un preventivo o un'offerta", { todoTitle: "Preventivo" }),
      answer("Pagare", "pagare una fattura, un bollettino o una rata", { todoTitle: "Pagare" }),
      answer("Chiamare", "telefonare o richiamare qualcuno", { todoTitle: "Chiamare" }),
      answer("Spedire o consegnare", "spedire, consegnare o ritirare merce o documenti", { todoTitle: "Spedire" }),
      answer("Appuntamento", "presentarmi a un incontro, una visita o un evento", { todoTitle: "Appuntamento" }),
      answer("Controllare", "guardare, controllare o approvare qualcosa che mi mandano: una bozza, una grafica, una pubblicità, un testo", {
        todoTitle: "Controllare",
      }),
      answer("Altro", "un'altra cosa, o nessuna"),
    ],
    threshold: 0.6,
    contactThreshold: null,
  };
  const when: JevQuestion = {
    id: newId(),
    name: "Da fare: entro quando",
    enabled: true,
    hold: false,
    kind: "choice",
    instructions: "Entro quando va fatto quello che chiede la mail?",
    answers: [
      answer("Oggi", "è urgente o va fatto oggi", { dueDays: 0 }),
      answer("Domani", "va fatto entro domani", { dueDays: 1 }),
      answer("Entro pochi giorni", "entro due o tre giorni", { dueDays: 3 }),
      answer("Entro la settimana", "entro questa settimana o i prossimi sette giorni", { dueDays: 7 }),
      answer("Entro il mese", "nelle prossime settimane", { dueDays: 30 }),
      answer("Nessuna scadenza", "non c'è una data né fretta"),
    ],
    threshold: 0.6,
    contactThreshold: null,
  };
  return [spam, todo, what, when];
}

/** Cambia il tipo tenendo quello che si può delle risposte. */
export function changeKind(q: JevQuestion, kind: JevKind): JevQuestion {
  if (kind === q.kind) return q;
  if (kind === "noul") {
    const [yes, no] = q.answers;
    return { ...q, kind, answers: [{ ...(yes ?? blankAnswer()), label: "Sì" }, { ...(no ?? blankAnswer()), label: "No" }] };
  }
  return { ...q, kind };
}

export const pct = (x: number | null | undefined) => (x == null ? "—" : `${Math.round(x * 100)}%`);

const folderName = (name: string, folders: Folder[]) => folders.find((f) => f.name === name)?.display ?? name;

/** Una reazione in poche parole: «→ Promozioni · letto · da fare». */
export function reactionText(r: JevReaction, folders: Folder[]): string {
  const parts: string[] = [];
  if (r.moveTo) parts.push(`→ ${folderName(r.moveTo, folders)}`);
  if (r.markRead) parts.push("letto");
  if (r.flag) parts.push("contrassegnato");
  if (r.todo) parts.push("da fare");
  return parts.join(" · ");
}

/** Tutto quello che fa una risposta, compresi scadenza, titolo e reazione per la rubrica. */
export function answerActions(a: JevAnswer, folders: Folder[]): string {
  const parts = [reactionText(a, folders)];
  if (a.dueDays != null) parts.push(`scadenza ${dueLabel(a.dueDays)}`);
  if (a.todoTitle) parts.push(`titolo «${a.todoTitle}…»`);
  if (a.contacts) parts.push(`in rubrica: ${reactionText(a.contacts, folders) || "resta dov'è"}`);
  return parts.filter(Boolean).join(" · ");
}

export function questionSummary(q: JevQuestion, folders: Folder[]): string {
  const moves = new Set(q.answers.map((a) => a.moveTo).filter(Boolean)).size;
  const head =
    q.kind === "noul"
      ? "Sì o no"
      : q.kind === "score"
        ? `Punteggio · ${q.answers.length} gradini`
        : `Scelta · ${q.answers.length} risposte`;
  if (moves > 1) return `${head} · ${moves} cartelle`;
  if (q.answers.some((a) => a.dueDays != null)) return `${head} · scadenza dei da fare`;
  if (q.answers.some((a) => a.todoTitle)) return `${head} · titolo dei da fare`;
  const acting = q.answers.find((a) => a.moveTo || a.markRead || a.flag || a.todo);
  return acting ? `${head} · ${acting.label} ${reactionText(acting, folders)}` : head;
}

export function hasActions(a: Partial<JevActions> | null | undefined): boolean {
  return !!a && (!!a.moveTo || !!a.markRead || !!a.flag || !!a.todo);
}

/** Prove che spostano, segnano o creano qualcosa, ancora da applicare. */
export const pendingTrials = (log: JevLogEntry[]) => log.filter((e) => e.status === "trial" && hasActions(e.actions));

/** Costo in dollari dei token mandati, scritto all'italiana. */
export function cost(tokens: number): string {
  const d = tokens * DOLLARS_PER_TOKEN;
  if (d === 0) return "0 $";
  // Due cifre significative: 2.000 token fanno «0,000084 $».
  return `${d.toLocaleString("it-IT", { maximumSignificantDigits: 2 })} $`;
}

// ---- da fare ----

/** "2026-12-02" del giorno locale. */
export function isoDay(d: Date): string {
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${d.getFullYear()}-${m}-${day}`;
}

export function addDays(day: string, n: number): string {
  const [y, m, d] = day.split("-").map(Number);
  return isoDay(new Date(y, m - 1, d + n));
}

/** "2026-12-02" → "mer 2 dic". */
export function dayText(day: string): string {
  const [y, m, d] = day.split("-").map(Number);
  return new Date(y, m - 1, d).toLocaleDateString("it-IT", { weekday: "short", day: "numeric", month: "short" });
}
