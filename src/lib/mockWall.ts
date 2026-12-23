import type { AccountView, Wall, WallClient } from "@/lib/ipc";

/** Browser dev and tests: clients of the wall (`?wall=6`, `&note=permission`, `&blind=wayland`). */
export const mockWall: Wall & { calls: string[] } = {
  clients: [],
  rate: 15,
  note: null,
  calls: [],
};

export const wallClient = (i: number, a?: AccountView): WallClient => ({
  pid: 5000 + i,
  accountId: a?.id ?? null,
  width: 1280,
  height: 720,
  front: i === 0,
  quiet: i > 0 && i % 2 === 0,
  picture: false,
  blind: null,
});

export function mockWallCall(cmd: string, args: unknown): unknown {
  mockWall.calls.push(cmd);
  const { pid, width } = (args ?? {}) as { pid: number; width: number };
  if (cmd === "wall_list") {
    const { clients, rate, note } = mockWall;
    return structuredClone({ clients, rate, note });
  }
  if (cmd === "wall_front") for (const c of mockWall.clients) c.front = c.pid === pid;
  if (cmd === "wall_frame") return draw(pid, width);
}

/** A game that never was: a hill, a sun, a few blocks on the move. */
async function draw(pid: number, w: number): Promise<ArrayBuffer> {
  if (typeof OffscreenCanvas === "undefined") return new ArrayBuffer(0);
  const h = Math.round((w * 9) / 16);
  const c = new OffscreenCanvas(w, h);
  const g = c.getContext("2d")!;
  const t = performance.now() / 1000 + pid * 7;
  const hue = (pid * 67) % 360;
  const sky = g.createLinearGradient(0, 0, 0, h);
  sky.addColorStop(0, `hsl(${hue} 55% 42%)`);
  sky.addColorStop(1, `hsl(${(hue + 40) % 360} 70% 74%)`);
  g.fillStyle = sky;
  g.fillRect(0, 0, w, h);
  g.fillStyle = "rgb(255 250 225 / 0.9)";
  g.fillRect(w * 0.72, h * 0.12, h * 0.13, h * 0.13);
  for (let layer = 0; layer < 3; layer++) {
    g.fillStyle = `hsl(${(hue + 150) % 360} ${28 + layer * 8}% ${44 - layer * 11}%)`;
    for (let x = -1; x < 14; x++) {
      const at = x - ((t * (0.15 + layer * 0.25)) % 1);
      const k = Math.floor(t * (0.15 + layer * 0.25)) + x;
      const top = 0.5 + layer * 0.14 - ((Math.sin(k * 2.7 + layer * 5) + 1) / 2) * 0.14;
      g.fillRect((at * w) / 12, h * top, w / 12 + 1, h);
    }
  }
  const [x, y, s] = [w * 0.46, h * 0.6 + Math.abs(Math.sin(t * 3)) * -h * 0.05, h * 0.07];
  g.fillStyle = `hsl(${(hue + 200) % 360} 65% 52%)`;
  g.fillRect(x, y, s * 1.5, s * 1.6);
  g.fillStyle = "#f2c14e";
  g.fillRect(x + s * 0.25, y - s, s, s);
  const jpeg = await c.convertToBlob({ type: "image/jpeg", quality: 0.8 });
  return jpeg.arrayBuffer();
}
