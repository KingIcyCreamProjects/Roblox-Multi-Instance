import * as Tooltip from "@radix-ui/react-tooltip";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import { Check, ChevronUp, Grid2X2, Play, TriangleAlert, X } from "lucide-react";
import { AnimatePresence, useReducedMotionConfig } from "motion/react";
import * as m from "motion/react-m";
import { createPortal } from "react-dom";
import { toast } from "@/components/Toasts";
import {
  memo,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useUi } from "@/app/store";
import { Button } from "@/components/ui/Button";
import { Avatar } from "@/features/accounts/Avatar";
import { useDestName } from "@/features/accounts/DestLabel";
import { useAccounts } from "@/features/accounts/useAccounts";
import {
  call,
  type AccountView,
  type AccountsList,
  type LaunchMode,
  type LaunchTarget,
} from "@/lib/ipc";
import { lazyReady } from "@/lib/lazyReady";
import { DUR, EASE, MotionFeatures } from "@/lib/motion";
import { useSeen } from "@/lib/useSeen";

const GridPopover = lazyReady(() =>
  import("@/features/grid/GridPopover").then((m) => m.GridPopover),
);
const PlayOnce = lazyReady(() => import("./PlayOnce").then((m) => m.PlayOnce));
import { t } from "@/lib/i18n";
import { namesServer, targetFromBar, usePlayBar } from "./store";
import { launchBlocked, useBatchStates, useLaunch, usePlay } from "./usePlay";

function Tip({ text, children }: { text: string | null; children: ReactNode }) {
  // Root + Trigger always render so toggling text never remounts (and unfocuses) the child.
  return (
    <Tooltip.Root>
      <Tooltip.Trigger asChild>{children}</Tooltip.Trigger>
      {text && (
        <Tooltip.Portal>
          <Tooltip.Content
            side="top"
            sideOffset={8}
            className="glass z-50 max-w-72 rounded-chip px-2 py-1 text-12 text-text-1"
          >
            {text}
          </Tooltip.Content>
        </Tooltip.Portal>
      )}
    </Tooltip.Root>
  );
}

// ---- Play button / progress capsule ----

const MAX_STACK = 5;

/** One avatar in the capsule. With motion, a fixed clone flies from the row (transform only,
 * in a portal so the capsule's overflow can't clip it); the slot shows once it lands. */
function Slot({ a, launched, fly }: { a: AccountView; launched: boolean; fly: boolean }) {
  const ref = useRef<HTMLSpanElement>(null);
  const [flight, setFlight] = useState<{
    left: number;
    top: number;
    dx: number;
    dy: number;
    s: number;
  } | null>(null);
  const [landed, setLanded] = useState(!fly);
  // motion turned off mid-flight: just show it
  const shown = landed || !fly;
  useLayoutEffect(() => {
    if (!fly) return;
    // every new slot widens the capsule, which morphs for DUR.move: wait it out so the landing
    // spot is where the slot ends up, not where it is mid-morph
    const id = setTimeout(() => {
      const from = document
        .getElementById(`row-${a.id}`)
        ?.querySelector("[data-avatar]")
        ?.getBoundingClientRect();
      const to = ref.current?.getBoundingClientRect();
      if (from?.width && to?.width)
        setFlight({
          left: to.left,
          top: to.top,
          dx: from.left - to.left,
          dy: from.top - to.top,
          s: from.width / to.width,
        });
      else setLanded(true); // row scrolled away: just appear
    }, DUR.move * 1000);
    return () => clearTimeout(id);
  }, [a.id, fly]);
  return (
    <span className="relative -ml-2 shrink-0 first:ml-0">
      <span
        ref={ref}
        data-testid="slot"
        className={clsx("block rounded-control ring-2 ring-accent", !shown && "opacity-0")}
      >
        <Avatar a={a} size={24} />
      </span>
      {launched && shown && (
        <Check
          size={10}
          strokeWidth={3.5}
          aria-hidden
          data-testid="tick"
          className="absolute -right-[4px] -bottom-[4px] z-10 rounded-full bg-accent-ink p-px text-accent"
        />
      )}
      {flight &&
        !shown &&
        createPortal(
          <m.span
            data-testid="flyer"
            aria-hidden
            className="pointer-events-none fixed z-[60] block rounded-control"
            style={{ left: flight.left, top: flight.top, transformOrigin: "0 0" }}
            initial={{ x: flight.dx, y: flight.dy, scale: flight.s }}
            animate={{ x: 0, y: 0, scale: 1 }}
            transition={{ duration: DUR.hero, ease: EASE }}
            onAnimationComplete={() => setLanded(true)}
          >
            <Avatar a={a} size={24} />
          </m.span>,
          document.body,
        )}
    </span>
  );
}

