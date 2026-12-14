import type { Capabilities, Settings } from "@/lib/ipc";

export type Step =
  "welcome" | "add" | "pick" | "perf" | "tabs" | "friend" | "remote" | "def" | "mac";

/** The v0.2.1 tour: someone who finished it (tourDone, no tourSeen yet) has seen these. */
const LEGACY_SEEN: Step[] = ["welcome", "add", "pick", "def"];

export function allSteps(caps: Capabilities): Step[] {
  return [
    "welcome",
    "add",
    "pick",
    // nothing writes FPS or graphics settings without client helpers (Linux)
    ...(caps.clientHelpers ? (["perf"] as const) : []),
    "tabs",
    // the friend remote needs process tracking
    ...(caps.watcher ? (["friend"] as const) : []),
    "remote",
    ...(caps.os === "windows" ? (["def"] as const) : []),
    ...(caps.os === "macos" ? (["mac"] as const) : []),
  ];
}

/** Steps this user hasn't seen: everything on first run, only new steps after an update. */
export function tourSteps(s: Settings, caps: Capabilities): Step[] {
  const o = s.onboarding;
  const seen: string[] = o.tourSeen?.length ? o.tourSeen : o.tourDone ? LEGACY_SEEN : [];
  return allSteps(caps).filter((x) => !seen.includes(x));
}
