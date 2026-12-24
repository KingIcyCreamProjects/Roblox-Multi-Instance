import "@/lib/i18n/settings";
import { useIsMutating, useQuery, useQueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import {
  Box,
  Check,
  FolderOpen,
  Info,
  Lock,
  RotateCcw,
  Search,
  SlidersHorizontal,
  Zap,
} from "lucide-react";
import {
  Fragment,
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent,
  type ReactNode,
} from "react";
import { TabOrder } from "@/app/TabOrder";
import { KEY_SET, useSetSettings, useSettings } from "@/app/useSettings";
import { Button } from "@/components/ui/Button";
import { Glider } from "@/components/ui/Glider";
import { IconButton } from "@/components/ui/IconButton";
import {
  call,
  errMessage,
  hasCode,
  pickOpenPath,
  type Capabilities,
  type RobloxStatus,
} from "@/lib/ipc";
import { flowKids } from "@/lib/flow";
import { t, type MsgKey } from "@/lib/i18n";
import { useUi } from "@/app/store";
import { GROUPS, SECTIONS, get, type Item, type SectionId } from "./catalog";
import { draftPatch, useDraft } from "./draft";
import { lineCls, Row, Setting } from "./controls";
import { TokenRows } from "@/features/automation/TokenSettings";
import { AlertSection } from "./AlertSection";
import { FriendExtras, FriendGate, ownerNameClash } from "./FriendSection";
import { HomeLabSection } from "./HomeLabSection";
import { RemoteExtras } from "./RemoteSection";
import { VaultExtras } from "./VaultSection";
import { WatcherPanel } from "./WatcherPanel";
import { openReport } from "@/features/report/store";
import { openUpdateLog } from "@/features/updates/store";

/** Client settings a third-party bootstrapper owns (spec §6.5). */
const CLIENT_PATHS = ["client.customSettingsPath"];

function reasonFor(
  item: Item,
  caps: Capabilities | undefined,
  rbx: RobloxStatus | undefined,
): string | null {
  if (rbx?.bootstrapper && CLIENT_PATHS.includes(item.path))
    return t("settings.managedBy", { name: rbx.bootstrapper });
  if (!item.cap || !caps || caps[item.cap]) return null;
  // a fixable launch reason (Linux: "Install Sober") beats the generic OS text
  if (item.cap === "launch" && caps.launchReason) return caps.launchReason;
  // Linux runs several clients once passt is installed: fixable, not Windows-only
  if (caps.os === "linux" && item.cap === "multiInstance") return t("settings.needPasst");
  if (caps.os === "linux") return t("settings.winOnly");
  if (caps.os === "macos") return t("settings.notMac");
  return caps.launchReason ?? t("settings.unavailable");
}

/** Reduced motion (setting, or system when "system"): jump instead of gliding. */
const scrollBehavior = (): ScrollBehavior => {
  const rm = document.documentElement.dataset.reducedMotion;
  const reduce =
    rm === "on" || (rm !== "off" && matchMedia("(prefers-reduced-motion: reduce)").matches);
  return reduce ? "auto" : "smooth";
};

/** Search entries for the extras blocks (buttons, not catalog keys): `#sub` jumps to the block, a
 *  vault entry (`#vault/key`) to its fold, which opens, and a watcher entry to its own part. */
const EXTRA_HITS: {
  g: (typeof GROUPS)[number]["id"];
  sub: SectionId;
  key: MsgKey;
  desc?: MsgKey;
}[] = [
  { g: "roblox", sub: "watcher", key: "alert.title", desc: "alert.d" },
  { g: "roblox", sub: "watcher", key: "watcher.panel" },
  { g: "security", sub: "vault", key: "vs.change" },
  { g: "security", sub: "vault", key: "vs.backups" },
  { g: "security", sub: "vault", key: "vs.exportEnc" },
  { g: "security", sub: "vault", key: "vs.import" },
  { g: "security", sub: "vault", key: "vs.exportPlain" },
  { g: "automation", sub: "friend", key: "friend.password" },
  { g: "automation", sub: "friend", key: "friend.copy" },
  { g: "automation", sub: "remote", key: "rs.showCode" },
  { g: "automation", sub: "remote", key: "rs.paired" },
  { g: "automation", sub: "remote", key: "rs.log" },
  { g: "app", sub: "about", key: "settings.updates" },
  { g: "app", sub: "about", key: "settings.about.openData" },
  { g: "app", sub: "about", key: "settings.about.openLogs" },
  { g: "app", sub: "about", key: "updates.open" },
  { g: "app", sub: "about", key: "tour.replay" },
  { g: "app", sub: "about", key: "settings.about.problem" },
];

/** Version, update state and the one button that fits it. */
function Updates() {
  const qc = useQueryClient();
  const { data: info } = useQuery({ queryKey: ["info"], queryFn: () => call("app_info") });
  const { data: version } = useQuery({
    queryKey: ["update"],
    queryFn: () => call("update_check", { force: false }),
    meta: { silent: true },
  });
  const [note, setNote] = useState<string | null>(null);
  /** the note is an error: drawn as one */
  const [bad, setBad] = useState(false);
  const [busy, setBusy] = useState(false);
  const check = () => {
    setBusy(true);
    setBad(false);
    setNote(null);
    call("update_check", { force: true })
      .then(
        (v) => {
          qc.setQueryData(["update"], v);
          setNote(v ? null : t("settings.upToDate"));
        },
        // Rust's text is user-facing (portable mode says why it can't update)
        (e) => {
          setBad(true);
          setNote(errMessage(e));
        },
      )
      .finally(() => setBusy(false));
  };
  const install = () => {
    setBusy(true);
    setBad(false);
    setNote(t("settings.updateDownloading"));
    // failure keeps the update pending in Rust, so the button stays valid for a retry
    call("update_install").catch((e) => {
      // UPDATE_BUSY: an install started before this section remounted is still running
      setBusy(hasCode(e, "UPDATE_BUSY"));
      setBad(true);
      setNote(errMessage(e));
      // the update screen unmounted this page meanwhile: the app's error bar keeps the reason
      if (!hasCode(e, "UPDATE_BUSY")) useUi.getState().setError(errMessage(e));
      void qc.invalidateQueries({ queryKey: ["update"] });
    });
  };
  return (
    <Row
      id="upd"
      label={t("settings.about.version", { v: info?.version ?? "…" })}
      desc={
        <span id="upd-note" role="status" className={bad ? "text-error" : undefined}>
          {note ?? (version ? t("settings.updateAvailable", { v: version }) : null)}
        </span>
      }
    >
      <Button
        variant={version ? "primary" : "secondary"}
        disabled={busy}
        onClick={version ? install : check}
        aria-describedby="upd-note"
      >
        {t(version ? "settings.updateInstall" : "settings.updates")}
      </Button>
    </Row>
  );
}

function About() {
  const { data: info } = useQuery({ queryKey: ["info"], queryFn: () => call("app_info") });
  const [err, setErr] = useState<string | null>(null);
  const set = useSetSettings();
  const open = (kind: "data" | "logs") =>
    call("open_folder", { kind }).then(
      () => setErr(null),
      () => setErr(t("settings.about.openErr")),
    );
  return (
    <>
      <div className={lineCls}>
        <Updates />
      </div>
      <div className={lineCls}>
        <Row
          id="data"
          label={t("settings.about.data")}
          desc={
            // the path holds the OS user name
            <span data-pii className="font-mono text-12 break-all select-text">
              {info?.dataDir ?? "…"}
            </span>
          }
          err={err}
        >
          <Button onClick={() => void open("data")}>{t("settings.about.openData")}</Button>
          <Button onClick={() => void open("logs")}>{t("settings.about.openLogs")}</Button>
        </Row>
      </div>
      <div className={lineCls}>
        <Row id="help" label={t("settings.about.help")} desc={t("settings.about.help.d")}>
          <Button onClick={() => set.mutate({ onboarding: { tourDone: false, tourSeen: [] } })}>
            {t("tour.replay")}
          </Button>
          <Button onClick={() => openUpdateLog()}>{t("updates.open")}</Button>
        </Row>
      </div>
      <div className={lineCls}>
        <Row id="problem" label={t("settings.about.problem")} desc={t("settings.about.problem.d")}>
          <Button onClick={openReport}>{t("settings.about.problemOpen")}</Button>
        </Row>
      </div>
      <p className="py-3.5 text-13 text-text-3">{t("settings.about.unofficial")}</p>
    </>
  );
}

/** What a section shows after its catalog rows. */
const sectionExtras: Partial<Record<SectionId, () => ReactNode>> = {
  appearance: () => (
    <div className="flex flex-col gap-0.5 py-3.5">
      <p className="text-14 font-medium text-text-1">{t("tabs.order")}</p>
      <p className="mb-2 text-13 text-text-2">{t("tabs.desc")}</p>
      <div className="rounded-control bg-surface-2 shadow-[inset_0_0_0_1px_var(--hairline)]">
        <TabOrder />
      </div>
    </div>
  ),
  vault: () => <VaultExtras />,
  control: () => <TokenRows />,
  friend: () => <FriendExtras />,
  remote: () => <RemoteExtras />,
  watcher: () => (
    <>
      <AlertSection />
      <WatcherPanel />
    </>
  ),
  about: () => <About />,
};

/** Saved on change, never drafted: the client settings file is a command (copies a file), and
 * privacy mode and the snow are shared with their title-bar buttons. */
const INSTANT = ["client.customSettingsPath", "ui.showUsernames", "ui.snow"];

/** Port rows that must all differ (Rust refuses a save that puts two on one port). */
const PORTS = ["ws.port", "api.port", "friend.port", "remote.port"];

/** Edits that put every item of the `subs` sections (the ones this OS shows) whose default
 *  differs from the saved value back to default. */
function resetEdits(
  defaults: unknown,
  saved: unknown,
  subs: SectionId[],
  hidden: (it: Item) => boolean,
) {
  const out: Record<string, unknown> = {};
  for (const it of SECTIONS.filter((x) => subs.includes(x.id)).flatMap((x) => x.items)) {
    if (INSTANT.includes(it.path) || hidden(it)) continue;
    const d = get(defaults, it.path);
    if (JSON.stringify(d) !== JSON.stringify(get(saved, it.path))) out[it.path] = d;
  }
  return out;
}

const GROUP_ICON = {
  general: SlidersHorizontal,
  roblox: Box,
  security: Lock,
  automation: Zap,
  app: Info,
} as const;

const navItem =
  "relative flex h-[var(--control-h)] w-full items-center gap-3 rounded-control px-3 text-left text-14 font-medium transition-colors duration-[var(--dur-quick)] focus-visible:shadow-[var(--focus-ring)]";

export function SettingsPage() {
  const [gid, setGid] = useState<(typeof GROUPS)[number]["id"]>("general");
  const [query, setQuery] = useState("");
  const [active, setActive] = useState<SectionId>("general");
  // a group glides in from its side of the list; not on the way in, when the whole page does
  const [at, setAt] = useState({ gid, dy: 0 });
  if (at.gid !== gid) {
    const i = (id: typeof gid) => GROUPS.findIndex((g) => g.id === id);
    setAt({ gid, dy: i(gid) < i(at.gid) ? -16 : 16 });
  }
  const [jumpTo, setJumpTo] = useState<string | null>(null);
  const [flash, setFlash] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  /** the bar stays for a moment after a save to say so */
  const [justSaved, setJustSaved] = useState(false);
  const scroller = useRef<HTMLDivElement>(null);
  const resetBtn = useRef<HTMLButtonElement>(null);
  /** the control edited last: a keyboard Save or Discard goes back to it when the bar leaves */
  const lastEdited = useRef<HTMLElement | null>(null);
  const { data: s, isError, refetch } = useSettings();
  const { data: info } = useQuery({ queryKey: ["info"], queryFn: () => call("app_info") });
  const { data: caps } = useQuery({
    queryKey: ["caps"],
    queryFn: () => call("platform_capabilities"),
  });
  const { data: defaults } = useQuery({
    queryKey: ["settingsDefaults"],
    queryFn: () => call("settings_defaults"),
    staleTime: Infinity,
  });
  const { data: rbx } = useQuery({
    queryKey: ["roblox"],
    queryFn: () => call("roblox_status"),
    staleTime: 30_000,
    meta: { silent: true },
  });
  const qc = useQueryClient();
  const [csErr, setCsErr] = useState<string | null>(null);
  // Validated + copied by Rust; errors stay inline next to the field.
  const setClientSettings = (path: string | null) =>
    call("client_settings_set", { path }).then(
      (next) => {
        setCsErr(null);
        // a settings save in flight syncs the cache when it settles; writing now would undo its optimistic value
        if (!qc.isMutating({ mutationKey: KEY_SET })) qc.setQueryData(["settings"], next);
      },
      (e) => setCsErr(errMessage(e)),
    );
  const pickClientSettings = () =>
    void pickOpenPath("json", t("settings.jsonFiles")).then(
      (p) => {
        if (typeof p === "string") void setClientSettings(p);
      },
      (e) => setCsErr(errMessage(e)),
    );
  // Failures reach the banner once, via the shared mutation cache (reportError).
  const set = useSetSettings();
  // Shared across mounts: switching tabs while a save is in flight keeps Save/Discard disabled.
  const saving = useIsMutating({ mutationKey: KEY_SET }) > 0;
  const { edits, edit, setAll, clear } = useDraft();
  // No leave prompt: tauri-plugin-dialog makes window.confirm async (a Promise, always truthy).
  // The draft outlives the page, so unsaved edits are still here on the next visit.
  const n = Object.keys(edits).length;

  // the friend remote sees and closes clients through the watcher's process tracking: hidden
  // where the watcher capability is off
  // remote access hosting needs screen capture (Windows and macOS only): Linux shows only
  // what it uses to view and sync (port, device name), not the hosting rows or pairing
  const noHost = caps?.os === "linux";
  const hidden = (it: Item) =>
    (!!it.host && noHost) ||
    (!!it.win && caps?.os !== "windows") ||
    (!!it.mac && caps?.os !== "macos") ||
    (!!it.noLinux && noHost);
  const shown = (id: SectionId) =>
    id === "remote" ? !!caps : (id !== "watcher" && id !== "friend") || !!caps?.watcher;
  const group = GROUPS.find((g) => g.id === gid)!;
  const subs = group.subs.filter(shown);
  const label = (it: Item) => t(`set.${it.path}` as MsgKey);
  const desc = (it: Item) => t(`set.${it.path}.d` as MsgKey);

  const q = query.trim().toLowerCase();
  const hits = q
    ? GROUPS.map((g) => ({
        g,
        items: [
          ...g.subs
            .filter(shown)
            .flatMap((id) => SECTIONS.find((x) => x.id === id)!.items)
            .filter((it) => !hidden(it))
            .map((it) => ({ path: it.path, label: label(it), desc: desc(it) })),
          ...EXTRA_HITS.filter(
            (x) => x.g === g.id && shown(x.sub) && !(x.sub === "remote" && noHost),
          ).map((x) => ({
            path: ["vault", "watcher"].includes(x.sub) ? `#${x.sub}/${x.key}` : `#${x.sub}`,
            label: t(x.key),
            desc: t(x.desc ?? (`sec.${x.sub}` as MsgKey)),
          })),
        ].filter((it) => `${it.label} ${it.desc}`.toLowerCase().includes(q)),
      })).filter((r) => r.items.length)
    : [];

  const openGroup = (id: typeof gid) => {
    setGid(id);
    setActive(GROUPS.find((g) => g.id === id)!.subs[0]!);
    setQuery("");
    scroller.current?.scrollTo({ top: 0 });
  };
  const jump = (id: typeof gid, path: string) => {
    openGroup(id);
    setJumpTo(path);
  };
  // a row asked for from elsewhere (the update log): open its group and jump to it
  const want = useUi((u) => u.settingsJump);
  useEffect(() => {
    if (!want) return;
    useUi.setState({ settingsJump: null });
    const sub = want.startsWith("#")
      ? want.slice(1)
      : SECTIONS.find((x) => x.items.some((it) => it.path === want))?.id;
    const g = GROUPS.find((x) => (x.subs as readonly string[]).includes(sub ?? ""));
    if (!g) return;
    setGid(g.id);
    setActive(g.subs[0]!);
    setQuery("");
    setJumpTo(want);
  }, [want]);
  // after the group renders: scroll the wanted row into view and flash it
  useEffect(() => {
    if (!jumpTo || q) return;
    // wait for the page and the OS (caps decide which sections exist)
    if (!scroller.current || !caps) return;
    const sub = jumpTo.startsWith("#")
      ? jumpTo.slice(1).split("/")[0]
      : SECTIONS.find((x) => x.items.some((it) => it.path === jumpTo))?.id;
    // the row can be absent (friend setup gate, hidden section): land on its section, or give up
    const el =
      scroller.current.querySelector(`[data-path="${jumpTo}"]`) ??
      scroller.current.querySelector(`[data-sub="${sub}"]`);
    if (!el) {
      setJumpTo(null);
      return;
    }
    if (el instanceof HTMLDetailsElement) {
      el.open = true;
      el.querySelector("summary")?.focus({ preventScroll: true });
    }
    // a whole section is taller than the view: land on its heading, not its middle
    el.scrollIntoView({
      block: el.matches("[data-sub]") ? "start" : "center",
      behavior: scrollBehavior(),
    });
    setJumpTo(null);
    setFlash(jumpTo);
  }, [jumpTo, q, gid, caps]);
  // own effect: the jump effect re-runs (and would cancel this timer) as soon as jumpTo clears
  useEffect(() => {
    if (!flash) return;
    const id = setTimeout(() => setFlash(null), 1600);
    return () => clearTimeout(id);
  }, [flash]);

  useEffect(() => {
    if (!justSaved) return;
    const id = setTimeout(() => setJustSaved(false), 1800);
    return () => clearTimeout(id);
  }, [justSaved]);

  /** section a sub-nav click is gliding to */
  const goal = useRef<SectionId | null>(null);
  const place = (el: Element) => {
    const sc = scroller.current!;
    return sc.scrollTop + el.getBoundingClientRect().top - sc.getBoundingClientRect().top;
  };
  const goSub = (id: SectionId) => {
    const el = scroller.current?.querySelector(`[data-sub="${id}"]`);
    if (!el) return;
    goal.current = id;
    setActive(id);
    scroller.current!.scrollTo({ top: place(el) - 36, behavior: scrollBehavior() });
  };
  // scroll-spy: leading + trailing rAF throttle (at most 1 layout read per animation frame)
  const spyRaf = useRef(0);
  const spyPending = useRef(false);
  useEffect(() => () => cancelAnimationFrame(spyRaf.current), []);
  const spyNow = () => {
    const sc = scroller.current;
    if (!sc) return;
    const blocks = [...sc.querySelectorAll<HTMLElement>("[data-sub]")];
    if (!blocks.length) return;
    const line = sc.getBoundingClientRect().top + 60;
    let k = 0;
    blocks.forEach((b, i) => {
      if (b.getBoundingClientRect().top <= line) k = i;
    });
    if (sc.scrollTop + sc.clientHeight >= sc.scrollHeight - 2) k = blocks.length - 1;
    const next = blocks[k]!.dataset.sub as SectionId;
    // a sub-nav click glides to its section: the ones it passes do not take the highlight back.
    // Once there, the scroll-spy follows again
    if (goal.current) {
      if (next !== goal.current) return;
      goal.current = null;
    }
    setActive(next);
  };
  const spy = () => {
    if (spyRaf.current) {
      spyPending.current = true;
      return;
    }
    spyNow();
    spyRaf.current = requestAnimationFrame(() => {
      spyRaf.current = 0;
      if (spyPending.current) {
        spyPending.current = false;
        spyNow();
      }
    });
  };
  /** the glide ended short of its section (the page's end), or the user scrolls on their own */
  const free = () => {
    goal.current = null;
  };

  const value = (path: string) => (path in edits ? edits[path] : get(s, path));
  // an owner login named like the friend's would be two logins on one name: never saved.
  // Only an edit of either name blocks: a clash already stored must not block unrelated saves.
  const ownerClash =
    ownerNameClash(value("friend.ownerUsername"), value("friend.username")) &&
    ["friend.ownerUsername", "friend.username"].some((p) => p in edits);
  // the same rule as Rust's save check: two features on one port, created by this draft
  const portClash = (p: string) =>
    value(p) !== undefined &&
    PORTS.some((o) => o !== p && value(o) === value(p) && (p in edits || o in edits));
  const clash = ownerClash || PORTS.some(portClash);
  const item = (it: Item) => {
    const reason = reasonFor(it, caps, rbx);
    // parent switch off: the value does nothing yet, so the row dims (it stays editable)
    const idle = !reason && it.dep?.some((d) => (d[0] === "!" ? value(d.slice(1)) : !value(d)));
    const isFile = it.path === "client.customSettingsPath";
    return (
      <div key={it.path} data-path={it.path} className={lineCls}>
        {/* wider than the column: a flash gets air around the text, which stays on the grid */}
        <div
          className={clsx(
            "-mx-3 rounded-control px-3 transition-[background-color,opacity] duration-[var(--dur-hero)]",
            flash === it.path && "bg-accent/15",
            idle && "opacity-70",
          )}
        >
          <Setting
            item={it}
            value={value(it.path)}
            reason={reason}
            err={
              it.kind === "port" && portClash(it.path)
                ? t("set.portClash")
                : it.path === "friend.ownerUsername" && ownerClash
                  ? t("friend.ownerSame")
                  : isFile
                    ? csErr
                    : null
            }
            after={
              isFile && (
                <IconButton
                  label={t("settings.chooseFile")}
                  disabled={!!reason}
                  onClick={pickClientSettings}
                >
                  <FolderOpen size={16} strokeWidth={1.75} aria-hidden />
                </IconButton>
              )
            }
            onChange={(v) =>
              isFile
                ? void setClientSettings((v as string | null) ?? null)
                : it.path === "ui.showUsernames" || it.path === "ui.snow" // title bar buttons too
                  ? set.mutate({ ui: { [it.path.slice(3)]: !!v } })
                  : edit(it.path, v, get(s, it.path))
            }
          />
        </div>
      </div>
    );
  };

  const groupAt = GROUPS.indexOf(group);
  const nav = (
    <nav aria-label={t("settings.nav")} className="relative flex flex-col">
      <Glider hoverOnly />
      {/* slides to the open group. Every group above it is folded, so its place is known at the
          click, while the lists are still folding */}
      <span
        aria-hidden
        className={clsx(
          "absolute inset-x-0 top-0 h-[var(--control-h)] rounded-control pill transition-[transform,opacity] duration-[var(--dur-move)]",
          q && "opacity-0",
        )}
        style={{ transform: `translateY(calc(${groupAt} * (var(--control-h) + 0.25rem)))` }}
      />
      {GROUPS.map((g) => {
        const on = g.id === gid && !q;
        const Icon = GROUP_ICON[g.id];
        const list = g.subs.filter(shown);
        const mark = on ? list.indexOf(active) : -1;
        return (
          <div key={g.id} className="mb-1">
            <button
              type="button"
              data-hov
              data-picked={on || undefined}
              aria-expanded={on}
              onClick={() => openGroup(g.id)}
              className={clsx(navItem, on ? "text-text-1" : "text-text-2 hover:text-text-1")}
            >
              <Icon
                size={18}
                strokeWidth={1.75}
                aria-hidden
                className={clsx(
                  "transition-colors duration-[var(--dur-base)]",
                  on && "text-accent-text",
                )}
              />
              {t(`grp.${g.id}` as MsgKey)}
            </button>
            {/* folds open and shut; a shut list is out of the tab order and unread */}
            <div
              inert={!on}
              aria-hidden={!on}
              className={clsx(
                "grid transition-[grid-template-rows,opacity] duration-[var(--dur-move)]",
                on ? "grid-rows-[1fr]" : "grid-rows-[0fr] opacity-0",
              )}
            >
              <div className="min-h-0 overflow-hidden">
                <div className="relative my-1 ml-[1.3125rem] flex flex-col border-l border-hairline pl-2.5">
                  {/* the mark on the line slides along as the page scrolls */}
                  <span
                    aria-hidden
                    className={clsx(
                      "absolute top-1.5 -left-[1.5px] h-4 w-0.5 rounded-full bg-accent-text transition-[transform,opacity] duration-[var(--dur-move)]",
                      mark < 0 && "opacity-0",
                    )}
                    style={{ transform: `translateY(${Math.max(mark, 0) * 1.75}rem)` }}
                  />
                  {list.map((id) => (
                    <button
                      key={id}
                      type="button"
                      data-hov
                      aria-current={on && id === active ? "location" : undefined}
                      onClick={() => goSub(id)}
                      className={clsx(
                        "h-7 shrink-0 rounded-control px-2.5 text-left text-13 transition-colors duration-[var(--dur-base)] focus-visible:shadow-[inset_0_0_0_2px_var(--accent-text)]",
                        on && id === active
                          ? "font-medium text-text-1"
                          : "text-text-2 hover:text-text-1",
                      )}
                    >
                      {t(`sec.${id}` as MsgKey)}
                    </button>
                  ))}
                </div>
              </div>
            </div>
          </div>
        );
      })}
    </nav>
  );

  // per-call promise, not mutate callbacks: those skip superseded calls and unmounted pages
  const save = () => {
    if (saving) return;
    const sent = useDraft.getState().edits;
    if (!Object.keys(sent).length) return;
    const done = () => {
      useDraft.getState().dropSent(sent);
      setJustSaved(true);
    };
    const saved = set.mutateAsync(draftPatch(sent)).then(done, (e: unknown) => {
      // a failed automation restart comes after the write: the edits are saved
      if (hasCode(e, "SETTINGS_PARTIAL")) done();
      // the patch was saved; only the OS autostart change failed: keep just that edit
      else if (hasCode(e, "AUTOSTART_FAILED")) {
        const rest = { ...sent };
        delete rest["startup.launchOnLogin"];
        useDraft.getState().dropSent(rest);
      }
      // nothing was written: an edit flipped to the sent value meanwhile looked saved and was dropped
      else useDraft.setState(({ edits }) => ({ edits: { ...sent, ...edits } }));
    });
    // its own poll only runs while it is on: switched off, it kept listing the last clients
    void saved.then(() => qc.invalidateQueries({ queryKey: ["watcherStatus"] }));
  };

  const bar = n > 0 || asking || justSaved;
  const closeAsk = () => {
    setAsking(false);
    resetBtn.current?.focus();
  };
  /** a keyboard press (no click count) on a button that is about to leave with its bar */
  const back = (e: MouseEvent) => {
    if (e.detail === 0) lastEdited.current?.focus({ preventScroll: true });
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex min-h-0 flex-1">
        <aside className="flex w-56 shrink-0 flex-col overflow-y-auto border-r border-hairline px-3 pt-6 pb-4">
          <h2 className="px-3 pb-3.5 text-16 font-semibold text-text-1">{t("settings.title")}</h2>
          <label className="mb-4 flex h-[var(--control-h)] shrink-0 items-center gap-2 rounded-control bg-field px-2.5 shadow-[inset_0_0_0_1px_var(--hairline)] focus-within:shadow-[var(--focus-ring)]">
            <Search size={16} strokeWidth={1.75} className="shrink-0 text-text-2" aria-hidden />
            <input
              type="search"
              value={query}
              placeholder={t("settings.search")}
              aria-label={t("settings.search")}
              onChange={(e) => {
                setQuery(e.target.value);
                scroller.current?.scrollTo({ top: 0 });
              }}
              onKeyDown={(e) => {
                const first = hits[0];
                if (e.key === "Enter" && first) {
                  // or this Enter also presses the vault fold the jump focuses, closing it again
                  e.preventDefault();
                  jump(first.g.id, first.items[0]!.path);
                }
                if (e.key === "Escape") setQuery("");
              }}
              className="min-w-0 flex-1 bg-transparent text-13 text-text-1 shadow-none outline-0 placeholder:text-text-3 [&::-webkit-search-cancel-button]:hidden"
            />
          </label>
          {nav}
          <button
            ref={resetBtn}
            type="button"
            disabled={!s || !defaults || saving}
            onClick={() => setAsking(true)}
            className={clsx(
              navItem,
              "mt-auto shrink-0 text-text-3 hover:bg-surface-3/60 hover:text-text-1 disabled:opacity-40",
            )}
          >
            <RotateCcw size={18} strokeWidth={1.75} aria-hidden />
            {t("settings.resetAll")}
          </button>
        </aside>
        <div className="relative flex min-w-0 flex-1 flex-col">
          <div
            ref={scroller}
            onFocus={(e) => (lastEdited.current = e.target)}
            onScroll={spy}
            onScrollEnd={free}
            onWheel={free}
            onPointerDown={free}
            onKeyDown={free}
            className={clsx(
              // stable: short and long groups keep the same left edge
              "fade-b min-h-0 flex-1 overflow-y-auto px-10 pt-9 pb-28 [scrollbar-gutter:stable]",
              // rows dissolve under the floating bar instead of showing cut off around it
              bar && "[--fade-end:7rem]",
            )}
          >
            {/* rem: the column grows with the UI scale, so rows keep room for their controls */}
            <div
              key={gid}
              className={clsx("@container mx-auto w-full max-w-[43.75rem]", at.dy && "page-in")}
              style={{ "--dy": `${at.dy}px`, "--dx": 0 } as CSSProperties}
            >
              {info?.settingsReadOnly && (
                <p role="note" className="pb-3 text-13 text-text-2">
                  {t("settings.readOnly")}
                </p>
              )}
              {isError && (
                <div role="alert" className="flex items-center gap-3 py-4 text-13 text-error">
                  <p>{t("settings.loadErr")}</p>
                  <Button onClick={() => void refetch()}>{t("error.retry")}</Button>
                </div>
              )}
              {s && q && (
                <div>
                  {hits.length === 0 && (
                    <p className="py-10 text-text-2">{t("settings.noMatch")}</p>
                  )}
                  {hits.map(({ g, items }) => (
                    <section key={g.id} className="mb-8">
                      <h3 className="mb-1 text-14 font-semibold text-text-1">
                        {t(`grp.${g.id}` as MsgKey)}
                      </h3>
                      <ul>
                        <Glider hoverOnly />
                        {items.map((it) => (
                          <li key={it.path + it.label} className={lineCls}>
                            <button
                              type="button"
                              onClick={() => jump(g.id, it.path)}
                              data-hov
                              className="-mx-3 block w-[calc(100%+1.5rem)] rounded-control px-3 py-2.5 text-left"
                            >
                              <span className="block text-14 font-medium text-text-1">
                                {it.label}
                              </span>
                              <span className="block text-13 text-text-2">{it.desc}</span>
                            </button>
                          </li>
                        ))}
                      </ul>
                    </section>
                  ))}
                </div>
              )}
              {s &&
                !q &&
                subs.map((id) => {
                  const sec = SECTIONS.find((x) => x.id === id)!;
                  return (
                    <section
                      key={id}
                      ref={(el) => flowKids(el)}
                      data-sub={id}
                      aria-labelledby={`sub-${id}`}
                      className="scroll-mt-9 pt-2 [&+&]:mt-12"
                    >
                      <h2
                        id={`sub-${id}`}
                        className={clsx(
                          "-mx-3 rounded-control px-3 text-20 font-semibold text-text-1 transition-colors duration-[var(--dur-hero)]",
                          // a search hit inside this section's own block (vault, friend, remote)
                          flash === `#${id}` && "bg-accent/15",
                        )}
                      >
                        {t(`sec.${id}` as MsgKey)}
                      </h2>
                      <p className="mt-0.5 mb-2 text-13 text-text-2">
                        {t(`set.section.${id}.d` as MsgKey)}
                      </p>
                      {id === "homelab" && <HomeLabSection />}
                      {id === "friend" ? (
                        <FriendGate>
                          {sec.items.map(item)}
                          {sectionExtras[id]?.()}
                        </FriendGate>
                      ) : (
                        <>
                          {sec.items.filter((it) => !hidden(it)).map(item)}
                          {!(id === "remote" && noHost) && sectionExtras[id]?.()}
                        </>
                      )}
                    </section>
                  );
                })}
            </div>
          </div>
          {/* floats over the page and shows only when it has something to say; out of the way (and
            out of the tab order) otherwise */}
          <div
            inert={!bar}
            className={clsx(
              "pointer-events-none absolute inset-x-0 bottom-4 px-10 transition-[opacity,translate] duration-[var(--dur-base)] ease-[var(--ease-out)]",
              !bar && "translate-y-3 opacity-0",
            )}
          >
            <div
              className={clsx(
                "glass mx-auto flex min-h-14 w-full max-w-[43.75rem] items-center gap-2 rounded-full py-2 pr-2 pl-5",
                bar && "pointer-events-auto",
              )}
            >
              <span
                role="status"
                className="mr-auto inline-flex min-w-0 items-center gap-2.5 text-13 text-text-1"
              >
                {!asking && (
                  <i
                    aria-hidden
                    className={clsx(
                      "size-2 shrink-0 rounded-full",
                      clash ? "bg-error" : n ? "bg-warn" : "bg-online",
                    )}
                  />
                )}
                {asking
                  ? t("settings.resetAsk")
                  : clash
                    ? t("settings.fixFirst")
                    : n === 0
                      ? t("settings.saved")
                      : n === 1
                        ? t("settings.unsaved1")
                        : t("settings.unsavedN", { n })}
              </span>
              {asking ? (
                // keyed: fresh buttons, or autoFocus would not run
                <Fragment key="ask">
                  <Button pill autoFocus onClick={closeAsk}>
                    {t("set.cancel")}
                  </Button>
                  <Button
                    pill
                    variant="danger"
                    onClick={() => {
                      if (s && defaults)
                        setAll(
                          resetEdits(
                            defaults,
                            s,
                            GROUPS.flatMap((g) => g.subs).filter(shown),
                            hidden,
                          ),
                        );
                      closeAsk();
                    }}
                  >
                    {t("settings.resetYes")}
                  </Button>
                </Fragment>
              ) : (
                <>
                  <Button
                    pill
                    variant="ghost"
                    disabled={n === 0 || saving}
                    onClick={(e) => {
                      clear();
                      back(e);
                    }}
                  >
                    {t("settings.discard")}
                  </Button>
                  <Button
                    pill
                    variant="primary"
                    disabled={n === 0 || saving || clash}
                    onClick={(e) => {
                      save();
                      back(e);
                    }}
                  >
                    <Check size={16} strokeWidth={1.75} aria-hidden />
                    {t("settings.save")}
                  </Button>
                </>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
