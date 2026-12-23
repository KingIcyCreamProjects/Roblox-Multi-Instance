export type Rect = { x: number; y: number; w: number; h: number };

/** `n` equal tiles of shape `aspect` (width / height) in a `w` x `h` box: the column count that makes
 * them biggest, all rows in the middle, a short last row too. Whole pixels. */
export function layout(n: number, w: number, h: number, aspect: number, gap: number): Rect[] {
  let best = { cols: 1, tw: 0 };
  for (let cols = 1; cols <= n; cols++) {
    const rows = Math.ceil(n / cols);
    const tw = Math.min((w - gap * (cols - 1)) / cols, ((h - gap * (rows - 1)) / rows) * aspect);
    if (tw > best.tw) best = { cols, tw };
  }
  const tw = Math.floor(best.tw);
  const th = Math.floor(tw / aspect);
  if (tw < 1 || th < 1) return [];
  const rows = Math.ceil(n / best.cols);
  const top = Math.floor((h - rows * th - (rows - 1) * gap) / 2);
  return Array.from({ length: n }, (_, i) => {
    const row = Math.floor(i / best.cols);
    const inRow = Math.min(best.cols, n - row * best.cols);
    const left = Math.floor((w - inRow * tw - (inRow - 1) * gap) / 2);
    return { x: left + (i % best.cols) * (tw + gap), y: top + row * (th + gap), w: tw, h: th };
  });
}

/** The shape most clients have. Unknown sizes and extreme shapes do not count. */
export function shape(clients: { width: number; height: number }[]): number {
  const all = clients
    .filter((c) => c.width > 0 && c.height > 0)
    .map((c) => Math.min(2.4, Math.max(1, c.width / c.height)))
    .sort((a, b) => a - b);
  return all[all.length >> 1] ?? 16 / 9;
}

/** The window's outline with a rounded hole for every rect (`clip-path: path(evenodd, …)`). */
export function holes(w: number, h: number, rects: Rect[], r: number): string {
  const hole = (t: Rect) =>
    `M${t.x + r} ${t.y}h${t.w - 2 * r}a${r} ${r} 0 0 1 ${r} ${r}v${t.h - 2 * r}` +
    `a${r} ${r} 0 0 1 ${-r} ${r}h${2 * r - t.w}a${r} ${r} 0 0 1 ${-r} ${-r}v${2 * r - t.h}` +
    `a${r} ${r} 0 0 1 ${r} ${-r}z`;
  return `M0 0h${w}v${h}h${-w}z${rects.map(hole).join("")}`;
}