/** `batch` and `states` come from PlayButton: it owns the pill's `layout` node, and Motion only
 * animates the pill's width when that component renders with the new content. */
function Capsule({
  batch,
  states,
  focusCancel,
}: {
  batch: NonNullable<ReturnType<typeof useLaunch.getState>["batch"]>;
  states: NonNullable<ReturnType<typeof useBatchStates>>;
  focusCancel: boolean;
}) {
  const accounts = useAccounts().data?.accounts ?? [];
  const { cancel } = usePlay();
  const reduced = !!useReducedMotionConfig();
  const total = batch.ids.length;
  const started = batch.ids.filter((id) => states[id] && states[id] !== "queued");
  // already started when the capsule mounts (a route change mid-launch): shown, not flown again
  const [seen] = useState(() => new Set(started));
  const d = batch.done;
  if (d) {
    const bad = d.failed + d.cancelled;
    const Icon = d.launched ? Check : TriangleAlert;
    return (
      <m.span
        key="done"
        initial={{ opacity: 0, scale: 0.9 }}
        animate={{ opacity: 1, scale: 1 }}
        transition={{ duration: DUR.base, ease: EASE }}
        className="flex min-w-0 items-center gap-2 px-4 text-14 font-semibold text-accent-ink tnum"
      >
        <Icon size={16} strokeWidth={2.5} aria-hidden className="shrink-0" />
        <span className="truncate">
          {bad
            ? t("launch.summary", { ok: d.launched, bad })
            : t("launch.allOk", { n: d.launched })}
        </span>
      </m.span>
    );
  }
  const byId = new Map(accounts.map((a) => [a.id, a]));
  // batch order, first MAX_STACK only: new avatars append, nothing shifts
  const stack = started.slice(0, MAX_STACK).flatMap((id) => byId.get(id) ?? []);
  const more = started.length - stack.length;
  const progress = { n: Math.max(1, started.length), total };
  return (
    <m.span
      key="run"
      layout="position"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ duration: DUR.base, delay: 0.06, ease: EASE }}
      className={clsx(
        "flex min-w-0 items-center gap-3 pr-1.5 text-13 font-medium text-accent-ink @max-[52rem]:gap-2",
        stack.length ? "pl-2" : "pl-4",
      )}
    >
      {/* clipped first when the bar is tight; text and Cancel never are */}
      {stack.length > 0 && (
        <span className="flex min-w-0 shrink items-center overflow-hidden py-1 pr-1 pl-0.5">
          {stack.map((a) => (
            <Slot
              key={a.id}
              a={a}
              launched={states[a.id] === "launched"}
              fly={!reduced && !seen.has(a.id)}
            />
          ))}
          {more > 0 && <span className="ml-1 shrink-0 tnum">+{more}</span>}
        </span>
      )}
      <span className="shrink-0 whitespace-nowrap tnum">
        <span className="@max-[52rem]:hidden">{t("launch.progress", progress)}</span>
        <span className="hidden @max-[52rem]:inline">{t("launch.progressShort", progress)}</span>
      </span>
      {!batch.reserve && (
        <button
          type="button"
          autoFocus={focusCancel}
          aria-disabled={!!batch.cancel}
          onClick={cancel}
          className="h-7 shrink-0 rounded-full bg-accent-ink/12 px-3 text-13 font-semibold text-accent-ink transition-colors duration-[var(--dur-quick)] hover:bg-accent-ink/20 aria-disabled:opacity-50"
        >
          {t("launch.cancel")}
        </button>
      )}
    </m.span>
  );
}

