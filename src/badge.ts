// Simbolo sull'icona di Postamon nella barra delle applicazioni di Windows: il
// numero dei messaggi da leggere arrivati da chi è in rubrica; se da leggere ci
// sono solo messaggi di altri, un pallino senza numero.

import { Image } from "@tauri-apps/api/image";
import { getCurrentWindow } from "@tauri-apps/api/window";

/** Il rosso dei numeri sulle caselle (`--danger`). */
const RED = "#b3261e";

/** "" niente, "•" pallino, altrimenti il numero. */
export function badgeText(contacts: number, others: number): string {
  if (contacts > 0) return contacts > 99 ? "99+" : String(contacts);
  return others > 0 ? "•" : "";
}

function circle(ctx: CanvasRenderingContext2D, c: number, r: number, color: string) {
  ctx.beginPath();
  ctx.arc(c, c, r, 0, Math.PI * 2);
  ctx.fillStyle = color;
  ctx.fill();
}

/** Simbolo quadrato di `size` pixel, in RGBA. */
function draw(text: string, size: number): Uint8Array {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = size;
  const ctx = canvas.getContext("2d")!;
  const c = size / 2;
  // Bordo bianco: si stacca da qualsiasi icona e da qualsiasi colore della barra.
  const ring = Math.max(1, Math.round(size / 14));
  if (text === "•") {
    circle(ctx, c, size * 0.36, "#fff");
    circle(ctx, c, size * 0.36 - ring, RED);
  } else {
    circle(ctx, c, c, "#fff");
    circle(ctx, c, c - ring, RED);
    const scale = text.length === 1 ? 0.7 : text.length === 2 ? 0.56 : 0.4;
    ctx.font = `700 ${Math.round(size * scale)}px "Segoe UI", system-ui, sans-serif`;
    ctx.fillStyle = "#fff";
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(text, c, c + size * 0.03);
  }
  return new Uint8Array(ctx.getImageData(0, 0, size, size).data.buffer);
}

let shown: string | null = null;

/** Aggiorna il simbolo, solo se cambia. Fuori da Windows non fa niente. */
export async function showBadge(contacts: number, others: number): Promise<void> {
  const text = badgeText(contacts, others);
  // Windows lo mostra a 16 punti: si disegna già alla scala dello schermo.
  const size = Math.round(16 * Math.max(1, window.devicePixelRatio || 1));
  const key = `${text}@${size}`;
  if (key === shown) return;
  shown = key;
  const win = getCurrentWindow();
  try {
    if (!text) {
      await win.setOverlayIcon(undefined);
      return;
    }
    const image = await Image.new(draw(text, size), size, size);
    await win.setOverlayIcon(image);
    await image.close();
  } catch {
    // Altri sistemi, o finestra che si sta chiudendo: si riprova al prossimo cambio.
    shown = null;
  }
}
