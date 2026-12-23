import { rnd, spot, sprite, type Scene } from "./sprite";

/** Per bulb colour: the lit centre, the glass, its dark edge, and the light it throws. */
const COLOURS = [
  { core: "#ff9a9a", body: "#ff1736", edge: "#b00020", glow: "255 28 58" },
  { core: "#ffe98a", body: "#ffb400", edge: "#d06a00", glow: "255 172 20" },
  { core: "#9dffbf", body: "#00dc5a", edge: "#00803a", glow: "0 226 96" },
  { core: "#a6dcff", body: "#1488ff", edge: "#0a41c4", glow: "34 138 255" },
  { core: "#ffb3f0", body: "#ff2fc0", edge: "#a80a86", glow: "255 56 198" },
];
type Colour = (typeof COLOURS)[0];
type Ctx = CanvasRenderingContext2D;
const GLOW = 34;
/** Height of the hooks in the canvas (room for the glow above). They sit just under the buttons of the
 * title bar and the first control of a page starts 24 below them, so sag + bulb stay under 24. */
const TOP = 26;

/** A bulb hanging from (0, 0): 11 wide, 17 long with its socket. */
function bulb(c: Ctx, { core, body, edge }: Colour, lit: boolean) {
  c.beginPath();
  c.moveTo(-2.3, 3.6);
  c.bezierCurveTo(-5.9, 5.4, -6.4, 9.6, -3.9, 13);
  c.bezierCurveTo(-2.6, 14.8, -1.5, 16.6, 0, 16.6);
  c.bezierCurveTo(1.5, 16.6, 2.6, 14.8, 3.9, 13);
  c.bezierCurveTo(6.4, 9.6, 5.9, 5.4, 2.3, 3.6);
  c.closePath();
  const g = c.createRadialGradient(0, 8.8, 0, 0, 9.2, 8);
  if (lit) {
    g.addColorStop(0, "#fff");
    g.addColorStop(0.16, core);
    g.addColorStop(0.5, body);
    g.addColorStop(0.8, body);
    g.addColorStop(1, edge);
  } else {
    g.addColorStop(0, body);
    g.addColorStop(1, edge);
  }
  c.fillStyle = g;
  c.fill();
  // a window mirrored in the glass, and the light that runs round its far side
  c.beginPath();
  c.ellipse(-2.7, 7.4, 0.8, 2.1, 0.35, 0, 7);
  c.fillStyle = `rgb(255 255 255 / ${lit ? 0.95 : 0.55})`;
  c.fill();
  c.beginPath();
  c.arc(0, 9.4, 4.2, 0.1, 1.2);
  c.lineWidth = 0.7;
  c.lineCap = "round";
  c.strokeStyle = `rgb(255 255 255 / ${lit ? 0.5 : 0.25})`;
  c.stroke();
  // the ribbed green socket, and the brass thread that shows under it
  c.fillStyle = "#e9c46a";
  c.fillRect(-2.2, 2.9, 4.4, 1.3);
  const cap = c.createLinearGradient(-2.9, 0, 2.9, 0);
  cap.addColorStop(0, "#0b4a2c");
  cap.addColorStop(0.35, "#3fae74");
  cap.addColorStop(1, "#083820");
  c.fillStyle = cap;
  c.beginPath();
  c.roundRect(-2.8, -1.4, 5.6, 4.6, 1.2);
  c.fill();
  c.fillStyle = "rgb(0 0 0 / 0.28)";
  for (const y of [0.1, 1.5]) c.fillRect(-2.8, y, 5.6, 0.5);
}

/** A sprig of fir with two berries over each hook. */
function sprig(c: Ctx) {
  c.lineCap = "round";
  for (const side of [-1, 1])
    for (let i = 0; i < 7; i++) {
      const x = side * (1 + i * 1.25);
      const y = 0.4 + i * 0.28;
      for (const up of [-1, 1]) {
        c.beginPath();
        c.moveTo(x, y);
        c.lineTo(x + side * 2.3, y + up * (3 - i * 0.24));
        c.lineWidth = 0.95;
        c.strokeStyle = (i + (up > 0 ? 1 : 0)) % 2 ? "#1f8a52" : "#49bd80";
        c.stroke();
      }
    }
  for (const [x, y] of [
    [-1.5, 0.9],
    [1.5, -0.3],
  ] as const) {
    const g = c.createRadialGradient(x - 0.6, y - 0.6, 0, x, y, 2);
    g.addColorStop(0, "#ff9aa2");
    g.addColorStop(0.4, "#f0193a");
    g.addColorStop(1, "#97051d");
    c.fillStyle = g;
    c.beginPath();
    c.arc(x, y, 1.9, 0, 7);
    c.fill();
  }
}

/** One string across the whole width: uneven swags between hooks, every bulb a little different. It
 * hangs in a light draught that wanders along it: the wire gives, and the bulbs swing after it. As the
 * season melts more of them are out, always the same ones first. */