const hasTarget = (x?: LaunchTarget | null) => !!(x?.placeId || x?.privateLink);
/** Saved destinations: the account's own, else its group's. */
const hasSavedTarget = (a: AccountView, groupTargets: Record<string, LaunchTarget> = {}) =>
  hasTarget(a.launchTarget) || hasTarget(groupTargets[a.group]);

function blockReason(
  selCount: number,
  allPending: boolean,
  bar: { destination: string; server: string; mode: LaunchMode },
  caps: { launch: boolean; launchReason: string | null } | undefined,
  installed: boolean | undefined,
): string | null {
  if (!selCount) return t("play.noneSelected");
  if (caps && !caps.launch) return caps.launchReason ?? t("play.unsupported");
  if (installed === false) return t("play.noRoblox");
  // nobody signed in yet: every launch would fail (some signed in: the rest report in the summary)
  if (allPending) return t("session.pendingLong");
  // no game: accounts with a saved target go there, the rest open Roblox's home screen
  if (!bar.destination.trim()) return null;
  // a bar destination plays every selected account there
  if (bar.mode === "specific" && !bar.server.trim() && !namesServer(bar.destination))
    return t("play.noServer");
  return null;
}

function PlayButton({
  reason,
  home,
  onPlay,
}: {
  reason: string | null;
  /** no game anywhere: Play opens Roblox's home screen */
  home: boolean;
  onPlay: (fromButton: boolean) => void;
}) {
  const ids = useUi((u) => u.sel.ids);
  const batch = useLaunch((s) => s.batch);
  const states = useBatchStates();
  const running = !!batch;
  // the last play came from a focused Play button (not Enter, menus, tray or an adopted batch)
  const hadFocus = useLaunch((s) => s.focus);
  const btn = useRef<HTMLButtonElement>(null);
  const reasonId = useId();
  const wasRunning = useRef(running);
  // back to Play after the settle, unless focus moved somewhere on purpose
  useEffect(() => {
    const idle = !document.activeElement || document.activeElement === document.body;
    if (wasRunning.current && !running && hadFocus && idle) btn.current?.focus();
    wasRunning.current = running;
  }, [running, hadFocus]);
  return (
    <MotionFeatures>
      <m.div
        layout
        transition={{ duration: DUR.move, ease: EASE }}
        className={clsx(
          "flex h-10 max-w-80 items-center overflow-hidden transition-colors duration-[var(--dur-base)]",
          running ? "min-w-42 shrink" : "shrink-0", // min fits one avatar + "n of N" + Cancel
          // blocked drops the accent, like Button's disabled primary (low-opacity accent reads muddy)
          reason && !running ? "bg-surface-3" : "bg-accent",
        )}
        style={{ borderRadius: 999 }}
      >
        {batch ? (
          <Capsule batch={batch} states={states ?? {}} focusCancel={hadFocus} />
        ) : (
          <Tip text={reason}>
            <m.button
              ref={btn}
              layout="position"
              type="button"
              aria-disabled={!!reason}
              aria-describedby={reason ? reasonId : undefined}
              onClick={(e) => onPlay(document.activeElement === e.currentTarget)}
              className={clsx(
                // rounded like the pill that clips it, or the inset ring shows as two cut lines
                "inline-flex h-10 min-w-0 items-center gap-2 rounded-full px-5 text-14 font-semibold whitespace-nowrap text-accent-ink transition-colors duration-[var(--dur-quick)] hover:bg-accent-hover focus-visible:shadow-[inset_0_0_0_2px_var(--on-image)] active:bg-accent-press",
                reason &&
                  "cursor-not-allowed text-text-3 hover:bg-transparent focus-visible:shadow-[inset_0_0_0_2px_var(--accent-text)] active:bg-transparent",
              )}
            >
              <Play
                size={16}
                strokeWidth={2.25}
                fill="currentColor"
                aria-hidden
                className="shrink-0"
              />
              <span className="truncate">
                {t(`playbar.${home ? "home" : "play"}${ids.length > 1 ? "N" : ""}`, {
                  n: ids.length,
                })}
              </span>
            </m.button>
          </Tip>
        )}
        {reason && !running && (
          <span id={reasonId} className="sr-only">
            {reason}
          </span>
        )}
      </m.div>
    </MotionFeatures>
  );
}

