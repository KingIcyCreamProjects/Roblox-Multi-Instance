import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { queryClient } from "@/lib/queryClient";
import { useEffect } from "react";
import { create } from "zustand";
import { toast } from "@/components/Toasts";
import { label } from "@/features/accounts/model";
import { KEY, namesHidden } from "@/features/accounts/useAccounts";
import {
  call,
  codeText,
  errMessage,
  FAVORITES_CHANGED,
  inTauri,
  LAUNCH_DONE,
  LAUNCH_PROGRESS,
  onEvent,
  RECENTS_CHANGED,
  TRAY_PLAY,
  type TrayPlay,
  type AccountsList,
  type Capabilities,
  type LaunchDone,
  type LaunchMode,
  type LaunchProgress,
  type LaunchSnapshot,
  type LaunchState,
  type RobloxStatus,
  type VaultStatus,
} from "@/lib/ipc";
import { t } from "@/lib/i18n";
import { useUi } from "@/app/store";
import { saveLaunchSet, lastLaunchSet, usePlayBar } from "./store";

/** The batch on the Play button: starting (`id` null), running, then `done` for the settle check.
 * Any source: this UI's Play, or one adopted from events (auto-relaunch, API, reserve-join). */
export type Batch = {
  id: string | null;
  ids: string[];
  done: LaunchDone | null;
  /** Cancel pressed before launch_start returned the id: cancelled as soon as it does. */
  cancel?: boolean;
  /** A reserve-and-join in flight: nothing to cancel until its real batch arrives. */
  reserve?: boolean;
};

type LaunchStore = {
  batch: Batch | null;
  /** batchId → accountId → state, for every live batch. Events can arrive before launch_start
   * returns the id. An entry goes once its done is handled. */
  states: Record<string, Record<string, LaunchState>>;
  dones: Record<string, LaunchDone>;
  /** The last play came from a focused Play button (focus goes to Cancel, then back). */
  focus: boolean;
};

export const useLaunch = create<LaunchStore>(() => ({
  batch: null,
  states: {},
  dones: {},
  focus: false,
}));

/** Per-account states of the current batch. */
export function useBatchStates() {
  return useLaunch((s) => (s.batch?.id ? s.states[s.batch.id] : undefined));
}

export const SETTLE_MS = 1200;

/** Batches whose done was seen: a late launch_status reply must not bring them back. The
 * newest `ENDED_MAX` only (an auto-relaunch farm starts batches for days). */
const ended = new Set<string>();
const ENDED_MAX = 200;

type S = LaunchStore;

/** Nothing shown: show the oldest live batch (one we didn't start, e.g. an auto-relaunch). */
function adopt(s: S): Partial<S> {
  if (s.batch) return {};
  const id = Object.keys(s.states).find((b) => !ended.has(b));
  return id ? { batch: { id, ids: Object.keys(s.states[id]), done: null }, focus: false } : {};
}

/** Drop finished batches nobody shows (or will: a start in flight may still own one). */
function prune(s: S): Partial<S> {
  if (s.batch && !s.batch.id) return {};
  const keep = (b: string) => !ended.has(b) || b === s.batch?.id;
  const states = Object.fromEntries(Object.entries(s.states).filter(([b]) => keep(b)));
  const dones = Object.fromEntries(Object.entries(s.dones).filter(([b]) => keep(b)));
  return { states, dones };
}

/** Once the shown batch has both its id and its done event: show the check, then clear. */
function settle() {
  const { batch: b, dones } = useLaunch.getState();
  const d = b?.id ? dones[b.id] : undefined;
  if (!b || !d || b.done) return;
  const settled = { ...b, done: d };
  useLaunch.setState({ batch: settled });
  setTimeout(() => {
    useLaunch.setState((s) => {
      if (s.batch !== settled) return {};
      const next = { ...s, batch: null, ...prune({ ...s, batch: null }) };
      return { ...next, ...adopt(next) };
    });
  }, SETTLE_MS);
}

/** Clears the starting placeholder (`id` null) for these ids the way settle clears a batch,
 * whatever happened to the object meanwhile (a cancel replaces it). */
