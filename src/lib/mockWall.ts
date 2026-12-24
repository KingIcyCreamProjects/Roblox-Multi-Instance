import type { AccountView, Wall, WallClient } from "@/lib/ipc";

/** Browser dev and tests: clients of the wall (`?wall=6`, `&note=permission`, `&blind=wayland`). */
export const mockWall: Wall & { calls: string[]; frame?: () => ArrayBuffer } = {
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
  if (cmd === "wall_frame") return mockWall.frame?.() ?? draw(pid, width);
}

/** Real games, filmed on a Mac: the wall in the browser looks like the wall in RMI. */
const STILLS = Object.values(
  import.meta.glob<string>("./wallStills/*.webp", {
    eager: true,
    query: "?url",
    import: "default",
  }),
);

/** One of them, drifting a little, so a picture that stands still shows. */
async function draw(pid: number, w: number): Promise<ArrayBuffer> {
  if (typeof OffscreenCanvas === "undefined") return new ArrayBuffer(0);
  const still = await fetch(STILLS[(pid - 5000) % STILLS.length]!);
  const game = await createImageBitmap(await still.blob());
  const h = Math.round((w * 9) / 16);
  const c = new OffscreenCanvas(w, h);
  const grow = 0.05 + 0.05 * Math.sin(performance.now() / 2000 + pid);
  c.getContext("2d")!.drawImage(game, -w * grow, -h * grow, w * (1 + 2 * grow), h * (1 + 2 * grow));
  const jpeg = await c.convertToBlob({ type: "image/jpeg", quality: 0.8 });
  return jpeg.arrayBuffer();
}
