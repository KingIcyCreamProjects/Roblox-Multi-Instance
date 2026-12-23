// Servers tab logic: pure filter/sort plus the streaming hooks (servers://page, servers://find).
import { useCallback, useEffect, useRef, useState } from "react";
import {
  call,
  errMessage,
  inTauri,
  onEvent,
  type FindProgress,
  type Region,
  type ServerKind,
  type ServerRow,
  type ServersPage,
} from "@/lib/ipc";
import { logError } from "@/lib/report";

export type Filters = {
  hideFull: boolean;
  hideEmpty: boolean;
  min: number | null;
  max: number | null;
  region: string;
};
export const noFilters: Filters = {
  hideFull: false,
  hideEmpty: false,
  min: null,
  max: null,
  region: "",
};

export type SortKey = "players" | "ping" | "fps" | "region" | "kind" | "jobId";
export type Sort = { key: SortKey; dir: "asc" | "desc" } | null;
export type Regions = Record<string, Region | undefined>;

/** A region filter only keeps rows whose region is loaded and matches. */
export function filterRows(rows: ServerRow[], f: Filters, regions: Regions): ServerRow[] {
  const q = f.region.trim().toLowerCase();
  if (!f.hideFull && !f.hideEmpty && f.min === null && f.max === null && !q) return rows;
  return rows.filter(
    (r) =>
      !(f.hideFull && r.playing >= r.maxPlayers) &&
      !(f.hideEmpty && r.playing === 0) &&
      (f.min === null || r.playing >= f.min) &&
      (f.max === null || r.playing <= f.max) &&
      (!q || !!regions[r.jobId]?.label.toLowerCase().includes(q)),
  );
}

/** Stable sort; unknown values (no ping, region not loaded) always sort last. */
export function sortRows(rows: ServerRow[], s: Sort, regions: Regions): ServerRow[] {
  if (!s) return rows;
  const m = s.dir === "asc" ? 1 : -1;
  switch (s.key) {
    case "players":
      return [...rows].sort((a, b) => (a.playing - b.playing) * m);
    case "ping":
      return [...rows].sort((a, b) => {
        const x = a.ping;
        const y = b.ping;
        if (x === y) return 0;
        if (x === null) return 1;
        if (y === null) return -1;
        return (x - y) * m;
      });
    case "fps":
      return [...rows].sort((a, b) => {
        const x = a.fps;
        const y = b.fps;
        if (x === y) return 0;
        if (x === null) return 1;
        if (y === null) return -1;
        return (x - y) * m;
      });
    case "kind":
      return [...rows].sort((a, b) => (a.kind === b.kind ? 0 : a.kind < b.kind ? -m : m));
    case "jobId":
      return [...rows].sort((a, b) => (a.jobId === b.jobId ? 0 : a.jobId < b.jobId ? -m : m));
    case "region": {
      const keyed = rows.map((r) => [r, regions[r.jobId]?.label ?? null] as const);
      keyed.sort((a, b) => {
        const x = a[1];
        const y = b[1];
        if (x === y) return 0;
        if (x === null) return 1;
        if (y === null) return -1;
        return x < y ? -m : m;
      });
      return keyed.map((k) => k[0]);
    }
  }
}

/** Next sort when a header is clicked: desc → asc → off for numbers, asc → desc → off for text. */
export function nextSort(cur: Sort, key: SortKey): Sort {
  const first = key === "region" || key === "kind" || key === "jobId" ? "asc" : "desc";
  if (cur?.key !== key) return { key, dir: first };
  return cur.dir === first ? { key, dir: first === "asc" ? "desc" : "asc" } : null;
}

type StreamEvent = { streamId: string; done: boolean; error: string | null };

/** One backend stream at a time: buffers events that beat the streamId reply, stops on unmount. */
function useStream<E extends StreamEvent>(event: string, onData: (e: E) => void) {
  const id = useRef<string | null>(null);
  const early = useRef<E[] | null>(null);
  const run = useRef(0);
  const cb = useRef(onData);
  cb.current = onData;
  const ready = useRef<Promise<unknown>>(Promise.resolve());
  const isReady = useRef(!inTauri);

  const deliver = useCallback((e: E) => {
    if (e.streamId !== id.current) return;
    if (e.done || e.error) id.current = null;
    cb.current(e);
  }, []);
  useEffect(() => {
    isReady.current = !inTauri;
    const off = onEvent<E>(event, (e) => (early.current ? void early.current.push(e) : deliver(e)));
    ready.current = off.ready;
    if (inTauri) void off.ready.finally(() => (isReady.current = true));
    return off;
  }, [event, deliver]);

  const stop = useCallback(() => {
    run.current += 1;
    early.current = null;
    const s = id.current;
    id.current = null;
    if (s) call("servers_stop", { streamId: s }).catch((e) => logError(String(e)));
  }, []);

  const start = useCallback(
    async (open: () => Promise<{ streamId: string }>) => {
      stop();
      const my = run.current;
      early.current = [];
      try {
        // Wait for Tauri's async listen() registration before opening the stream so a fast
        // done:true event can never slip past unattached listeners and hang streaming:true.
        if (!isReady.current) {
          await ready.current;
          if (my !== run.current) return;
        }
        const { streamId } = await open();
        if (my !== run.current) {
          void call("servers_stop", { streamId }).catch((e) => logError(String(e)));
          return;
        }
        id.current = streamId;
        const q = early.current ?? [];
        early.current = null;
        q.forEach(deliver);
      } catch (e) {
        if (my !== run.current) return;
        early.current = null;
        throw e;
      }
    },
    [stop, deliver],
  );

  useEffect(() => stop, [stop]);
  return { start, stop };
}

