import "@/lib/i18n/settings";
// Settings catalog (spec §12). `path` is the dotted key in settings.json; label and
// description live in the i18n catalog as `set.<path>` and `set.<path>.d`.
import type { Capabilities } from "@/lib/ipc";
import type { MsgKey } from "@/lib/i18n";

export type Item = {
  path: string;
  /** gpu: a graphics card from `gpu_list`, "" = Windows decides */
  kind: "bool" | "num" | "port" | "enum" | "text" | "gpu";
  min?: number;
  max?: number;
  step?: number;
  /** shown inside the number field; the label and description then leave it out */
  unit?: "s" | "min" | "mb" | "pct";
  /** stored = shown * scale (launch delay is shown in seconds, stored in ms) */
  scale?: number;
  options?: string[];
  /** empty text saves null */
  nullable?: boolean;
  /** disabled with a reason when the platform lacks this capability */
  cap?: keyof Pick<
    Capabilities,
    | "launch"
    | "multiInstance"
    | "cookieLock"
    | "windowRect"
    | "watcher"
    | "clientHelpers"
    | "fullscreenWait"
    | "audio"
  >;
  /** what can go wrong with it on, under the description (i18n key) */
  warn?: MsgKey;
  /** bool paths this value depends on: any off (or on, with a leading "!") = the row shows dimmed */
  dep?: string[];
  /** text fields: example value shown while empty (i18n key) */
  placeholder?: MsgKey;
  /** text commits on blur / Enter only (paths SettingsPage saves at once, no Save step) */
  onBlur?: boolean;
  /** text holds account or login names: blurred in privacy mode */
  pii?: boolean;
  /** hosting remote access only: hidden where this OS cannot host (Linux) */
  host?: boolean;
  /** Windows only: hidden on macOS and Linux */
  win?: boolean;
  /** macOS only: hidden on Windows and Linux */
  mac?: boolean;
  /** hidden on Linux only: no foreground window or window raising there */
  noLinux?: boolean;
};

export type SectionId =
  | "general"
  | "roblox"
  | "accounts"
  | "vault"
  | "privacy"
  | "control"
  | "friend"
  | "remote"
  | "relaunch"
  | "watcher"
  | "appearance"
  | "developer"
  | "homelab"
  | "about";

const b = (path: string, extra: Partial<Item> = {}): Item => ({ path, kind: "bool", ...extra });
const n = (path: string, min: number, max: number, extra: Partial<Item> = {}): Item => ({
  path,
  kind: "num",
  min,
  max,
  ...extra,
});
const port = (path: string): Item => ({ path, kind: "port", min: 1024, max: 65535 });
const W = ["watcher.enabled"];
const A = ["automation.enabled"];