export function clearPlaceholder(ids: string[]) {
  useLaunch.setState((s) => {
    if (!s.batch || s.batch.id || s.batch.ids !== ids) return {};
    const next = { ...s, batch: null, ...prune({ ...s, batch: null }) };
    return { ...next, ...adopt(next) };
  });
}

/** Attach the real `batchId` to a starting placeholder (play / reserve-join), keeping cancel
 * handling and pruning consistent so there is never an idle gap between reserve and launch. */
export function attachBatch(ids: string[], batchId: string) {
  const b = useLaunch.getState().batch;
  if (!b || b.id || b.ids !== ids) return false;
  if (b.cancel) cancelId(batchId);
  useLaunch.setState((s) => {
    const next = { ...s, batch: { ...b, id: batchId, reserve: false } };
    return { ...next, ...prune(next) };
  });
  settle();
  return true;
}

type PlayOpts = {
  /** Use the Play bar for every account, ignoring saved launch targets (also implied by a
   * non-empty bar destination). */
  here?: boolean;
  /** Put this destination in the Play bar first (only once the play is accepted). */
  dest?: string;
  /** With `dest`: its server pick (Play once). */
  mode?: LaunchMode;
  server?: string;
  /** Started from a focused Play button. */
  focus?: boolean;
};
type Play = (ids: string[], opts?: PlayOpts) => void;

/** True while a batch is on the Play button (one at a time, whatever the entry point). A batch
 * that is done and only showing its check no longer counts; the next play replaces it. */
export const launchBusy = () => {
  const b = useLaunch.getState().batch;
  return !!b && !b.done;
};

/** A server pick without a destination makes Rust skip the home-screen path: drop it. */
export const barOf = (destination: string, server: string, mode: LaunchMode) => {
  const d = destination.trim();
  return { destination: d, server: d ? server.trim() : "", mode, home: true };
};

/** Launch unsupported or Roblox missing, per the cached caps and status: the reason, else null.
 * A block refetches both, so installing Roblox unblocks the next try without a restart. */
export function launchBlocked(qc: QueryClient): string | null {
  const caps = qc.getQueryData<Capabilities>(["caps"]);
  const why =
    caps && !caps.launch
      ? (caps.launchReason ?? t("play.unsupported"))
      : qc.getQueryData<RobloxStatus>(["roblox"])?.installed === false
        ? t("play.noRoblox")
        : null;
  if (why) for (const k of ["caps", "roblox"]) void qc.refetchQueries({ queryKey: [k] });
  return why;
}

export const play: Play = (ids, opts) => {
  if (!ids.length) return;
  // every entry point (row, Enter, menus, inspector, hero, tray), not just the Play bar
  const why = launchBlocked(queryClient);
  if (why) return void toast(why);
  // one batch at a time, whatever the entry point (row, keyboard, menus, inspector, Play bar,
  // hero, tray); checked before any side effect
  if (launchBusy()) return void toast(t("launch.busy"));
  // only "not signed in yet" accounts: Rust would fail each one (same words as the Play bar)
  const known = queryClient.getQueryData<AccountsList>(KEY)?.accounts;
  if (known) {
    const byId = new Map(known.map((a) => [a.id, a]));
    if (ids.every((id) => byId.get(id)?.session === "pending"))
      return void toast(t("session.pendingLong"));
  }
  // the bar values this play uses; written to the bar (and the last set) only once Rust
  // accepts the batch, so a refused start changes nothing
  const cur = usePlayBar.getState();
  const fresh = opts?.dest !== undefined;
  const destination = fresh ? opts.dest! : cur.destination;
  const mode = opts?.mode ?? (fresh ? "any" : cur.mode);
  const server = opts?.mode ? (opts.server ?? "") : fresh ? "" : cur.server;
  const mine: Batch = { id: null, ids, done: null };
  useLaunch.setState({ batch: mine, focus: !!opts?.focus });
  const isMine = (b: Batch | null) => !!b && !b.id && b.ids === ids;
  call("launch_start", {
    accountIds: ids,
    bar: barOf(destination, server, mode),
    // a bar destination (Discover, Play once) wins over saved targets until cleared
    useBarForAll: !!opts?.here || !!destination.trim(),
  }).then(
    ({ batchId }) => {
      const b = useLaunch.getState().batch;
      if (!isMine(b)) return;
      if (!b!.cancel) {
        saveLaunchSet(ids); // Home's hero Play reads it
        if (fresh) usePlayBar.getState().setDestination(destination);
        if (opts?.mode) usePlayBar.setState({ mode, server });
      }
      attachBatch(ids, batchId);
    },
    (e) => {
      clearPlaceholder(ids);
      toast(errMessage(e));
    },
  );
};

