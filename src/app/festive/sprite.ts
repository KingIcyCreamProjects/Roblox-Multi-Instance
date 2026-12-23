/** Draws the frame at `t` seconds. */
export type Paint = (t: number) => void;
/** Lays a picture out for one canvas size and theme. `w` and `h` are in px at 100% UI scale, `k` is
 * device pixels per such px. `still`: drawn once and left there (reduced motion). `melt`: how much of
 * the season is gone, 0 to 1 (season.ts). */
export type Scene = (
  ctx: CanvasRenderingContext2D,
  w: number,
  h: number,
  k: number,
  light: boolean,
  still: boolean,
  melt: number,
) => Paint;

/** 0 to 1, always the same for the same `n`: the snow and the string look alike on every screen. */
export const rnd = (n: number) => {
  const x = Math.sin(n * 127.1 + 311.7) * 43758.5453;
  return x - Math.floor(x);
};

/** A small picture drawn once and stamped every frame. (0, 0) is its middle, `r` its half size. */
export function sprite(r: number, k: number, draw: (c: CanvasRenderingContext2D) => void) {
  const el = document.createElement("canvas");
  el.width = el.height = Math.ceil(2 * r * k);
  const c = el.getContext("2d")!;
  c.scale(k, k);
  c.translate(r, r);
  draw(c);
  return { el, r };
}
export type Sprite = ReturnType<typeof sprite>;

/** A round spot that fades to nothing at `r`; `stops` are [distance 0 to 1, alpha]. */
export function spot(
  c: CanvasRenderingContext2D,
  r: number,
  rgb: string,
  stops: [number, number][],
) {
  const g = c.createRadialGradient(0, 0, 0, 0, 0, r);
  for (const [at, a] of stops) g.addColorStop(at, `rgb(${rgb} / ${a})`);
  c.fillStyle = g;
  c.fillRect(-r, -r, 2 * r, 2 * r);
}
