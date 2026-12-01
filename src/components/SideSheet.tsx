import type { ReactNode } from "react";
import { animate } from "animejs";
import { Columns2, X } from "lucide-react";
import { useAnimeScope } from "../anim";

interface Props {
  /** Dove sta il messaggio (cartella, e casella se non è quella aperta). */
  where: string;
  onClose: () => void;
  children: ReactNode;
}

/** Colonna con il messaggio tenuto aperto accanto a quello che si sta leggendo. */
export function SideSheet({ where, onClose, children }: Props) {
  // Entra da destra, dove resta.
  const root = useAnimeScope<HTMLElement>((scope) => {
    animate(scope.root as HTMLElement, { opacity: [0, 1], translateX: [28, 0] });
  }, []);

  return (
    <section ref={root} className="sheet side-sheet" aria-label="Messaggio affiancato">
      <div className="side-head">
        <Columns2 />
        <span className="side-where">{where}</span>
        <button
          className="btn btn-ghost icon-btn"
          onClick={onClose}
          title="Chiudi il messaggio affiancato"
          aria-label="Chiudi il messaggio affiancato"
        >
          <X />
        </button>
      </div>
      {children}
    </section>
  );
}
