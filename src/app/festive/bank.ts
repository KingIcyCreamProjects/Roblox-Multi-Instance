import { rnd, sprite, type Paint } from "./sprite";

// The snow that lies on every box (.glass-panel): it gets deeper while the app is open and the cursor
// shovels it. Lengths are px at 100% UI scale. snow.ts draws it last, on its own canvas and in its
// own frames, so it costs no frame of its own.

/** px between two columns of snow. */
const STEP = 3;
/** Deepest snow, px: as the day starts, and after FULL_MS with the app open. */
const THIN = 3.2;
const DEEP = 10.5;
const FULL_MS = 2 * 3_600_000;
/** A shoveled spot is as deep as the rest again after this long. */
const REFILL_MS = 15 * 60_000;
const GROW_MS = 10_000;
/** Snow lies no steeper than this, px per column. */
const SLOPE = 1.5;
/** The heap the shovel pushes: this high and this many columns long, the rest falls off. */
const HEAP = 16;
const REACH = 13;
/** Room in the picture above the box and at both ends. */
const ROOM = 22;
const SIDE = 6;

type Bank = {
  /** Snow on each column, px. */
  h: Float32Array;
  /** How deep each column gets, 0 to 1. */
  rest: Float32Array;
  /** How far the round corner falls away under it. */
  drop: Float32Array;
  key: string;
  /** Where it lies: the box in CSS px. */
  x: number;
  y: number;
  /** When its box came up, and when it last grew, ms. */
  born: number;
  grown: number;
  /** The shovel's last frame in it, ms: from then on it slides until it lies. */
  dug: number;
  /** Pushed over the edge and not falling yet, px². */
  over: number;
  pic: HTMLCanvasElement;
  /** The picture is not what lies there any more. */
  stale: boolean;
};
type Clump = { x: number; y: number; vx: number; vy: number; r: number; age: number; kind: number };

/** Banks by the size and place of their box, so the same page finds its snow as it left it. */
const banks = new Map<string, Bank>();
let byBox = new WeakMap<Element, Bank>();
let clumps: Clump[] = [];
let meltWas = 0;

let open: { day: string; ms: number; at: number } | undefined;
/** 0 to 1: how much has fallen since the app opened today. Every day starts over. */
export function fallen(now = new Date()) {
  const day = now.toDateString();
  try {
    if (!open) {
      const [d = "", ms] = (localStorage.getItem("rmi.snowfall") ?? "").split("|");
      open = { day: d, ms: Number(ms) || 0, at: +now };
    }
    open.ms = open.day === day ? open.ms + Math.max(0, +now - open.at) : 0;
    open.day = day;
    open.at = +now;
    localStorage.setItem("rmi.snowfall", `${day}|${Math.round(open.ms)}`);
  } catch {
    /* storage unavailable: thin again after a restart, nothing else */
  }
  return Math.min(1, (open?.ms ?? 0) / FULL_MS);
}

/** The bare box: drifts of different depth, and nothing where the round ends get too steep. */
export function lay(width: number, radius: number) {
  const n = Math.floor(width / STEP) + 1;
  const seed = 6.283 * rnd(width);
  const drop = new Float32Array(n);
  const rest = drop.map((_, i) => {
    const end = Math.min(i, n - 1 - i) * STEP;
    const in_ = Math.max(0, radius - end);
    drop[i] = radius - Math.sqrt(radius * radius - in_ * in_);
    const edge = Math.min(1, Math.max(0, (end - 0.5 * radius) / (0.8 * radius + 8)));
    const x = i * STEP;
    const drift =
      0.5 * Math.sin(x / 47 + seed) + 0.3 * Math.sin(x / 113) + 0.2 * Math.sin(x / 19 + 2 * seed);
    return edge * (2 - edge) * (0.7 + 0.3 * drift);
  });
  return { drop, rest, h: new Float32Array(n) };
}

/** Clears column `at` and pushes its snow on towards `dir` as a heap at most `top` high. Returns what
 * went over the edge: past the end of the box, or more than the heap holds. */