const cancelId = (batchId: string) =>
  call("launch_cancel", { batchId }).catch((e) => toast(errMessage(e)));

const cancel = () => {
  const b = useLaunch.getState().batch;
  if (!b || b.done || b.reserve) return;
  if (b.id) void cancelId(b.id);
  else useLaunch.setState({ batch: { ...b, cancel: true } });
};

/** A preset start on its way: its batch shows only once Rust made it, so a second click in between
 * would launch every account twice. */
let presetStarting = false;

/** Start a saved preset (its page, the palette, the tray). Rust makes the batch, which then shows on
 * the Play button like any other. */
export function startPreset(id: string) {
  const why =
    launchBlocked(queryClient) ?? (presetStarting || launchBusy() ? t("launch.busy") : null);
  if (why) return void toast(why);
  presetStarting = true;
  call("preset_start", { id })
    .catch((e) => toast(errMessage(e)))
    .finally(() => {
      presetStarting = false;
      void queryClient.invalidateQueries({ queryKey: ["presets"] });
    });
}

export function usePlay(): { play: Play; cancel: () => void } {
  return { play, cancel };
}

/** Bigger batches get one result toast at the end: the Toaster shows 3 at a time, so one per
 * account would push the first failures off screen. */
const BIG_BATCH = 3;

/** "10 launched, 2 not. Orbit, Pylon: Sign in again." Same reasons share their names. */
function batchResult(d: LaunchDone, fails: { name: string; why: string }[]) {
  const bad = d.failed + d.cancelled;
  if (!bad) return t("launch.batchOk", { n: d.launched });
  const by = new Map<string, string[]>();
  for (const f of fails) by.set(f.why, [...(by.get(f.why) ?? []), f.name]);
  const why = [...by].map(([why, names]) => {
    const more = names.length - 3;
    const shown = names.slice(0, 3).join(", ");
    const name = more > 0 ? t("launch.batchMore", { names: shown, n: more }) : shown;
    return t("launch.failed", { name, why });
  });
  return [`${t("launch.summary", { ok: d.launched, bad })}.`, ...why].join(" ");
}

/** Mount once (App, so it survives a lock): turns launch events into store state and result
 * toasts, and resyncs live batches from Rust on mount (after a reload). */
