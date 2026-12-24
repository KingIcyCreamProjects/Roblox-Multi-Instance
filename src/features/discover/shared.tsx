import "@/lib/i18n/discover";
import clsx from "clsx";
import { useQueryClient } from "@tanstack/react-query";
import { Gamepad2, RefreshCw, type LucideIcon } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { create } from "zustand";
import { toast } from "@/components/Toasts";
import { Button } from "@/components/ui/Button";
import { emptyTile } from "@/components/ui/Empty";
import { placeIdOf, usePlayBar } from "@/features/playbar/store";
import { onEvent, type RateLimited } from "@/lib/ipc";
import { LOCALE, t } from "@/lib/i18n";

export const FAV_KEY = ["favorites"];
export const RECENTS_KEY = ["recents"];

export type DiscoverTab = "servers" | "games" | "favorites" | "outfits" | "universe";

type D = {
  tab: DiscoverTab;
  /** Servers tab place input */
  place: string;
  /** "View servers" asked the Servers tab to refresh; it clears this when it does (mounted
   * now or later, so the request never depends on the tab being force-mounted) */
  refreshPending: boolean;
  gamesView: "grid" | "list";
  setTab: (t: DiscoverTab) => void;
  setPlace: (p: string) => void;
  viewServers: (placeId: number) => void;
};

export const useDiscover = create<D>((set, get) => ({
  tab: "games",
  place: "",
  refreshPending: false,
  gamesView: "grid",
  setTab: (tab) => {
    // An empty place input picks up the Play bar destination's place id.
    const id = placeIdOf(usePlayBar.getState().destination);
    set({ tab, ...(tab === "servers" && !get().place && id ? { place: String(id) } : {}) });
  },
  setPlace: (place) => set({ place }),
  viewServers: (placeId) => set({ tab: "servers", place: String(placeId), refreshPending: true }),
}));

/** Put a destination in the Play bar and say so (the toast region is a live region). */
export function sendToBar(destination: string, name: string) {
  usePlayBar.getState().setDestination(destination);
  toast(t("dest.set", { name }));
}

export async function copyText(text: string, what: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast(t("copy.done", { what }));
  } catch (e) {
    toast(t("copy.failed", { reason: e instanceof Error ? e.message : String(e) }));
  }
}

/** The job id comes from Roblox: encoded, never pasted into the URL as is. */
export const joinLink = (placeId: number, jobId: string) => {
  const u = new URL("https://www.roblox.com/games/start");
  u.searchParams.set("placeId", String(placeId));
  u.searchParams.set("gameInstanceId", jobId);
  return u.href;
};

let compact: Intl.NumberFormat | undefined;
export const fmtCount = (n: number) =>
  (compact ??= new Intl.NumberFormat(LOCALE, {
    notation: "compact",
    maximumFractionDigits: 1,
  })).format(n);
export const fmtPct = (r: number) => `${Math.round(r * 100)}%`;

/** useState that is still there when the page opens again: the Shell unmounts it on every tab
 * change ("Select an account first" sends people to Accounts and back). It sits in the query
 * cache, so it goes 5 minutes after the page was left. No `key`: plain useState. */
export function useKept<T>(key: string | null, init: T | (() => T)) {
  const qc = useQueryClient();
  const [v, set] = useState<T>(
    () =>
      (key ? qc.getQueryData<T>(["kept", key]) : undefined) ??
      (init instanceof Function ? init() : init),
  );
  const last = useRef(v);
  last.current = v;
  useEffect(
    () => () => {
      if (key) qc.setQueryData(["kept", key], last.current);
    },
    [qc, key],
  );
  return [v, set] as const;
}

export function useDebounced<T>(value: T, ms: number) {
  const [v, setV] = useState(value);
  useEffect(() => {
    const h = setTimeout(() => setV(value), ms);
    return () => clearTimeout(h);
  }, [value, ms]);
  return v;
}

/** True while Roblox told us to back off (roblox://ratelimited), on any host: the longest
 * announced wait wins, so a short backoff on one host never hides a long one on another. */
export function useRateLimited() {
  const [until, setUntil] = useState(0);
  useEffect(
    () =>
      onEvent<RateLimited>("roblox://ratelimited", (e) =>
        setUntil((u) => Math.max(u, Date.now() + e.retryInMs)),
      ),
    [],
  );
  useEffect(() => {
    if (!until) return;
    const h = setTimeout(() => setUntil(0), Math.max(0, until - Date.now()));
    return () => clearTimeout(h);
  }, [until]);
  return until > 0;
}

/** Image: a pulsing placeholder while it loads, a quiet icon when the url is missing or fails.
 * Decorative (alt=""). */
export function Thumb({
  src,
  className,
  children,
}: {
  src: string | null;
  className?: string;
  children?: ReactNode;
}) {
  // the src that failed: a new src gets a fresh try
  const [failed, setFailed] = useState<string | null>(null);
  const broken = failed === src;
  return (
    <div className={clsx("relative overflow-hidden bg-surface-3", className)}>
      {src && !broken ? (
        <>
          <img
            src={src}
            alt=""
            loading="lazy"
            decoding="async"
            draggable={false}
            // fades in once loaded; an image already in the cache shows at once
            ref={(el) => {
              if (el?.complete) el.dataset.on = "";
            }}
            onLoad={(e) => (e.currentTarget.dataset.on = "")}
            onError={() => setFailed(src)}
            className="peer absolute inset-0 size-full object-cover opacity-0 transition-opacity duration-[var(--dur-base)] data-on:opacity-100"
          />
          <span className="absolute inset-0 animate-pulse bg-surface-3 peer-data-on:hidden" />
        </>
      ) : (
        <span className="absolute inset-0 grid place-items-center text-text-3">
          <Gamepad2
            strokeWidth={1.5}
            aria-hidden
            className="size-[40%] max-h-[24px] max-w-[24px]"
          />
        </span>
      )}
      {children}
    </div>
  );
}

