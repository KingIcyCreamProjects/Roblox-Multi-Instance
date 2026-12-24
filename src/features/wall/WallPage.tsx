import "@/lib/i18n/wall";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { MonitorPlay, Moon, UserRound } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { createPortal } from "react-dom";
import { useUi } from "@/app/store";
import { useSettings } from "@/app/useSettings";
import { Button } from "@/components/ui/Button";
import { Avatar } from "@/features/accounts/Avatar";
import { label } from "@/features/accounts/model";
import { useAccounts } from "@/features/accounts/useAccounts";
import { t } from "@/lib/i18n";
import { call, errMessage, type AccountView, type WallClient, type WatcherClient } from "@/lib/ipc";
import { reportError } from "@/lib/report";
import { holes, layout, shape, type Rect } from "./layout";
import { Picture } from "./Picture";

const GAP = 12;
/** Radius of a tile's corners (`rounded-panel`), of its picture and of the hole in front of it. */
const R = 12;

/** Every running client with a live picture; one click brings it to the front. */
export function WallPage() {
  const { data, error, refetch } = useQuery({
    queryKey: ["wall"],
    queryFn: () => call("wall_list"),
    // which clients run; what is in front and who is quiet, Rust says at once (`state_changed`)
    refetchInterval: 1000,
    // the next visit starts with new pictures, not with what an old answer said about them
    gcTime: 0,
    meta: { silent: true },
  });
  const { data: showNames } = useSettings((s) => s.ui.showUsernames);
  if (error && !data)
    return (
      <div role="alert" className="flex flex-col items-start gap-3 px-13 pt-12">
        <p className="text-14 text-text-1">{errMessage(error)}</p>
        <Button onClick={() => void refetch()}>{t("error.retry")}</Button>
      </div>
    );
  if (!data) return null;
  if (!data.clients.length) return <Empty />;
  const hidden = showNames === false;
  const wayland = data.clients.some((c) => c.blind === "wayland");
  return (
    <div className="flex h-full flex-col px-7 pt-5 pb-7">
      <div className="flex items-baseline gap-3 px-1 pb-3">
        <h1 className="text-20 font-semibold text-text-1">{t("wall.title")}</h1>
        <p className="min-w-0 truncate text-13 text-text-2">{t("wall.desc")}</p>
      </div>
      {data.note === "permission" && <Allow />}
      {data.note === "old" && <Line>{t(oldKey())}</Line>}
      {hidden && <Line>{t("wall.private")}</Line>}
      {wayland && <Line>{t("wall.wayland")}</Line>}
      <Tiles clients={data.clients} rate={data.rate} covered={hidden || !!data.note} />
    </div>
  );
}

const oldKey = () => (navigator.userAgent.includes("Mac") ? "wall.old.macos" : "wall.old.windows");

function Line({ children }: { children: string }) {
  return (
    <p role="note" className="px-1 pb-3 text-13 text-text-2">
      {children}
    </p>
  );
}

function Allow() {
  const [asked, setAsked] = useState(false);
  return (
    <div
      role="note"
      className="glass-panel mb-3 flex items-center gap-4 rounded-panel py-2 pr-2 pl-4"
    >
      <p className="min-w-0 flex-1 text-13 text-text-2">
        {t(asked ? "wall.allowed" : "wall.allow")}
      </p>
      <Button
        variant={asked ? "secondary" : "primary"}
        onClick={() => {
          setAsked(true);
          void call("wall_allow").catch(reportError);
        }}
      >
        {t(asked ? "wall.allowed.go" : "wall.allow.go")}
      </Button>
    </div>
  );
}

function Empty() {
  return (
    <div className="grid h-full place-items-center px-8">
      <div className="flex max-w-130 flex-col items-center text-center">
        <span className="grid size-18 place-items-center rounded-panel bg-surface-3 text-text-1 shadow-[inset_0_0_0_1px_var(--hairline-strong),inset_0_1px_0_var(--sheen),var(--shadow-float)]">
          <MonitorPlay size={32} strokeWidth={1.5} aria-hidden />
        </span>
        <h1 className="mt-6 text-28 leading-tight font-semibold tracking-[-0.02em] text-balance text-text-1">
          {t("wall.empty")}
        </h1>
        <p className="mt-2.5 max-w-[42ch] text-14 text-text-2">{t("wall.empty.d")}</p>
        <Button pill className="mt-6 text-14" onClick={() => useUi.getState().go("accounts")}>
          {t("wall.empty.go")}
        </Button>
      </div>
    </div>
  );
}