export function push(
  { h, drop }: Pick<Bank, "h" | "drop">,
  at: number,
  dir: 1 | -1,
  top = HEAP,
): number {
  let load = h[at] ?? 0;
  h[at] = 0;
  for (let j = 1; ; j++) {
    const i = at + j * dir;
    if (load <= 0) return 0;
    if (h[i] === undefined) return load;
    h[i]! += load;
    // what lies too steep towards the next column, or too high for a round heap, slides on to it
    const most = top * (0.65 + 0.35 * Math.sin((Math.PI * Math.min(j, REACH)) / REACH));
    const next = h[i + dir] === undefined ? -Infinity : h[i + dir]! - drop[i + dir]!;
    const steep = (h[i]! - drop[i]! - next - SLOPE) / 2;
    load = Math.min(h[i]!, Math.max(0, steep, h[i]! - most));
    h[i]! -= load;
    if (j >= REACH && h[i]! >= most - 0.5) return load;
  }
}

/** Lets a bank that was cut into slide until it lies. The round ends are too steep for any. */
function slide({ h, rest, drop }: Bank) {
  for (const dir of [1, -1])
    for (let j = 1; j < h.length; j++) {
      const i = dir > 0 ? j - 1 : h.length - j;
      const steep = h[i]! - drop[i]! - (h[i + dir]! - drop[i + dir]!) - SLOPE;
      if (steep <= 0) continue;
      const off = Math.min(h[i]!, steep / 2);
      h[i]! -= off;
      h[i + dir]! += off;
    }
  h.forEach((v, i) => rest[i] || (h[i] = v / 2));
}

/** Snow falls, shoveled spots fill up, and heaps left lying settle: all at one slow pace. */
function grow(b: Bank, depth: number, now: number) {
  const by = (Math.max(depth, THIN) * (now - b.grown)) / REFILL_MS;
  b.grown = now;
  b.h.forEach((h, i) => {
    b.h[i] = h + Math.max(-by, Math.min(by, b.rest[i]! * depth - h));
  });
  b.stale = true;
}

/** The snow of `el`: as it was, stretched along with a box that changed size, or fresh. */
function find(el: HTMLElement, unit: number, now: number, depth: number) {
  const key = `${el.offsetWidth} ${el.offsetHeight} ${el.offsetTop}`;
  const old = byBox.get(el);
  if (old?.key === key) return old;
  let b = banks.get(key);
  if (!b) {
    const [w, hgt] = [el.offsetWidth / unit, el.offsetHeight / unit];
    const radius = Math.min(parseFloat(getComputedStyle(el).borderRadius) / unit || 0, hgt / 2);
    b = {
      ...lay(w, radius),
      ...{ key, x: 0, y: 0, born: 0, grown: now, dug: 0, over: 0 },
      ...{ pic: document.createElement("canvas"), stale: true },
    };
    const { h, rest } = b;
    h.forEach((_, i) => {
      const j = Math.round((i / h.length) * (old?.h.length ?? 0));
      const share = old && old.rest[j]! > 0.1 ? old.h[j]! / (old.rest[j]! * depth) : 1;
      h[i] = rest[i]! * depth * Math.min(share, 1.5);
    });
    // the sizes a window was dragged through, or had before
    if (old) banks.delete(old.key);
    if (banks.size > 12) banks.delete(banks.keys().next().value!);
    banks.set(key, b);
  }
  b.born = old ? old.born : now;
  byBox.set(el, b);
  return b;
}