/** ponytail: hard cap so a huge place cannot exhaust memory; the stream stops at the cap.
 * Same as Rust's MAX_PAGES (100 pages of 100 = 10k); raise both together. */
export const MAX_ROWS = 10_000;

export type ListState = {
  /** shared buffer, appended in place; `version` changes whenever it grows */
  rows: ServerRow[];
  version: number;
  pages: number;
  streaming: boolean;
  /** ended early (Stop, row cap, cancelled in Rust): the list is partial */
  stopped: boolean;
  error: string | null;
};
export const idle = (): ListState => ({
  rows: [],
  version: 0,
  pages: 0,
  streaming: false,
  stopped: false,
  error: null,
});

/** `from`: the list of an earlier visit to the page. */
export function useServerStream(from?: ListState) {
  const [st, setSt] = useState<ListState>(() => {
    if (!from) return idle();
    // its stream ended when the page closed
    return from.streaming ? { ...from, streaming: false, stopped: true } : from;
  });
  const buf = useRef<ServerRow[]>(st.rows);
  const seen = useRef<Set<string>>(undefined as never);
  seen.current ??= new Set(st.rows.map((r) => r.jobId));
  const closeRef = useRef<() => void>(() => {});
  const { start: open, stop: close } = useStream<ServersPage>("servers://page", (p) => {
    for (const r of p.rows) {
      if (buf.current.length >= MAX_ROWS) break;
      if (seen.current.has(r.jobId)) continue;
      seen.current.add(r.jobId);
      buf.current.push(r);
    }
    const capped = buf.current.length >= MAX_ROWS && !p.done;
    if (capped) closeRef.current();
    setSt((x) => ({
      rows: buf.current,
      version: x.version + 1,
      pages: p.stopped ? x.pages : p.page,
      streaming: !p.done && !p.error && !capped,
      stopped: p.stopped || capped,
      error: p.error,
    }));
  });
  closeRef.current = close;
  const start = useCallback(
    async (placeId: number, kind: ServerKind, accountId: string | null) => {
      buf.current = [];
      seen.current = new Set();
      setSt({ ...idle(), rows: buf.current, streaming: true });
      try {
        await open(() => call("servers_stream", { placeId, kind, accountId }));
      } catch (e) {
        setSt({ ...idle(), rows: buf.current, error: errMessage(e) });
      }
    },
    [open],
  );
  const stop = useCallback(() => {
    close();
    setSt((x) => (x.streaming ? { ...x, streaming: false, stopped: true } : x));
  }, [close]);
  const has = useCallback((jobId: string) => seen.current.has(jobId), []);
  return { ...st, state: st, start, stop, has };
}

/** One phase, so "running and done" can't both hold. A cancelled scan goes back to idle. */
type FindPhase = "idle" | "running" | "done";
type FindState = {
  /** place the search ran in; "Use this server" sends this, not the current input */
  placeId: number | null;
  phase: FindPhase;
  scanned: number;
  found: string | null;
  error: string | null;
};
const findIdle: FindState = { placeId: null, phase: "idle", scanned: 0, found: null, error: null };

export function useFindPlayer() {
  const [st, setSt] = useState(findIdle);
  const { start: open, stop: close } = useStream<FindProgress>("servers://find", (p) =>
    setSt((x) =>
      p.stopped
        ? findIdle
        : {
            placeId: x.placeId,
            phase: p.done || p.error ? "done" : "running",
            scanned: p.pagesScanned,
            found: p.found?.jobId ?? null,
            error: p.error,
          },
    ),
  );
  const start = useCallback(
    async (placeId: number, username: string, accountId: string) => {
      setSt({ ...findIdle, placeId, phase: "running" });
      try {
        await open(() => call("servers_find_player", { placeId, username, accountId }));
      } catch (e) {
        setSt({ ...findIdle, phase: "done", error: errMessage(e) });
      }
    },
    [open],
  );
  const cancel = useCallback(() => {
    close();
    setSt(findIdle);
  }, [close]);
  return {
    ...st,
    running: st.phase === "running",
    done: st.phase === "done",
    start,
    cancel,
  };
}