export const lights: Scene = (ctx, w, h, k, light, still, melt) => {
  const looks = COLOURS.map((c) => ({
    on: sprite(18, k * 2, (s) => bulb(s, c, true)),
    off: sprite(18, k * 2, (s) => bulb(s, c, false)),
    dead: sprite(18, k * 2, (s) => {
      s.filter = "brightness(0.5) saturate(0.7)";
      bulb(s, c, false);
    }),
    glow: sprite(GLOW, k, (s) =>
      spot(s, GLOW, c.glow, [
        [0, 0.85],
        [0.18, 0.52],
        [0.42, 0.2],
        [0.72, 0.05],
        [1, 0],
      ]),
    ),
  }));
  const fir = sprite(13, k * 2, sprig);
  const swags: { x: number; y: number; span: number; end: number; sag: number }[] = [];
  const bulbs: {
    swag: number;
    /** 0 to 1 along its swag */
    u: number;
    tilt: number;
    size: number;
    look: (typeof looks)[0];
    out: boolean;
    beat: number;
    phase: number;
  }[] = [];
  let x = -60;
  let y = TOP;
  let next = 14; // to the next bulb, along x
  for (let i = 0; x < w; i++) {
    const span = 120 + 170 * rnd(i + 0.4);
    const end = TOP + 1.5 * rnd(i + 0.5);
    swags.push({ x, y, span, end, sag: 2 + span * 0.019 });
    for (; next < span; next += 31 + 13 * rnd(bulbs.length + 0.3)) {
      const n = bulbs.length;
      bulbs.push({
        swag: i,
        u: next / span,
        tilt: (rnd(n + 0.7) - 0.5) * 0.3,
        size: 0.86 + 0.13 * rnd(n + 0.9),
        look: looks[n % looks.length]!,
        out: (n * 0.618) % 1 < melt, // spread along the string, about as many more each day
        beat: 6.283 / (5 + 6 * rnd(n + 0.1)),
        phase: 6.283 * rnd(n + 0.2),
      });
    }
    next -= span;
    x += span;
    y = end;
  }
  const stamp = ({ el, r }: { el: HTMLCanvasElement; r: number }) =>
    ctx.drawImage(el, -r, -r, 2 * r, 2 * r);

  return (t) => {
    ctx.setTransform(k, 0, 0, k, 0, 0);
    ctx.clearRect(0, 0, w, h);
    // how hard the draught pushes at `at` (px along the string), -1 to 1
    const push = (at: number) =>
      still ? 0 : 0.65 * Math.sin(t * 1.15 - at * 0.0075) + 0.35 * Math.sin(t * 0.7 + at * 0.004);
    const wire = new Path2D();
    wire.moveTo(-60, TOP);
    // each swag's lowest point moves with the push, and rises a hair as it does
    const low = swags.map((s) => {
      const p = push(s.x + s.span / 2);
      const mid = { x: s.x + s.span / 2 + 5 * p, y: (s.y + s.end) / 2 + 2 * (s.sag - 0.5 * p * p) };
      wire.quadraticCurveTo(mid.x, mid.y, s.x + s.span, s.end);
      return mid;
    });
    const hung = bulbs.map((b) => {
      const { x, y, span, end } = swags[b.swag]!;
      const mid = low[b.swag]!;
      const { u } = b;
      const v = 1 - u;
      const at = v * v * x + 2 * u * v * mid.x + u * u * (x + span);
      return {
        ...b,
        x: at,
        y: v * v * y + 2 * u * v * mid.y + u * u * end,
        // along the wire, its own lean, and the swing: a beat behind the wire, lighter bulbs more
        turn: (2 * (v * (mid.y - y) + u * (end - mid.y))) / span + b.tilt - 0.2 * push(at + 70),
        // its own slow beat: on most of the time, dimmed for a moment now and then
        lit: b.out
          ? 0
          : still
            ? 1
            : 0.25 + 0.75 * Math.min(1, Math.max(0, 2 * Math.sin(t * b.beat + b.phase) + 2)),
      };
    });
    for (const b of hung) {
      if (b.out) continue;
      ctx.setTransform(k, 0, 0, k, b.x * k, (b.y + 9) * k);
      ctx.globalAlpha = b.lit;
      stamp(b.look.glow);
    }
    ctx.globalAlpha = 1;
    // two green strands twisted together: a dark cord with the lit side of each turn on it
    ctx.setTransform(k, 0, 0, k, 0, 0);
    ctx.lineWidth = 2.2;
    ctx.strokeStyle = light ? "#17653b" : "#1d7a4c";
    ctx.stroke(wire);
    ctx.lineWidth = 1.1;
    ctx.setLineDash([3.4, 1.7]);
    ctx.strokeStyle = light ? "#4aa877" : "#55c08c";
    ctx.stroke(wire);
    ctx.setLineDash([]);
    for (const b of hung) {
      ctx.setTransform(k, 0, 0, k, b.x * k, b.y * k);
      ctx.rotate(b.turn);
      ctx.scale(b.size, b.size);
      // fully lit, as most of them are, it hides the dark one under it
      if (b.lit < 1) stamp(b.out ? b.look.dead : b.look.off);
      if (b.out) continue;
      ctx.globalAlpha = b.lit;
      stamp(b.look.on);
      ctx.globalAlpha = 1;
    }
    for (const s of swags) {
      ctx.setTransform(k, 0, 0, k, (s.x + s.span) * k, s.end * k);
      stamp(fir);
    }
  };
};