function useSize(ref: RefObject<HTMLElement | null>) {
  const [size, setSize] = useState({ w: 0, h: 0 });
  useLayoutEffect(() => {
    const el = ref.current!;
    const read = () => setSize({ w: el.clientWidth, h: el.clientHeight });
    read();
    const watch = new ResizeObserver(read);
    watch.observe(el);
    return () => watch.disconnect();
  }, [ref]);
  return size;
}

/** Pixels of the screen per pixel of the page: another number on a monitor with another scaling,
 * while the page keeps its size. */
function useScale() {
  const [k, setK] = useState(window.devicePixelRatio);
  useEffect(() => {
    const same = window.matchMedia(`(resolution: ${k}dppx)`);
    const read = () => setK(window.devicePixelRatio);
    same.addEventListener("change", read);
    return () => same.removeEventListener("change", read);
  }, [k]);
  return k;
}

function Tiles({
  clients,
  rate,
  covered,
}: {
  clients: WallClient[];
  rate: number | null;
  covered: boolean;
}) {
  const box = useRef<HTMLDivElement>(null);
  const { w, h } = useSize(box);
  const scale = useScale();
  const aspect = shape(clients);
  const rects = useMemo(
    () => layout(clients.length, w, h, aspect, GAP),
    [clients.length, w, h, aspect],
  );
  const { data: list } = useAccounts();
  const byId = useMemo(() => new Map(list?.accounts.map((a) => [a.id, a])), [list]);
  const { data: watched } = useQuery({
    queryKey: ["watcherStatus"],
    queryFn: () => call("watcher_status"),
    select: (s) => s.clients.filter((c) => c.atCheck || c.lost),
    meta: { silent: true },
  });
  // macOS shows its recording sign until the pictures end
  const asks = rate !== null && !covered;
  useEffect(() => {
    if (asks) return () => void tell(() => call("wall_stop"));
  }, [asks]);
  return (
    <div ref={box} className="relative min-h-0 flex-1">
      {rate === null && !covered && (
        <Behind box={box} clients={clients} rects={rects} scale={scale} />
      )}
      {clients.map((c, i) => {
        const at = rects[i];
        return (
          at && (
            <Tile
              key={c.pid}
              c={c}
              a={byId.get(c.accountId ?? "")}
              at={at}
              rate={rate}
              covered={covered}
              stuck={watched?.find((w) => w.pid === c.pid)}
            />
          )
        );
      })}
    </div>
  );
}