/** The snow as a picture: white on top, blue in its own shade below, with a soft lip over the edge. */
function draw({ h, drop, pic }: Bank, k: number, light: boolean) {
  const w = Math.ceil(((h.length - 1) * STEP + 2 * SIDE) * k);
  const c = pic.getContext("2d")!;
  if (pic.width !== w) {
    pic.width = w;
    pic.height = Math.ceil((ROOM + drop[0]! + 4) * k);
  }
  c.setTransform(k, 0, 0, k, SIDE * k, ROOM * k);
  c.clearRect(-SIDE, -ROOM, w, pic.height);
  const shade = c.createLinearGradient(0, -7, 0, 2);
  shade.addColorStop(0, "#fff");
  shade.addColorStop(0.55, light ? "#e3ebf8" : "#eaf0fb");
  shade.addColorStop(1, light ? "#8fa6cf" : "#a9bbdc");
  c.fillStyle = shade;
  const last = h.length - 1;
  const top = (i: number) => drop[i]! - h[i]!;
  const under = (i: number) =>
    drop[i]! + Math.min(1.6, h[i]! * 0.3) * (0.7 + 0.3 * Math.sin(i / 2.3) * Math.sin(i / 7));
  // smooth: every column is the bend between two halfway points
  const line = (y: (i: number) => number, from: number, to: number) => {
    const d = Math.sign(to - from);
    for (let i = from; i !== to; i += d)
      c.quadraticCurveTo(i * STEP, y(i), (i + d / 2) * STEP, (y(i) + y(i + d)) / 2);
  };
  c.beginPath();
  c.moveTo(0, top(0));
  line(top, 0, last);
  c.lineTo(last * STEP, under(last));
  line(under, last, 0);
  c.fill();
}

/** The cursor: where the shovel was in the last frame, and where it is now (CSS px). */
let was = { x: 0, y: 0 };
let is = was;
let moved = 0;
/** A cursor on the move. Says whether it is near any snow (roughly: the UI scale goes up to 2). */
export function shovel({ clientX: x, clientY: y, timeStamp }: PointerEvent) {
  is = { x, y };
  if (timeStamp - moved > 200) was = is; // it rested, or came back into the window somewhere else
  moved = timeStamp;
  let near = false;
  banks.forEach((b) => {
    near ||= Math.abs(y - b.y) < 40 && x > b.x - 20 && x < b.x + b.h.length * STEP * 2 + 20;
  });
  return near;
}

/** Runs the shovel along its way through `b`. */
function dig(b: Bank, unit: number, still: boolean, now: number, dt: number) {
  const dx = (is.x - was.x) / unit;
  const dy = (is.y - was.y) / unit;
  const last = b.h.length - 1;
  const top = Math.min(HEAP, b.y / unit - 1);
  // across: nothing to push along, it cuts a gap and shoves half to each side
  const across = Math.abs(dy) > 2 * Math.abs(dx);
  const steps = Math.ceil(Math.max(Math.abs(dx) / STEP, Math.abs(dy) / 3));
  for (let s = 1; s <= steps; s++) {
    const x = (was.x - b.x) / unit + (dx * s) / steps;
    const y = (was.y - b.y) / unit + (dy * s) / steps;
    const at = Math.round(x / STEP);
    if (at < 0 || at > last || b.h[at]! < 0.3) continue; // bare already
    if (y > b.drop[at]! + 6 || y < b.drop[at]! - b.h[at]! - 3) continue; // over it, or under it
    b.dug = now;
    b.stale = true;
    if (still) b.h.fill(0, Math.max(0, at - 3), at + 4);
    else if (across) {
      for (const i of [0, 1, 2]) push(b, at + i, 1, top);
      for (const i of [1, 2]) push(b, at - i, -1, top);
    } else {
      const dir = dx > 0 ? 1 : -1;
      b.over += push(b, at, dir, top);
      if (b.over > 14) b.over = shed(b, at + dir * REACH, unit, dx / (dt || 1));
    }
  }
}

/** Snow that went over the edge at `speed` (px a second) comes down in clumps. Returns what is still
 * too little for one. */
