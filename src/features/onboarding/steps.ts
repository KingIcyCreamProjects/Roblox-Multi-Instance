import type { Capabilities, Settings } from "@/lib/ipc";

export type Step =
  | "use"
  | "welcome"
  | "pick"
  | "perf"
  | "quiet"
  | "afk"
  | "presets"
  | "alert"
  | "tabs"
  | "friend"
  | "remote"
  | "def"
  | "mac"
  | "add";

/** The answers to "How do you use RMI?", kept in `onboarding.use`. */
export const USES = ["one", "play", "farm", "switch", "custom"] as const;
export type Use = (typeof USES)[number];

/** The v0.2.1 tour: someone who finished it (tourDone, no tourSeen yet) has seen these. */
const LEGACY_SEEN: Step[] = ["welcome", "add", "pick", "def"];

/** What an answer has no use for. It counts as seen all the same. */
const SKIPS: Record<Use, Step[]> = {
  one: ["tabs", "friend", "remote"],
  play: ["friend"],
  farm: [],
  switch: ["perf", "quiet", "afk", "presets", "alert", "tabs", "friend", "remote"],
  custom: [],
};

export function allSteps(caps: Capabilities): Step[] {
  return [
    "use",
    "welcome",
    "pick",
    // nothing writes FPS or graphics settings without client helpers (Linux)
    ...(caps.clientHelpers ? (["perf"] as const) : []),
    ...(caps.os === "windows" ? (["quiet"] as const) : []),
    ...(caps.clientHelpers || caps.watcher ? (["afk"] as const) : []),
    "presets",
    // the phone alert and the friend remote need process tracking
    ...(caps.watcher ? (["alert"] as const) : []),
    "tabs",
    ...(caps.watcher ? (["friend"] as const) : []),
    "remote",
    ...(caps.os === "windows" ? (["def"] as const) : []),
    ...(caps.os === "macos" ? (["mac"] as const) : []),
    // last: "Sign in" closes the tour
    "add",
  ];
}

/** Steps this user hasn't seen: everything on first run, only new steps after an update. */
export function tourSteps(s: Settings, caps: Capabilities): Step[] {
  const o = s.onboarding;
  const seen: string[] = o.tourSeen?.length ? o.tourSeen : o.tourDone ? LEGACY_SEEN : [];
  // the first question fills in switches: never for someone who already has theirs
  return allSteps(caps).filter((x) => !seen.includes(x) && !(x === "use" && o.tourDone));
}

/** The steps left after the answer to the first question. */
export const forUse = (steps: Step[], use: string | undefined) =>
  steps.filter((x) => !SKIPS[use as Use]?.includes(x));

const on = { enabled: true };
const light = { fps: { unlock: true, value: 30 }, graphics: { set: true, level: 1 } };
const roblox = { fps: { unlock: false }, graphics: { set: false } };
const back = { watcher: { enabled: true, reconnect: true }, quiet: on, tray: on };

const WANTS: Record<Use, Record<string, object>> = {
  one: { ...back, ...light, antiAfk: { enabled: true, rejoin: false } },
  // clicks wait until nobody is at the keyboard, and here somebody plays: so without them
  play: { ...back, ...roblox, multi: on, antiAfk: { enabled: false, rejoin: true } },
  farm: {
    ...{ ...back, ...light, multi: on },
    antiAfk: { enabled: true, rejoin: false },
    startup: { launchOnLogin: true },
  },
  switch: {
    ...{ ...roblox, multi: { enabled: false }, quiet: { enabled: false } },
    watcher: { enabled: false, reconnect: false },
    antiAfk: { enabled: false, rejoin: false },
  },
  custom: {},
};

/** The switches an answer fills in. What it does not name goes back to `was`, the settings from
 * before the question: changing the answer leaves nothing of the one before. */
export function answer(use: Use, was: Settings, caps: Capabilities) {
  const all: Record<string, object | false> = {
    multi: caps.multiInstance && { enabled: was.multi.enabled },
    watcher: caps.watcher && { enabled: was.watcher.enabled, reconnect: was.watcher.reconnect },
    antiAfk: { enabled: was.antiAfk.enabled, rejoin: !!was.antiAfk.rejoin },
    quiet: caps.os === "windows" && { enabled: !!was.quiet?.enabled },
    fps: caps.clientHelpers && { unlock: was.fps.unlock, value: was.fps.value },
    graphics: caps.clientHelpers && { set: was.graphics.set, level: was.graphics.level },
    startup: { launchOnLogin: was.startup.launchOnLogin },
    tray: { enabled: was.tray.enabled },
  };
  const patch: Record<string, object> = { onboarding: { use } };
  for (const [k, v] of Object.entries(all)) if (v) patch[k] = { ...v, ...WANTS[use][k] };
  // no clicks here (Linux): without them it is
  const afk = patch.antiAfk as { enabled: boolean; rejoin: boolean };
  if (afk.enabled && !caps.clientHelpers) patch.antiAfk = { enabled: false, rejoin: caps.watcher };
  return patch;
}