export const SECTIONS: { id: SectionId; items: Item[] }[] = [
  {
    id: "general",
    items: [
      n("launch.delayMs", 0, 60_000, { scale: 1000, step: 0.5, unit: "s" }),
      b("launch.replacePrevious"),
      n("launch.randomPages", 1, 50),
      b("launch.restoreWindowRect", { cap: "windowRect" }),
      // Minimizing goes through the same window setup as restoring the window rect.
      b("launch.startMinimized", { cap: "windowRect" }),
      n("recents.max", 1, 50),
      b("startup.launchOnLogin"),
      // only read when RMI was started by the login autostart
      b("startup.minimized", { dep: ["startup.launchOnLogin"] }),
      {
        path: "startup.accounts",
        kind: "text",
        pii: true,
        dep: ["startup.launchOnLogin"],
        placeholder: "set.startup.accounts.ph",
      },
      b("tray.enabled"),
      b("updates.auto"),
      b("updates.install", { dep: ["updates.auto"] }),
      b("updates.early", { dep: ["updates.auto"] }),
    ],
  },
  {
    id: "roblox",
    items: [
      b("multi.enabled", { cap: "multiInstance" }),
      b("multi.cookieLock", { cap: "cookieLock" }),
      // FPS and graphics are written to Roblox's own settings file, which only exists on
      // Windows and macOS (Sober on Linux keeps its own): gated like the other client helpers.
      b("fps.unlock", { cap: "clientHelpers" }),
      n("fps.value", 1, 240, { cap: "clientHelpers", dep: ["fps.unlock"] }),
      b("graphics.set", { cap: "clientHelpers" }),
      n("graphics.level", 1, 10, { cap: "clientHelpers", dep: ["graphics.set"] }),
      // Windows' per-app graphics choice, written for the exe each launch starts
      { path: "client.gpu", kind: "gpu", win: true },
      b("client.closeFully", { win: true }),
      b("client.keepAwake", { mac: true }),
      {
        path: "client.customSettingsPath",
        kind: "text",
        nullable: true,
        cap: "launch",
        onBlur: true,
      },
      b("antiAfk.rejoin", { cap: "watcher", warn: "set.antiAfk.rejoin.warn" }),
      b("antiAfk.enabled", { cap: "clientHelpers", dep: ["!antiAfk.rejoin"] }),
      n("antiAfk.everyMin", 1, 19, {
        cap: "clientHelpers",
        dep: ["antiAfk.enabled", "!antiAfk.rejoin"],
        unit: "min",
      }),
      n("antiAfk.idleSec", 1, 120, {
        cap: "clientHelpers",
        dep: ["antiAfk.enabled", "!antiAfk.rejoin"],
        unit: "s",
      }),
      b("quiet.enabled", { win: true }),
    ],
  },
  {
    id: "accounts",
    items: [
      b("presence.enabled"),
      n("presence.intervalSec", 15, 300, { dep: ["presence.enabled"], unit: "s" }),
      n("session.validateIntervalMin", 5, 1440, { unit: "min" }),
      b("images.enabled"),
      b("ui.showUsernames"),
      // here, not under Remote access: Linux (no hosting) syncs too
      b("remote.syncAccounts", { warn: "set.remote.syncAccounts.warn" }),
    ],
  },
  {
    id: "vault",
    items: [n("vault.autoLockMin", 0, 1440, { unit: "min" }), b("vault.lockOnSleep")],
  },
  {
    id: "privacy",
    items: [
      b("geo.enabled"),
      { path: "geo.urlTemplate", kind: "text", dep: ["geo.enabled"] },
      { path: "geo.format", kind: "text", dep: ["geo.enabled"] },
    ],
  },
  {
    id: "control",
    items: [
      b("automation.enabled"),
      { ...port("ws.port"), dep: A },
      b("ws.startOnLaunch", { dep: A }),
      { ...port("api.port"), dep: A },
      b("api.enableRead", { dep: A }),
      b("api.enableLaunch", { dep: A }),
      b("api.enableEdit", { dep: A }),
      b("api.enableSocial", { dep: A }),
      b("api.enableSecrets", { dep: A }),
      { path: "net.scope", kind: "enum", options: ["pc", "tailscale", "lan"], dep: A },
    ],
  },
  {
    id: "friend",
    items: [
      b("friend.enabled"),
      { ...port("friend.port"), dep: ["friend.enabled"] },
      {
        path: "friend.publicUrl",
        kind: "text",
        dep: ["friend.enabled"],
        placeholder: "set.friend.publicUrl.ph",
      },
      {
        path: "friend.username",
        kind: "text",
        max: 32,
        pii: true,
        placeholder: "set.friend.username.ph",
        dep: ["friend.enabled"],
      },
      {
        path: "friend.ownerUsername",
        kind: "text",
        max: 32,
        pii: true,
        placeholder: "set.friend.ownerUsername.ph",
        dep: ["friend.enabled"],
      },
      b("friend.canAdd", { dep: ["friend.enabled"], warn: "set.friend.canAdd.warn" }),
    ],
  },
  {
    id: "remote",
    items: [
      b("remote.enabled", { warn: "set.remote.enabled.warn", host: true }),
      // used by account sync and by viewing another computer too: never dimmed
      port("remote.port"),
      { path: "remote.deviceName", kind: "text" },
      b("remote.files", { dep: ["remote.enabled"], host: true }),
      b("remote.audio", { cap: "audio", dep: ["remote.enabled"], host: true }),
    ],
  },
  {
    id: "relaunch",
    items: [
      // the relaunch loop only runs while Automation is on
      n("relaunch.spacingSec", 0, 3600, { dep: A, unit: "s" }),
      n("relaunch.defaultDelaySec", 0, 3600, { dep: A, unit: "s" }),
      b("relaunch.checkInternet", { dep: A }),
      b("relaunch.usePresence", { dep: A }),
      n("clients.minimizeEverySec", 0, 86_400, { cap: "clientHelpers", dep: A, unit: "s" }),
      n("clients.closeAfterMin", 0, 10_080, { cap: "clientHelpers", dep: A, unit: "min" }),
      {
        path: "clients.closeScope",
        kind: "enum",
        options: ["instance", "global"],
        cap: "clientHelpers",
        dep: A,
      },
      n("clients.maxInstances", 0, 100, { cap: "clientHelpers", dep: A }),
    ],
  },
  {
    id: "watcher",
    items: [
      b("watcher.enabled", { cap: "watcher" }),
      n("watcher.scanSec", 2, 600, { cap: "watcher", dep: W, unit: "s" }),
      b("watcher.closeLowMemory", { cap: "watcher", dep: W }),
      n("watcher.lowMemoryMb", 20, 1000, {
        cap: "watcher",
        dep: [...W, "watcher.closeLowMemory"],
        unit: "mb",
      }),
      b("watcher.closeWrongTitle", { cap: "windowRect", dep: W }),
      {
        path: "watcher.expectedTitle",
        kind: "text",
        cap: "windowRect",
        dep: [...W, "watcher.closeWrongTitle"],
      },
      b("watcher.closeNoServer", { cap: "watcher", dep: W }),
      n("watcher.noServerSec", 10, 3600, {
        cap: "watcher",
        dep: [...W, "watcher.closeNoServer"],
        unit: "s",
      }),
      b("watcher.ignoreExisting", { cap: "watcher", dep: W }),
      b("watcher.saveWindowRects", { cap: "windowRect", dep: W }),
      b("watcher.reconnect", { cap: "watcher", dep: W }),
      b("watcher.waitForGame", { cap: "fullscreenWait", dep: [...W, "watcher.reconnect"] }),
      b("watcher.botCheck", { cap: "watcher", dep: W }),
      b("watcher.botCheckBringToFront", {
        cap: "watcher",
        dep: [...W, "watcher.botCheck"],
        noLinux: true,
      }),
      b("history.enabled", { cap: "watcher", dep: W }),
    ],
  },
  {
    id: "appearance",
    items: [
      { path: "theme", kind: "enum", options: ["system", "dark", "light"] },
      { path: "ui.density", kind: "enum", options: ["comfortable", "compact"] },
      n("ui.scale", 80, 150, { unit: "pct" }),
      { path: "ui.reducedMotion", kind: "enum", options: ["system", "on", "off"] },
      { path: "ui.christmas", kind: "enum", options: ["auto", "always", "never"] },
      b("ui.snow"),
    ],
  },
  { id: "homelab", items: [b("homelab.export")] },
  { id: "developer", items: [b("dev.enabled")] },
  { id: "about", items: [] },
];

/** The five groups the page shows; `subs` are SECTIONS ids, shown as titled blocks in one page. */
export const GROUPS: {
  id: "general" | "roblox" | "security" | "automation" | "app";
  subs: SectionId[];
}[] = [
  { id: "general", subs: ["general", "appearance"] },
  { id: "roblox", subs: ["roblox", "watcher"] },
  { id: "security", subs: ["accounts", "vault", "privacy"] },
  { id: "automation", subs: ["control", "friend", "remote", "relaunch"] },
  { id: "app", subs: ["developer", "about"] },
];

export const get = (o: unknown, path: string): unknown =>
  path.split(".").reduce<unknown>((a, k) => (a as Record<string, unknown> | undefined)?.[k], o);

export { nest } from "./draft";