/** List on the left, glass side panel on the right (the Accounts layout). */
export function Split({
  list,
  panel,
  label,
}: {
  list: ReactNode;
  panel: ReactNode;
  label: string;
}) {
  return (
    <div className="flex h-full min-h-0 gap-4 px-7 pt-1 pb-3">
      <section aria-label={label} className="flex min-w-0 flex-1 flex-col">
        {list}
      </section>
      <aside
        aria-label={t("discover.details")}
        className="glass-panel w-[clamp(300px,34%,25rem)] shrink-0 rounded-panel"
      >
        <div className="fade-b flex h-full flex-col gap-4 overflow-y-auto p-[1.375rem]">
          {panel}
        </div>
      </aside>
    </div>
  );
}

export const PanelEmpty = ({ children }: { children: ReactNode }) => (
  <p className="m-auto max-w-[28ch] pb-8 text-center text-13 text-balance text-text-3">
    {children}
  </p>
);

export function PanelTitle({ title, sub }: { title: ReactNode; sub?: ReactNode }) {
  return (
    <div className="min-w-0">
      <h2 className="line-clamp-2 text-20 leading-tight break-words font-semibold text-text-1">
        {title}
      </h2>
      {sub && <p className="mt-0.5 truncate text-12 text-text-3">{sub}</p>}
    </div>
  );
}

/** Label and value rows of a side panel. */
export function Kv({ rows }: { rows: [string, ReactNode][] }) {
  return (
    <dl className="grid grid-cols-[4.5rem_1fr] gap-x-3 gap-y-1.5 text-13">
      {rows.map(([k, v]) => (
        <div key={k} className="contents">
          <dt className="text-text-3">{k}</dt>
          <dd data-selectable className="min-w-0 truncate text-text-1 tnum">
            {v}
          </dd>
        </div>
      ))}
    </dl>
  );
}

export const FieldLabel = ({ children }: { children: ReactNode }) => (
  <span className="text-12 font-medium text-text-2">{children}</span>
);

/** A list row that can be picked (`data-hov`, in a box with a `Glider`).
 * Inset ring: these rows sit flush against their scroller, which clips an outer one. */
export const pickRowCls =
  "rounded-control text-left focus-visible:shadow-[inset_0_0_0_2px_var(--accent-text)]";

export const inputCls =
  "h-[var(--control-h)] min-w-0 rounded-control bg-field px-2.5 text-13 text-text-1 shadow-[inset_0_0_0_1px_var(--hairline)] transition-shadow duration-[var(--dur-quick)] placeholder:text-text-3 hover:shadow-[inset_0_0_0_1px_var(--hairline-strong)] focus-visible:shadow-[var(--focus-ring)] disabled:opacity-40";

export function ErrorLine({
  message,
  busy,
  retry,
}: {
  message: string;
  /** the retry is running: the line stays (and keeps focus) until its answer */
  busy?: boolean;
  retry: () => void;
}) {
  return (
    <div role="alert" className="flex flex-col items-start gap-3 py-10">
      <p className="text-14 text-text-1">{message}</p>
      <Button aria-busy={busy || undefined} onClick={() => !busy && retry()}>
        <RefreshCw size={14} strokeWidth={1.75} className={clsx(busy && "animate-spin")} />
        {t("error.retry")}
      </Button>
    </div>
  );
}

/** Nothing to list. With an `icon` it stands in the middle of the empty list. */
export function Quiet({ icon: Icon, children }: { icon?: LucideIcon; children: ReactNode }) {
  if (!Icon) return <p className="py-10 text-14 text-text-2">{children}</p>;
  return (
    <div className="flex min-h-[min(100%,24rem)] flex-col items-center justify-center gap-4 py-8 text-center">
      <span className={clsx(emptyTile, "size-14")}>
        <Icon size={24} strokeWidth={1.5} aria-hidden />
      </span>
      <p className="max-w-[44ch] text-14 text-balance text-text-2">{children}</p>
    </div>
  );
}

/** Roving tabindex for a horizontal strip: one Tab stop, ←/→ (↑/↓, Home/End) move between items. */
export function useRoving(count: number) {
  const [cur, setCur] = useState(0);
  const at = Math.min(cur, Math.max(0, count - 1));
  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    const items = [...e.currentTarget.querySelectorAll<HTMLElement>("[data-strip-item]")];
    const i = items.indexOf(document.activeElement as HTMLElement);
    if (i < 0) return;
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    const next = e.key === "Home" ? 0 : e.key === "End" ? items.length - 1 : step ? i + step : null;
    if (next === null) return;
    e.preventDefault();
    items[Math.min(items.length - 1, Math.max(0, next))]?.focus();
  };
  /** spread on each item */
  const item = (i: number) => ({
    "data-strip-item": true,
    tabIndex: i === at ? 0 : -1,
    onFocus: () => setCur(i),
  });
  return { onKeyDown, item };
}
