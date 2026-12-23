import { lying } from "./bank";
import { rnd, spot, sprite, type Scene } from "./sprite";

/** Side branches on a crystal's arms: [distance from the middle, length], both 0 to 1. */
const ARMS: [number, number][][] = [
  [
    [0.36, 0.2],
    [0.62, 0.32],
  ],
  [[0.52, 0.42]],
  [
    [0.3, 0.3],
    [0.55, 0.26],
    [0.78, 0.18],
  ],
];

/** A six-armed flake of radius `r`. */
function crystal(c: CanvasRenderingContext2D, r: number, kind: number, ink: string, line: number) {
  c.strokeStyle = ink;
  c.lineWidth = line;
  c.lineCap = "round";
  c.beginPath();
  for (let arm = 0; arm < 6; arm++) {
    c.moveTo(0, 0);
    c.lineTo(0, -r);
    for (const [at, len] of ARMS[kind]!)
      for (const side of [-1, 1]) {
        c.moveTo(0, -r * at);
        c.lineTo(side * r * len * 0.85, -r * (at + len * 0.55));
      }
    c.rotate(Math.PI / 3);
  }
  c.stroke();
}

/** Sheets of small flakes, far to near: [half the sheet's side, flakes on it, flake size, depth].
 * Each sheet is stamped once a frame. Their sides differ, so together they never repeat in view. */
const SHEETS = [
  [370, 100, 1.5, 0.02],
  [440, 90, 2.1, 0.14],
  [530, 80, 3.2, 0.34],
  [610, 50, 4.6, 0.55],
] as const;
/** Where the window has something to read: panels, controls and every line of text, in CSS px. Snow
 * is only a trace behind them, so nothing is harder to read than without it. `radii`: a corner is
 * asked for once, not 5 times a second. */
function occupied(win: HTMLElement, radii: WeakMap<Element, number>) {
  const boxes: { left: number; right: number; top: number; bottom: number }[] = [];
  const area = new Path2D();
  const add = ({ left, top, width, height }: DOMRect, r: number) => {
    if (!width) return;
    // plain copies: reading a DOMRect thousands of times a frame is slow
    boxes.push({ left, right: left + width, top, bottom: top + height });
    area.roundRect(left, top, width, height, r);
  };
  for (const el of win.querySelectorAll(
    // the last one: the tile behind the big Mark
    ".glass-panel, .titlebar nav, button, input, select, textarea, span:has(> svg > .santa-hat)",
  )) {
    let r = radii.get(el);
    if (r === undefined) radii.set(el, (r = parseFloat(getComputedStyle(el).borderRadius) || 0));
    add(el.getBoundingClientRect(), r);
  }
  const texts = document.createTreeWalker(win, NodeFilter.SHOW_TEXT);
  const line = document.createRange();
  while (texts.nextNode()) {
    line.selectNodeContents(texts.currentNode);
    add(line.getBoundingClientRect(), 4);
  }
  return { boxes, area };
}

const EDGE = 16; // the near flakes leave and enter this far outside the window
const wrap = (v: number, size: number) => ((v % size) + size) % size;

/** Four sheets of small soft flakes, and a few crystals and blurred ones up close. The nearer, the
 * larger and faster. Over them the snow that lies on the boxes (bank.ts). */