function shed(b: Bank, at: number, unit: number, speed: number) {
  const fast = Math.max(-500, Math.min(500, speed));
  let left = b.over;
  const i = Math.min(b.h.length - 1, Math.max(0, at));
  while (left > 14 && clumps.length < 60) {
    const r = Math.min(1.4 + 4.6 * Math.random() ** 1.6, Math.sqrt(left / 3.1));
    left -= 3.1 * r * r + 6;
    clumps.push({
      x: b.x / unit + i * STEP + (Math.random() - 0.5) * 16,
      y: b.y / unit + b.drop[i]! - 3 - 6 * Math.random(),
      vx: (0.25 + 0.35 * Math.random()) * fast,
      vy: -20 - 70 * Math.random(),
      r,
      age: 0,
      kind: Math.floor(3 * Math.random()),
    });
  }
  return clumps.length < 60 ? Math.max(0, left) : 0; // too many at once: the rest is powder
}

/** Lumps of snow: a few soft balls stuck together. */
const lump = (kind: number, k: number) =>
  sprite(8, k, (c) => {
    for (let i = 0; i < 4; i++) {
      const [x, y] = [(rnd(kind * 9 + i) - 0.5) * 5, (rnd(kind * 9 + i + 0.5) - 0.5) * 4];
      const g = c.createRadialGradient(x, y - 1, 0, x, y, 5.4);
      g.addColorStop(0, "rgb(255 255 255 / 0.95)");
      g.addColorStop(0.45, "rgb(240 245 253 / 0.6)");
      g.addColorStop(1, "rgb(205 217 238 / 0)");
      c.fillStyle = g;
      c.fillRect(-8, -8, 16, 16);
    }
  });

/** Draws the lying snow over the frame. `k`: device pixels per px at 100% UI scale. `melt`: how much
 * of the season is gone, 0 to 1. `still` (reduced motion): it lies there, and is gone where the
 * cursor went. */
export function lying(
  ctx: CanvasRenderingContext2D,
  k: number,
  light: boolean,
  still: boolean,
  melt: number,
): Paint {
  const dpr = devicePixelRatio;
  const unit = k / dpr;
  const boxes = ctx.canvas.parentElement!.getElementsByClassName("glass-panel");
  const lumps = [0, 1, 2].map((kind) => lump(kind, k));
  // another theme or scale: the same snow in another picture. Another day of the season: fresh snow
  banks.forEach((b) => (b.stale = true));
  if (melt !== meltWas) {
    banks.clear();
    byBox = new WeakMap();
    meltWas = melt;
  }
  let depth = 0;
  let looked = -Infinity;
  let last = 0;
  return (t) => {
    const now = performance.now();
    const dt = Math.min(0.1, Math.max(0, t - last));
    last = t;
    if (now - looked > GROW_MS) {
      looked = now;
      depth = (THIN + (DEEP - THIN) * fallen()) * (1 - melt);
    }
    // behind the snow they fell from
    clumps = clumps.filter((c) => (c.age += dt) < 1);
    for (const c of clumps) {
      c.vy += 640 * dt;
      c.x += c.vx * dt;
      c.y += c.vy * dt;
      ctx.setTransform(k, 0, 0, k, c.x * k, c.y * k);
      ctx.globalAlpha = Math.min(1, 1.6 * (1 - c.age));
      const r = c.r * (2 - 0.6 * c.age);
      ctx.drawImage(lumps[c.kind]!.el, -r, -r, 2 * r, 2 * r);
    }
    for (const el of boxes as HTMLCollectionOf<HTMLElement>) {
      const { left, top, width } = el.getBoundingClientRect();
      if (!width) continue;
      const b = find(el, unit, now, depth);
      b.x = left;
      b.y = top;
      if (now - b.grown > GROW_MS) grow(b, depth, now);
      dig(b, unit, still, now, dt);
      // not yet while the shovel holds up the heap
      if (now > b.dug && now - b.dug < 600 && !still) {
        slide(b);
        b.stale = true;
      }
      if (b.stale) draw(b, k, light);
      b.stale = false;
      ctx.globalAlpha = still ? 1 : Math.min(1, (now - b.born) / 240); // as its page fades in
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      // on whole pixels, or it blurs
      ctx.drawImage(b.pic, Math.round(left * dpr - SIDE * k), Math.round(top * dpr - ROOM * k));
    }
    was = is;
  };
}