function Tile({
  c,
  a,
  at,
  rate,
  covered,
  stuck,
}: {
  c: WallClient;
  a?: AccountView;
  at: Rect;
  rate: number | null;
  covered: boolean;
  /** at the bot check, or cut off from its game */
  stuck?: WatcherClient;
}) {
  const [painted, setPainted] = useState(false);
  const live = !covered && (rate === null ? c.picture : painted);
  // a tile of a big wall: the name alone
  const small = at.w < 230;
  const state = stuck
    ? t(stuck.atCheck ? "wall.check" : "wall.lost")
    : a?.presence?.state === "in_game"
      ? (a.presence.gameName ?? t("presence.inGame"))
      : t("wall.running");
  return (
    <button
      type="button"
      onClick={() => void call("wall_front", { pid: c.pid }).catch(reportError)}
      data-front={c.front || undefined}
      className="wall-tile absolute overflow-hidden rounded-panel text-left"
      style={{ left: at.x, top: at.y, width: at.w, height: at.h }}
    >
      {rate !== null && !covered && c.blind !== "wayland" && (
        <Picture pid={c.pid} width={at.w} rate={rate} onPaint={setPainted} />
      )}
      {/* until its picture is there: who it is */}
      <span
        className={clsx(
          "wall-cover absolute inset-0 flex flex-col items-center justify-center gap-3 pb-6 transition-opacity duration-[var(--dur-hero)]",
          live && "opacity-0",
        )}
      >
        {a ? (
          <Avatar a={a} size={small ? 36 : 64} round />
        ) : (
          <UserRound size={small ? 24 : 36} strokeWidth={1.25} aria-hidden />
        )}
        {!live && !small && c.blind === "away" && (
          <span className="text-12 text-on-image-2">{t("wall.away")}</span>
        )}
      </span>
      <span className="wall-scrim absolute inset-x-0 bottom-0 flex items-end gap-2.5 px-3 pt-10 pb-2.5">
        {a && live && !small && <Avatar a={a} size={30} round />}
        <span className="min-w-0 flex-1">
          <span
            data-pii={!!a || undefined}
            className={clsx(
              "block truncate font-semibold text-on-image",
              small ? "text-12" : "text-14 leading-tight",
            )}
          >
            {a ? label(a) : t("wall.unknown")}
          </span>
          {(!small || stuck) && (
            <span
              className={clsx(
                "block truncate text-12",
                stuck ? "font-semibold text-[var(--p-amber)]" : "text-on-image-2",
              )}
            >
              {state}
            </span>
          )}
        </span>
        {c.quiet && (
          <span
            title={t("wall.quiet.d")}
            className="flex shrink-0 items-center gap-1 self-end text-12 text-on-image-2"
          >
            <Moon size={13} strokeWidth={2} aria-hidden />
            <span className={clsx(small && "sr-only")}>{t("wall.quiet")}</span>
          </span>
        )}
      </span>
      {c.front && <span className="sr-only">{t("wall.front")}</span>}
    </button>
  );
}

/** Tells Rust in the order things happened: a page that closes and opens again must not end closed. */
let told: Promise<unknown> = Promise.resolve();
const tell = (f: () => Promise<unknown>) => (told = told.then(f).catch(reportError));

/** Windows draws the pictures behind this page. It gets told where, and the tint of the window opens
 * a hole for each. */
function Behind({
  box,
  clients,
  rects,
  scale: k,
}: {
  box: RefObject<HTMLElement | null>;
  clients: WallClient[];
  rects: Rect[];
  scale: number;
}) {
  const [win, setWin] = useState<HTMLElement | null>(null);
  const [at, setAt] = useState<{ w: number; h: number; rects: Rect[] }>();
  useEffect(() => {
    // not while the page still glides in
    let on = true;
    const page = box.current!.closest(".page-in");
    const moving = page?.getAnimations?.().map((a) => a.finished.catch(() => {})) ?? [];
    void Promise.all(moving).then(
      () => on && setWin(box.current!.closest<HTMLElement>(".app-win")),
    );
    return () => {
      on = false;
      tell(() => call("wall_stop"));
    };
  }, [box]);
  useLayoutEffect(() => {
    if (!win) return;
    win.dataset.wall = "";
    return () => void delete win.dataset.wall;
  }, [win]);
  const pids = clients.map((c) => c.pid).join();
  useLayoutEffect(() => {
    if (!win) return;
    const [o, b] = [win.getBoundingClientRect(), box.current!.getBoundingClientRect()];
    // on whole pixels of the screen, as the browser draws the tiles: no blurred edge
    const snap = (v: number) => Math.round(v * k) / k;
    const moved = rects.map((r) => {
      const [x, y] = [snap(r.x + b.x - o.x), snap(r.y + b.y - o.y)];
      return { x, y, w: snap(r.x + b.x - o.x + r.w) - x, h: snap(r.y + b.y - o.y + r.h) - y };
    });
    setAt({ w: o.width, h: o.height, rects: moved });
    const tiles = pids.split(",").flatMap((pid, i) => {
      const r = moved[i];
      return r ? { pid: +pid, x: r.x * k, y: r.y * k, w: r.w * k, h: r.h * k, r: R * k } : [];
    });
    tell(() => call("wall_show", { tiles }));
  }, [win, box, rects, pids, k]);
  if (!win || !at) return null;
  const path = holes(at.w, at.h, at.rects, R);
  return createPortal(
    <div aria-hidden className="wall-tint" style={{ clipPath: `path(evenodd, "${path}")` }} />,
    win,
  );
}
