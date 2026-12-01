import { useCallback, useEffect, useMemo, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { CalendarDays, Check, CircleCheckBig, ListPlus, ListTodo, LoaderCircle, Mail, Signpost, Trash } from "lucide-react";
import { api, errorText, type Account, type Todo } from "../api";
import { addDays, dayText, isoDay } from "../jev";
import { Help } from "./Help";

interface Props {
  account: Account;
  /** Apre la mail di un da fare. */
  onOpenMessage: (folder: string, uid: number) => void;
  onToast: (text: string, kind?: "info" | "error") => void;
}

type Tab = "open" | "done";

interface Group {
  key: string;
  label: string;
  items: Todo[];
}

/** Gruppi dei da fare aperti, per scadenza. */
function groups(list: Todo[], today: string): Group[] {
  const tomorrow = addDays(today, 1);
  const week = addDays(today, 7);
  const out: Group[] = [
    { key: "late", label: "Scaduti", items: [] },
    { key: "today", label: "Oggi", items: [] },
    { key: "tomorrow", label: "Domani", items: [] },
    { key: "week", label: "Entro una settimana", items: [] },
    { key: "later", label: "Più avanti", items: [] },
    { key: "none", label: "Senza scadenza", items: [] },
  ];
  for (const t of list) {
    const i = !t.due ? 5 : t.due < today ? 0 : t.due === today ? 1 : t.due === tomorrow ? 2 : t.due <= week ? 3 : 4;
    out[i].items.push(t);
  }
  return out.filter((g) => g.items.length > 0);
}

function dueChip(due: string, today: string): { text: string; tone: string } {
  if (due < today) return { text: `scaduto ${dayText(due)}`, tone: "late" };
  if (due === today) return { text: "oggi", tone: "today" };
  if (due === addDays(today, 1)) return { text: "domani", tone: "" };
  return { text: dayText(due), tone: "" };
}

/** I da fare della casella. */
export function TodoView({ account, onOpenMessage, onToast }: Props) {
  const [todos, setTodos] = useState<Todo[] | null>(null);
  const [tab, setTab] = useState<Tab>("open");
  const [editing, setEditing] = useState<number | null>(null);
  const [title, setTitle] = useState("");
  const [due, setDue] = useState("");
  const [adding, setAdding] = useState(false);
  const [error, setError] = useState("");
  // La data di oggi cambia anche a finestra aperta.
  const [today, setToday] = useState(() => isoDay(new Date()));

  useEffect(() => {
    const timer = window.setInterval(() => setToday(isoDay(new Date())), 60_000);
    return () => window.clearInterval(timer);
  }, []);

  const load = useCallback(async () => {
    try {
      setTodos(await api.todos(account.id));
    } catch (e) {
      setError(errorText(e));
    }
  }, [account.id]);

  useEffect(() => {
    void load();
    const unlisten = listen<{ accountId: string }>("todos-changed", ({ payload }) => {
      if (payload.accountId === account.id) void load();
    });
    return () => void unlisten.then((f) => f());
  }, [account.id, load]);

  const all = useMemo(() => todos ?? [], [todos]);
  const open = all.filter((t) => !t.done);
  const done = all.filter((t) => t.done);
  const dueNow = open.filter((t) => t.due && t.due <= today).length;

  const add = async () => {
    if (!title.trim()) return;
    setAdding(true);
    setError("");
    try {
      await api.saveTodo(account.id, { id: null, title, notes: "", due: due || null, done: false });
      setTitle("");
      setDue("");
      await load();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setAdding(false);
    }
  };

  const save = async (t: Todo, patch: Partial<Todo>) => {
    const next = { ...t, ...patch };
    await api.saveTodo(account.id, { id: t.id, title: next.title, notes: next.notes, due: next.due, done: next.done });
    await load();
  };

  const toggle = (t: Todo) => {
    void save(t, { done: !t.done })
      .then(() => {
        if (!t.done) onToast(`Fatto: «${t.title}»`);
      })
      .catch((e) => onToast(errorText(e), "error"));
  };

  const openMail = async (t: Todo) => {
    try {
      const at = await api.locateTodo(account.id, t.id);
      if (at) onOpenMessage(at.folder, at.uid);
      else onToast("La mail di questo da fare non è più nell'archivio di Postamon", "error");
    } catch (e) {
      onToast(errorText(e), "error");
    }
  };

  const list = tab === "open" ? open : done;
  const sections: Group[] = tab === "open" ? groups(open, today) : [{ key: "done", label: "", items: done }];

  return (
    <section className="sheet todo-view">
      <div className="list-head">
        <div className="list-title">
          <h2>Da fare</h2>
          <span className="sub">
            {account.email}
            {open.length > 0 && ` · ${open.length} da fare`}
            {dueNow > 0 && ` · ${dueNow} per oggi`}
          </span>
          <Help align="left">
            I da fare nascono a mano, dal pulsante <ListTodo size={13} /> sul messaggio aperto o da Jev, quando una
            domanda risponde «aggiungi ai da fare»: allora il titolo prende l'oggetto della mail e la scadenza si conta
            dal giorno in cui è arrivata. <Mail size={13} /> riapre la mail, anche se nel frattempo è stata spostata.
          </Help>
        </div>
        <div className="todo-head-row">
          <div className="segmented todo-tabs" role="group" aria-label="Quali mostrare">
            <button aria-pressed={tab === "open"} onClick={() => setTab("open")}>
              <ListTodo />
              Da fare{open.length > 0 ? ` (${open.length})` : ""}
            </button>
            <button aria-pressed={tab === "done"} onClick={() => setTab("done")}>
              <CircleCheckBig />
              Fatti{done.length > 0 ? ` (${done.length})` : ""}
            </button>
          </div>
          {tab === "open" && (
            <div className="todo-new">
              <input
                className="input"
                value={title}
                placeholder="Che cosa c'è da fare?"
                aria-label="Nuovo da fare"
                onChange={(e) => setTitle(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void add();
                }}
              />
              <input className="input todo-date" type="date" value={due} aria-label="Scadenza" onChange={(e) => setDue(e.target.value)} />
              <button className="btn btn-primary" disabled={!title.trim() || adding} onClick={() => void add()}>
                {adding ? <LoaderCircle className="spin" /> : <ListPlus />}
                Aggiungi
              </button>
            </div>
          )}
        </div>
        {error && <div className="form-error">{error}</div>}
      </div>

      <div className="list todo-list">
        {todos === null ? (
          <div className="empty">
            <LoaderCircle className="spin" />
          </div>
        ) : list.length === 0 ? (
          <div className="empty">
            <div>
              {tab === "open" ? <ListTodo /> : <CircleCheckBig />}
              <div>{tab === "open" ? "Niente da fare." : "Qui finiscono le cose fatte."}</div>
            </div>
          </div>
        ) : (
          sections.map((g) => (
            <div key={g.key} className="todo-group">
              {g.label && (
                <div className={`book-group-head todo-group-head todo-g-${g.key}`}>
                  <span className="book-group-name">{g.label}</span>
                  <span className="book-group-count">{g.items.length}</span>
                </div>
              )}
              {g.items.map((t) => (
                <TodoItem
                  key={t.id}
                  todo={t}
                  today={today}
                  editing={editing === t.id}
                  onEdit={() => setEditing(editing === t.id ? null : t.id)}
                  onToggle={() => toggle(t)}
                  onOpenMail={() => void openMail(t)}
                  onSave={async (patch) => {
                    await save(t, patch);
                    setEditing(null);
                  }}
                  onDelete={async () => {
                    await api.deleteTodo(account.id, t.id);
                    setEditing(null);
                    await load();
                  }}
                />
              ))}
            </div>
          ))
        )}
      </div>
    </section>
  );
}

function TodoItem({
  todo: t,
  today,
  editing,
  onEdit,
  onToggle,
  onOpenMail,
  onSave,
  onDelete,
}: {
  todo: Todo;
  today: string;
  editing: boolean;
  onEdit: () => void;
  onToggle: () => void;
  onOpenMail: () => void;
  onSave: (patch: Partial<Todo>) => Promise<void>;
  onDelete: () => Promise<void>;
}) {
  const chip = t.due && !t.done ? dueChip(t.due, today) : null;
  const from = t.fromName || t.fromAddr;
  return (
    <div className={`todo-item ${t.done ? "done" : ""} ${editing ? "editing" : ""}`}>
      <div className="todo-row">
        <input type="checkbox" className="todo-check" checked={t.done} aria-label={t.done ? "Di nuovo da fare" : "Fatto"} onChange={onToggle} />
        <button className="todo-main" onClick={onEdit} aria-expanded={editing}>
          <span className="todo-title">{t.title}</span>
          <span className="todo-meta">
            {chip && (
              <span className={`todo-due ${chip.tone}`}>
                <CalendarDays />
                {chip.text}
              </span>
            )}
            {t.done && t.doneAt && <span className="todo-due">fatto {dayText(isoDay(new Date(t.doneAt * 1000)))}</span>}
            {t.source === "jev" && (
              <span className="todo-src" title="Aggiunto da Jev">
                <Signpost />
                Jev
              </span>
            )}
            {t.messageId && (
              <span className="todo-from">
                {from}
                {t.subject && ` · ${t.subject}`}
              </span>
            )}
          </span>
          {t.notes && !editing && <span className="todo-notes">{t.notes}</span>}
        </button>
        {t.messageId && (
          <button className="btn btn-ghost icon-btn" title="Apri la mail" aria-label="Apri la mail" onClick={onOpenMail}>
            <Mail />
          </button>
        )}
      </div>
      {editing && <TodoEditor todo={t} today={today} onSave={onSave} onDelete={onDelete} onCancel={onEdit} />}
    </div>
  );
}

function TodoEditor({
  todo: t,
  today,
  onSave,
  onDelete,
  onCancel,
}: {
  todo: Todo;
  today: string;
  onSave: (patch: Partial<Todo>) => Promise<void>;
  onDelete: () => Promise<void>;
  onCancel: () => void;
}) {
  const [title, setTitle] = useState(t.title);
  const [due, setDue] = useState(t.due ?? "");
  const [notes, setNotes] = useState(t.notes);
  const [busy, setBusy] = useState(false);
  const [askDelete, setAskDelete] = useState(false);
  const [error, setError] = useState("");

  const run = async (what: () => Promise<void>) => {
    setBusy(true);
    setError("");
    try {
      await what();
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  const quick: { label: string; day: string }[] = [
    { label: "Oggi", day: today },
    { label: "Domani", day: addDays(today, 1) },
    { label: "Fra una settimana", day: addDays(today, 7) },
    { label: "Nessuna", day: "" },
  ];

  return (
    <div className="todo-edit">
      <input className="input todo-edit-title" value={title} aria-label="Titolo" onChange={(e) => setTitle(e.target.value)} />
      <div className="todo-edit-due">
        <span className="todo-edit-label">Scadenza</span>
        <input className="input todo-date" type="date" value={due} aria-label="Scadenza" onChange={(e) => setDue(e.target.value)} />
        {quick.map((q) => (
          <button key={q.label} className={`btn btn-small ${due === q.day ? "active" : ""}`} onClick={() => setDue(q.day)}>
            {q.label}
          </button>
        ))}
      </div>
      <textarea className="input todo-edit-notes" rows={4} value={notes} placeholder="Note" aria-label="Note" onChange={(e) => setNotes(e.target.value)} />
      {error && <div className="form-error">{error}</div>}
      <div className="todo-edit-foot">
        <button className="btn btn-primary btn-small" disabled={busy || !title.trim()} onClick={() => void run(() => onSave({ title, due: due || null, notes }))}>
          {busy ? <LoaderCircle className="spin" /> : <Check />}
          Salva
        </button>
        <button className="btn btn-small" onClick={onCancel}>
          Annulla
        </button>
        <span className="grow" />
        {askDelete ? (
          <button className="btn btn-small btn-danger" disabled={busy} onClick={() => void run(onDelete)}>
            <Trash />
            Conferma: elimina
          </button>
        ) : (
          <button className="btn btn-small btn-danger" onClick={() => setAskDelete(true)}>
            <Trash />
            Elimina
          </button>
        )}
      </div>
    </div>
  );
}