export const snow: Scene = (ctx, w, h, k, light, still, melt) => {
  const ink = light ? "255 255 255" : "232 241 255";
  const shade = "84 108 156"; // light theme: white snow shows on paper by its shadow
  const fade = (a: number): [number, number][] => [
    [0, a],
    [0.3, 0.8 * a],
    [0.65, 0.25 * a],
    [1, 0],
  ];
  const soft = (r: number) =>
    sprite(r, k, (c) => {
      if (!light) return spot(c, r, ink, fade(1));
      c.translate(0, r * 0.22);
      spot(c, r, shade, fade(0.55));
      c.translate(0, r * -0.3);
      spot(c, r * 0.9, ink, [
        [0, 1],
        [0.45, 1],
        [0.75, 0.3],
        [1, 0],
      ]);
    });
  // a still picture cannot make room for text that scrolls or changes, so it is fainter all over
  const strength = (light ? 1.5 : 1) * (still ? 0.5 : 1);
  /** How far a flake at this depth has moved: down, and sideways on its own slow swing. */
  const move = (t: number, depth: number, n: number) => ({
    x: (2 + 5 * depth) * t + (4 + 14 * depth) * Math.sin(t / (1 + rnd(n)) + 6.283 * rnd(n + 0.5)),
    y: (6 + 15 * depth) * t,
  });

  const dot = soft(5);
  const fine = Math.min(k, 1.25); // soft dots need no more, and four sheets at 2x take 60 MB
  const sheets = SHEETS.map(([side, count, size, depth], s) => {
    const { el } = sprite(side, fine, (c) => {
      for (let i = 0; i < count * (1 - melt); i++) {
        const n = i + s * 100;
        const r = size * (0.75 + 0.5 * rnd(n));
        const at = (v: number) => (2 * v - 1) * (side - r) - r;
        c.globalAlpha = Math.min(1, (0.35 + 0.45 * rnd(n + 0.1)) * (1.15 - depth) * strength);
        c.drawImage(dot.el, at(rnd(n + 0.2)), at(rnd(n + 0.3)), 2 * r, 2 * r);
      }
    });
    return { depth, fill: ctx.createPattern(el, "repeat")! };
  });

  const blur = soft(14);
  const [W, H] = [w + 2 * EDGE, h + 2 * EDGE];
  const near = Array.from({ length: Math.round((6 + (w * h) / 120000) * (1 - melt)) }, (_, i) => {
    const n = i + 500;
    const depth = 0.65 + 0.35 * rnd(n);
    const place = { depth, n, x: rnd(n + 0.1) * W, y: rnd(n + 0.2) * H };
    if (i % 3 === 0) return { ...place, pic: blur, r: 9 + 5 * depth, alpha: 0.13 * strength };
    const r = 3 + 7 * depth;
    const pic = sprite(r + 1, k * 2, (c) => {
      const kind = (i >> 1) % ARMS.length;
      const line = 0.6 + r * 0.07;
      if (light) crystal(c, r, kind, `rgb(${shade} / 0.45)`, line + 0.8);
      crystal(c, r, kind, `rgb(${ink})`, line);
    });
    return { ...place, pic, r: r + 1, alpha: 0.4 * strength };
  });

  const px = devicePixelRatio;
  const unit = k / px; // CSS px per layout px
  const win = ctx.canvas.parentElement!;
  const radii = new WeakMap<Element, number>();
  let seen: ReturnType<typeof occupied> = { boxes: [], area: new Path2D() };
  let look = -1;
  const lie = lying(ctx, k, light, still, melt);
  return (t) => {
    // often enough to follow scrolling and page changes (0.4 ms)
    if (!still && Math.abs(t - look) >= 0.2) {
      look = t;
      seen = occupied(win, radii);
    }
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.globalAlpha = 1;
    ctx.clearRect(0, 0, ctx.canvas.width, ctx.canvas.height);
    sheets.forEach(({ fill, depth }, s) => {
      const { x, y } = move(t, depth, s);
      fill.setTransform(new DOMMatrix([k / fine, 0, 0, k / fine, x * k, y * k]));
      ctx.fillStyle = fill;
      ctx.fillRect(0, 0, ctx.canvas.width, ctx.canvas.height);
    });
    ctx.setTransform(px, 0, 0, px, 0, 0);
    ctx.globalCompositeOperation = "destination-out";
    ctx.fillStyle = "#000";
    ctx.globalAlpha = 0.85;
    ctx.fill(seen.area);
    ctx.globalCompositeOperation = "source-over";
    for (const f of near) {
      const moved = move(t, f.depth, f.n);
      const x = (wrap(f.x + moved.x, W) - EDGE) * unit;
      const y = (wrap(f.y + moved.y, H) - EDGE) * unit;
      // the large ones fade out before they reach it, instead of being cut at its edge
      let gap = 40;
      for (const b of seen.boxes)
        gap = Math.min(gap, Math.max(b.left - x, x - b.right, b.top - y, y - b.bottom, 0));
      ctx.globalAlpha = f.alpha * Math.min(1, Math.max(0.15, (gap - f.r * 0.5) / 14));
      ctx.setTransform(k, 0, 0, k, x * px, y * px);
      ctx.rotate(t * (rnd(f.n + 0.3) - 0.5) * 0.6);
      ctx.drawImage(f.pic.el, -f.r, -f.r, 2 * f.r, 2 * f.r);
    }
    lie(t);
  };
};