/** Mounted only while blocked, so a dismiss lasts until the next time it is blocked. */
function MultiBanner({ msg = t("play.multiBlocked") }: { msg?: string }) {
  const [gone, setGone] = useState(false);
  if (gone) return null;
  return (
    <div
      role="note"
      className="flex animate-fade-in items-center gap-3 border-t border-hairline bg-surface-1 px-4 py-2 text-13 text-text-2"
    >
      <TriangleAlert size={14} strokeWidth={1.75} aria-hidden className="shrink-0 text-warn" />
      <p className="flex-1">{msg}</p>
      <button
        type="button"
        aria-label={t("error.dismiss")}
        onClick={() => setGone(true)}
        className="inline-grid size-7 place-items-center rounded-control text-text-3 transition-colors duration-[var(--dur-quick)] hover:bg-surface-3 hover:text-text-1"
      >
        <X size={14} strokeWidth={1.75} />
      </button>
    </div>
  );
}

export const PlayBar = memo(function PlayBar() {
  const { play } = usePlay();
  const destination = usePlayBar((s) => s.destination);
  const server = usePlayBar((s) => s.server);
  const mode = usePlayBar((s) => s.mode);
  const ids = useUi((u) => u.sel.ids);
  // Primitive selector: presence ticks never re-render PlayBar while selection/targets are unchanged.
  const selectSummary = useCallback(
    (l: AccountsList) => {
      if (!ids.length) return "0|0|0";
      const idSet = new Set(ids);
      const groupTargets = l.groupTargets ?? {};
      let count = 0;
      let allPending = true;
      let hasSaved = false;
      for (const a of l.accounts) {
        if (!idSet.has(a.id)) continue;
        count++;
        if (a.session !== "pending") allPending = false;
        if (!hasSaved && hasSavedTarget(a, groupTargets)) hasSaved = true;
      }
      return `${count}|${count > 0 && allPending ? 1 : 0}|${hasSaved ? 1 : 0}`;
    },
    [ids],
  );
  const { data: selSummary = "0|0|0" } = useAccounts(selectSummary);
  const [countStr, pendingStr, savedStr] = selSummary.split("|");
  const selCount = Number(countStr);
  const allPending = pendingStr === "1";
  const hasSaved = savedStr === "1";
  const { data: caps } = useQuery({
    queryKey: ["caps"],
    queryFn: () => call("platform_capabilities"),
  });
  const { data: rbx } = useQuery({
    queryKey: ["roblox"],
    queryFn: () => call("roblox_status"),
    staleTime: 30_000,
    // nothing signals Roblox closing: poll only while a multi-instance banner waits on it
    refetchInterval: (q) =>
      q.state.data?.multiBlockedByRunningRoblox || q.state.data?.multiReleasePending ? 5000 : false,
    meta: { silent: true },
  });
  const qc = useQueryClient();
  const [gridOpen, setGridOpen] = useState(false);
  const gridSeen = useSeen(gridOpen);
  const reason = blockReason(
    selCount,
    allPending,
    { destination, server, mode },
    caps,
    rbx?.installed,
  );
  const running = useLaunch((s) => !!s.batch);
  const [onceOpen, setOnceOpen] = useState(false);
  // a launch from elsewhere closes Play once: no popover (and autoFocus) popping back later
  if (running && onceOpen) setOnceOpen(false);
  const wrap = useRef<HTMLDivElement>(null);
  const chevron = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!onceOpen) return;
    const away = (e: PointerEvent) => {
      if (!wrap.current?.contains(e.target as Node)) setOnceOpen(false);
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [onceOpen]);
  const destName = useDestName(targetFromBar(destination, "", "any"));
  // Play click: when blocked, say why (toasts are a live region)
  const tryPlay = (fromButton = false) => {
    if (reason) {
      launchBlocked(qc); // refetch caps + status: Roblox may be installed by now
      return void toast(reason);
    }
    play(ids, { focus: fromButton });
  };
  return (
    <>
      {rbx?.multiBlockedByRunningRoblox && <MultiBanner />}
      {rbx?.multiReleasePending && <MultiBanner key="pending" msg={t("play.multiPending")} />}
      {rbx?.multiInProcess && <MultiBanner key="inproc" msg={t("play.multiInProcess")} />}
      <div
        ref={wrap}
        className="relative shrink-0"
        onKeyDown={(e) => {
          if (e.key !== "Escape" || !onceOpen) return;
          setOnceOpen(false);
          chevron.current?.focus();
        }}
      >
        {/* outside the bar: a nested backdrop-filter would blur only the bar */}
        <MotionFeatures>
          <AnimatePresence>
            {onceOpen && !running && (
              <PlayOnce
                reasonFor={(bar) =>
                  blockReason(selCount, allPending, bar, caps, rbx?.installed) ??
                  // a server with no destination would be dropped (home screen): ask for the game
                  (bar.mode === "specific" && bar.server.trim() && !bar.destination.trim()
                    ? t("dest.invalid")
                    : null)
                }
                onPlay={(bar) => {
                  setOnceOpen(false);
                  // focus: the popover's Play is gone, so focus goes on to Cancel, then back to Play
                  play(ids, {
                    dest: bar.destination,
                    mode: bar.mode,
                    server: bar.server,
                    focus: true,
                  });
                }}
              />
            )}
          </AnimatePresence>
        </MotionFeatures>
        <div className="@container glass-panel mx-7 mb-5 flex h-14 shrink-0 items-center gap-2.5 rounded-full pr-2 pl-6">
          <span className="shrink-0 text-13 font-semibold tnum">
            {ids.length ? t("playbar.selected", { n: ids.length }) : t("playbar.none")}
          </span>
          {destination.trim() && (
            // a bar destination (Discover, Play once): every Play goes here until cleared
            <span className="flex min-w-0 items-center gap-1 text-12 text-text-2">
              {/* raw text can be a @username follow: blur unless resolved to a game name */}
              <span className="truncate" data-pii={destName ? undefined : true}>
                {t("playbar.dest", { dest: destName ?? destination.trim() })}
              </span>
              {mode !== "any" && (
                <span className="shrink-0 rounded-chip bg-surface-3 px-1.5 py-0.5 text-12 font-medium text-text-2">
                  {t(`mode.${mode}`)}
                </span>
              )}
              <button
                type="button"
                aria-label={t("playbar.destClear")}
                onClick={() => {
                  usePlayBar.getState().setDestination("");
                  chevron.current?.focus(); // this button goes away with the destination
                }}
                className="inline-grid size-6 shrink-0 place-items-center rounded-control text-text-3 transition-colors duration-[var(--dur-quick)] hover:bg-surface-3 hover:text-text-1"
              >
                <X size={13} strokeWidth={1.75} />
              </button>
            </span>
          )}
          <span className="flex-1" />
          {caps?.windowRect && (
            <Button pill className="shrink-0" onClick={() => setGridOpen(true)}>
              <Grid2X2 size={16} strokeWidth={1.75} aria-hidden />
              <span>{t("grid.arrange")}</span>
            </Button>
          )}
          <PlayButton
            reason={reason}
            home={selCount > 0 && !destination.trim() && !hasSaved}
            onPlay={tryPlay}
          />
          {!running && (
            <Tip text={onceOpen ? null : t("playbar.once")}>
              <button
                ref={chevron}
                type="button"
                aria-label={t("playbar.once")}
                aria-expanded={onceOpen}
                onClick={() => setOnceOpen((o) => !o)}
                className="-ml-1 inline-grid size-10 shrink-0 place-items-center rounded-full bg-surface-3 text-text-1 shadow-[inset_0_1px_0_var(--sheen)] transition-colors duration-[var(--dur-quick)] hover:bg-surface-4 focus-visible:shadow-[var(--focus-ring)] active:bg-surface-2"
              >
                <ChevronUp size={16} strokeWidth={1.75} aria-hidden />
              </button>
            </Tip>
          )}
        </div>
      </div>
      {gridSeen && <GridPopover open={gridOpen} onOpenChange={setGridOpen} />}
    </>
  );
});

/** Other routes: just the running capsule (progress + Cancel) while a batch is on. */
export const RunningBar = memo(function RunningBar() {
  return (
    <div className="@container glass-panel mx-7 mb-5 flex h-14 shrink-0 items-center justify-end rounded-full px-2">
      <PlayButton reason={null} home={false} onPlay={() => {}} />
    </div>
  );
});