export function useLaunchEvents() {
  const qc = useQueryClient();
  useEffect(() => {
    let cachedList: AccountsList | undefined;
    let cachedMap = new Map<string, AccountsList["accounts"][number]>();
    const nameOf = (id: string) => {
      const list = qc.getQueryData<AccountsList>(KEY);
      if (list !== cachedList) {
        cachedList = list;
        cachedMap = new Map(list?.accounts.map((x) => [x.id, x]));
      }
      const a = cachedMap.get(id);
      return a && !namesHidden(qc) ? label(a) : t("launch.anAccount");
    };
    const fails = new Map<string, { name: string; why: string }[]>();
    // every account is reported as queued before the first one launches, so the size is known
    const isBig = (batchId: string) =>
      Object.keys(useLaunch.getState().states[batchId] ?? {}).length > BIG_BATCH;
    const offP = onEvent<LaunchProgress>(LAUNCH_PROGRESS, (p) => {
      useLaunch.setState((s) => {
        const states = {
          ...s.states,
          [p.batchId]: { ...s.states[p.batchId], [p.accountId]: p.state },
        };
        const b = s.batch;
        // the shown batch learns accounts it didn't know (adopted before all were queued)
        if (b?.id === p.batchId && !b.ids.includes(p.accountId))
          return { states, batch: { ...b, ids: [...b.ids, p.accountId] } };
        return { states, ...adopt({ ...s, states }) };
      });
      if (p.state !== "launched" && p.state !== "failed") return;
      const name = nameOf(p.accountId);
      const why = p.message ? codeText(p.message) : t("launch.unknown");
      if (isBig(p.batchId)) {
        if (p.state === "failed")
          fails.set(p.batchId, [...(fails.get(p.batchId) ?? []), { name, why }]);
      } else if (p.state === "failed") toast(t("launch.failed", { name, why }));
      else
        toast(
          p.gameName ? t("launch.ok", { name, game: p.gameName }) : t("launch.okNoGame", { name }),
        );
    });
    const offD = onEvent<LaunchDone>(LAUNCH_DONE, (d) => {
      void qc.invalidateQueries({ queryKey: ["recents"] });
      if (isBig(d.batchId))
        toast(
          batchResult(d, fails.get(d.batchId) ?? []),
          undefined,
          d.failed + d.cancelled ? 10_000 : undefined,
        );
      fails.delete(d.batchId);
      // accounts refetch comes from accounts://changed (launch_one), which waits for saves in flight
      ended.add(d.batchId);
      // the oldest goes past ENDED_MAX: its late reply came long ago
      if (ended.size > ENDED_MAX) ended.delete(ended.values().next().value as string);
      useLaunch.setState((s) => {
        const next = { ...s, dones: { ...s.dones, [d.batchId]: d } };
        return { ...next, ...prune(next) };
      });
      settle();
    });
    // After a reload: live batches (any source) come back on the Play button.
    // only after both listeners exist, so a done event in the gap is not lost
    Promise.all([offP.ready, offD.ready])
      .then(() => call("launch_status"))
      .then(
        (list: LaunchSnapshot[]) =>
          useLaunch.setState((s) => {
            const states = { ...s.states };
            for (const b of list) {
              if (b.done || ended.has(b.launchId)) continue;
              const got = Object.fromEntries(
                Object.entries(b.accounts ?? {}).map(([a, v]) => [a, v.state]),
              );
              states[b.launchId] = { ...got, ...states[b.launchId] }; // events seen win
            }
            // If an early LAUNCH_PROGRESS already adopted s.batch with 1 account before
            // launch_status returned, merge the remaining account IDs into s.batch.ids.
            let batch = s.batch;
            if (batch?.id && states[batch.id]) {
              const have = new Set(batch.ids);
              const missing = Object.keys(states[batch.id]!).filter((id) => !have.has(id));
              if (missing.length) batch = { ...batch, ids: [...batch.ids, ...missing] };
            }
            return { states, batch, ...adopt({ ...s, states, batch }) };
          }),
        () => {}, // ponytail: no resync if this fails; events still arrive
      );
    const offR = onEvent(RECENTS_CHANGED, () => {
      void qc.invalidateQueries({ queryKey: ["recents"] });
    });
    const offF = onEvent(FAVORITES_CHANGED, () => {
      void qc.invalidateQueries({ queryKey: ["favorites"] });
    });
    const offT = onEvent<TrayPlay>(TRAY_PLAY, (p) => {
      // Locked (listeners outlive the Shell): no launch, no Play bar or last-set change.
      if (!qc.getQueryData<VaultStatus>(["vault"])?.unlocked) return;
      if (p.presetId) return startPreset(p.presetId);
      if (p.accountId) return play([p.accountId]);
      if (!p.placeId) return;
      // a recent from the tray: the current selection, else the last launched set
      const sel = useUi.getState().sel.ids;
      const live = new Set(qc.getQueryData<AccountsList>(KEY)?.accounts.map((a) => a.id));
      const ids = sel.length ? sel : lastLaunchSet().filter((id) => live.has(id));
      if (!ids.length) {
        // The window may be hidden in the tray: ask the shell to show it so the toast is seen.
        if (inTauri) void import("@tauri-apps/api/event").then(({ emit }) => emit("tray://show"));
        return void toast(t("play.noneSelected"));
      }
      play(ids, { here: true, dest: String(p.placeId) });
    });
    return () => {
      offP();
      offD();
      offR();
      offF();
      offT();
    };
  }, [qc]);
}
