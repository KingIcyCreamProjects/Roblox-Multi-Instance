import { useQuery, useQueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import { TriangleAlert } from "lucide-react";
import { memo, useEffect, useState, type CSSProperties } from "react";
import { call, errMessage, inTauri, onEvent } from "@/lib/ipc";
import { namesHidden, useAccounts } from "@/features/accounts/useAccounts";
import { t } from "@/lib/i18n";
import { lazyReady } from "@/lib/lazyReady";
import { useSeen } from "@/lib/useSeen";
import { useSettled } from "@/lib/webkit";
import { toast, Toaster } from "@/components/Toasts";
import { Button } from "@/components/ui/Button";
import { Home } from "@/features/home/Home";
import { ReauthSheet } from "@/features/accounts/Reauth";
import { PlayBar, RunningBar } from "@/features/playbar/PlayBar";
import { useLaunch } from "@/features/playbar/usePlay";
import { tourSteps } from "@/features/onboarding/steps";
import { useReport } from "@/features/report/store";
import { useUpdateLog, useWhatsNew } from "@/features/updates/store";
import { UpdateBanner } from "@/features/updates/UpdateBanner";
import { Palette } from "./Palette";
import { Tabs, tabOrder } from "./Tabs";
import { TitleBar } from "./TitleBar";
import { CheckBar } from "./CheckBar";
import { FarmCard } from "./FarmCard";
import { RecapCard } from "./RecapCard";
import { Festive } from "./Festive";
import { glide, useMelt } from "./season";
import { useSettings, useSetSettings } from "./useSettings";
import { keyLetter, useUi, type Route } from "./store";

// Non-default routes, modals, and one-time onboarding are code-split so cold boot parses only Home + chrome;
// main.tsx warms up all but the tour once the first screen is up.
const Tour = lazyReady(() => import("@/features/onboarding/Tour").then((m) => m.Tour), false);
const UpdateLog = lazyReady(() => import("@/features/updates/UpdateLog").then((m) => m.UpdateLog));
const AccountsScreen = lazyReady(() =>
  import("@/features/accounts/AccountsScreen").then((m) => m.AccountsScreen),
);
const AutomationPage = lazyReady(() =>
  import("@/features/automation/AutomationPage").then((m) => m.AutomationPage),
);
const WallPage = lazyReady(() => import("@/features/wall/WallPage").then((m) => m.WallPage));
const Discover = lazyReady(() => import("@/features/discover/Discover").then((m) => m.Discover));
const PresetsPage = lazyReady(() =>
  import("@/features/presets/PresetsPage").then((m) => m.PresetsPage),
);
const DevicesPage = lazyReady(() =>
  import("@/features/devices/DevicesPage").then((m) => m.DevicesPage),
);
const SettingsPage = lazyReady(() =>
  import("@/features/settings/SettingsPage").then((m) => m.SettingsPage),
);
const AddSheet = lazyReady(() => import("@/features/accounts/AddSheet").then((m) => m.AddSheet));
const ImportSheet = lazyReady(() =>
  import("@/features/import/ImportSheet").then((m) => m.ImportSheet),
);
const Notices = lazyReady(() => import("./Notices").then((m) => m.Notices));
const ReportSheet = lazyReady(() =>
  import("@/features/report/ReportSheet").then((m) => m.ReportSheet),
);
const ToolsSheet = lazyReady(() => import("@/features/tools/ToolsSheet").then((m) => m.ToolsSheet));

export function useApplyAppearance() {
  const { data: appearance } = useSettings(
    (s) =>
      `${s.theme}|${s.ui.density}|${s.ui.showUsernames ? 1 : 0}|${s.ui.reducedMotion}|${s.ui.scale}|${s.ui.snow === false ? 0 : 1}`,
  );
  const xmas = useMelt() < 1;
  useEffect(() => {
    if (!appearance) return;
    const [rawTheme, density, show, reducedMotion, scaleStr, snow] = appearance.split("|");
    const root = document.documentElement;
    const apply = () => {
      const theme =
        rawTheme === "system"
          ? matchMedia("(prefers-color-scheme: light)").matches
            ? "light"
            : "dark"
          : rawTheme!;
      if (root.dataset.theme !== theme) {
        // one frame without colour transitions so the switch does not animate
        root.dataset.themeSwitching = "";
        root.dataset.theme = theme;
        requestAnimationFrame(() =>
          requestAnimationFrame(() => delete root.dataset.themeSwitching),
        );
      }
      // main.tsx put back the look of the last visit: a season that ended since then fades out
      if (xmas !== root.hasAttribute("data-christmas")) glide();
      if (xmas) root.dataset.christmas = snow === "1" ? "snow" : "";
      else delete root.dataset.christmas;
      try {
        localStorage.setItem("rmi.theme", theme); // both read by main.tsx before first paint
        localStorage.setItem("rmi.christmas", xmas ? snow! : "");
      } catch {
        /* storage unavailable: next start may flash, nothing else */
      }
    };
    // the window's own glass too: Windows tints it by the PC's theme unless told otherwise
    if (inTauri)
      void import("@tauri-apps/api/window")
        .then((w) =>
          w
            .getCurrentWindow()
            .setTheme(rawTheme === "system" ? null : (rawTheme as "dark" | "light")),
        )
        .catch(() => {});
    apply();
    root.dataset.density = density;
    root.dataset.privacy = show === "1" ? "off" : "on";
    root.dataset.reducedMotion = reducedMotion;
    root.style.setProperty("--ui-scale", String(Number(scaleStr) / 100));
    const mq = matchMedia("(prefers-color-scheme: light)");
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [appearance, xmas]);
}

function TosNote() {
  const { data: tosSeen } = useSettings((s) => s.onboarding.tosSeen);
  const set = useSetSettings();
  if (tosSeen !== false) return null;
  return (
    <div
      role="note"
      className="glass-panel mx-7 mb-2 flex animate-fade-in items-center gap-4 rounded-panel px-4 py-2 text-13 text-text-2"
    >
      <p className="flex-1">{t("tos.note")}</p>
      <Button variant="ghost" sm onClick={() => set.mutate({ onboarding: { tosSeen: true } })}>
        {t("tos.dismiss")}
      </Button>
    </div>
  );
}

/** Keeps selection pruned when accounts disappear without forcing Shell to re-render on every poll. */
function SelectionPruner() {
  const { data: list } = useAccounts();
  useEffect(() => {
    if (!list) return;
    const cur = useUi.getState().sel;
    if (!cur.ids.length && !cur.cursor && !cur.anchor) return;
    const live = new Set(list.accounts.map((a) => a.id));
    const gone = (id: string | null) => !!id && !live.has(id);
    if (cur.ids.some(gone) || gone(cur.cursor) || gone(cur.anchor))
      useUi.getState().setSel({
        ids: cur.ids.filter((id) => live.has(id)),
        anchor: cur.anchor && live.has(cur.anchor) ? cur.anchor : null,
        cursor: cur.cursor && live.has(cur.cursor) ? cur.cursor : null,
      });
  }, [list]);
  return null;
}

/** Isolates What's-New check subscriptions from Shell re-renders. */
function WhatsNewEffect() {
  useWhatsNew();
  return null;
}

/** Isolates PlayBar / RunningBar / Toaster subscriptions from Shell re-renders. */
function PlaybarSlot({ route }: { route: Route }) {
  // boolean selector: presence/session ticks never re-render PlaybarSlot, PlayBar or Toaster
  const { data: hasAccounts } = useAccounts((l) => l.accounts.length !== 0);
  const running = useLaunch((l) => !!l.batch);
  // no accounts yet: the empty state's Sign in is the only action, no Play bar under it
  const playbar = (route === "accounts" || route === "home") && hasAccounts !== false;
  return (
    <>
      {(playbar || running) && (
        <div className="flex shrink-0 animate-fade-in flex-col">
          {playbar ? <PlayBar /> : <RunningBar />}
        </div>
      )}
      <Toaster playbar={playbar || running} />
    </>
  );
}

function LazySheets() {
  const addSeen = useSeen(useUi((u) => u.add.open));
  const importSeen = useSeen(useUi((u) => u.importOpen));
  const toolsSeen = useSeen(useUi((u) => u.toolsOpen));
  const logSeen = useSeen(useUpdateLog((u) => u.open));
  const reportSeen = useSeen(useReport((r) => r.open));
  return (
    <>
      {addSeen && <AddSheet />}
      {importSeen && <ImportSheet />}
      {toolsSeen && <ToolsSheet />}
      {logSeen && <UpdateLog />}
      {reportSeen && <ReportSheet />}
    </>
  );
}

export function ErrorBanner({
  queryError,
  retry,
}: {
  queryError?: Error | null;
  retry: () => void;
}) {
  const lastError = useUi((u) => u.lastError);
  const setError = useUi((u) => u.setError);
  const more = useUi((u) => u.moreErrors.length);
  const msg = queryError ? errMessage(queryError) : lastError;
  if (!msg) return null;
  return (
    <div
      role="alert"
      className="glass-panel mx-7 mb-2 flex animate-fade-in items-center gap-3 rounded-panel px-4 py-2 text-13 text-text-2"
    >
      <TriangleAlert size={14} strokeWidth={1.75} className="shrink-0 text-error" aria-hidden />
      <p className="min-w-0 flex-1 break-words">{msg}</p>
      {!queryError && more > 0 && (
        <span className="shrink-0 text-text-3">{t("error.more", { n: more })}</span>
      )}
      <Button variant="ghost" sm onClick={queryError ? retry : () => setError(null)}>
        {queryError ? t("error.retry") : t("error.dismiss")}
      </Button>
    </div>
  );
}

/** App-start route, to tell whether the user moved before settings loaded. */
const start = { done: false, route: useUi.getState().route };

let recoveredShown = false;

/** One page. `memo`: a tab click first redraws the Shell for the pill alone. */
const Page = memo(function Page({ page, autoOff }: { page: Route; autoOff: boolean }) {
  if (page === "home") return <Home />;
  if (page === "accounts") return <AccountsScreen />;
  if (page === "wall") return <WallPage />;
  if (page === "automation" && !autoOff) return <AutomationPage />;
  if (page === "discover") return <Discover />;
  if (page === "presets") return <PresetsPage />;
  if (page === "devices") return <DevicesPage />;
  if (page === "settings") return <SettingsPage />;
  return <div className="p-8 text-text-3" />;
});

export function Shell() {
  // appearance: App applies it (gates included); the Shell always renders inside App
  // once per app start (a lock/unlock remounts the Shell): corrupt settings were reset
  const { data: info } = useQuery({ queryKey: ["info"], queryFn: () => call("app_info") });
  useEffect(() => {
    if (!info?.settingsRecovered || recoveredShown) return;
    recoveredShown = true;
    toast(info.settingsRecovered, undefined, 12000);
  }, [info]);
  const qc = useQueryClient();
  useEffect(
    () =>
      onEvent<{ action: "disconnect" | "reconnect" | "add"; displayName: string }>(
        "friend_action",
        ({ action, displayName }) => {
          const k = (
            { disconnect: "disconnected", reconnect: "reconnected", add: "added" } as const
          )[action];
          toast(namesHidden(qc) ? t(`friend.${k}Anon`) : t(`friend.${k}`, { name: displayName }));
        },
      ),
    [qc],
  );
  const { data: s, error: settingsErr } = useSettings();
  const { data: caps, error: capsErr } = useQuery({
    queryKey: ["caps"],
    queryFn: () => call("platform_capabilities"),
  });
  const retry = () => {
    // pop the queued query error only; other queued errors stay for the user
    const qe = settingsErr ?? capsErr;
    if (qe && useUi.getState().lastError === errMessage(qe)) useUi.getState().setError(null);
    void qc.refetchQueries({ queryKey: ["settings"] });
    void qc.refetchQueries({ queryKey: ["caps"] });
  };
  const route = useUi((u) => u.route);
  // deferred: the tab pill slides off at once, and a tab that is only clicked past is never built
  const page = useSettled(route);
  // a page glides in from the side of its tab
  const [at, setAt] = useState({ page, dx: 0 });
  if (at.page !== page) {
    const order = tabOrder(s);
    setAt({ page, dx: order.indexOf(page) < order.indexOf(at.page) ? -28 : 28 });
  }
  // Automation switched off (here, by the API or an import) while on its page: leave it.
  const autoOff = s?.automation.enabled === false;
  useEffect(() => {
    if (autoOff && route === "automation") useUi.getState().go("accounts");
  }, [autoOff, route]);
  const { mutate: setSettings } = useSetSettings();

  // Once per app start (Shell remounts on every unlock): open on the first tab of the saved
  // order, unless the user already moved.
  useEffect(() => {
    if (!s || start.done) return;
    start.done = true;
    if (useUi.getState().route !== start.route) return;
    const first = tabOrder(s).find((r) => r !== "automation" || s.automation.enabled);
    if (first) useUi.getState().go(first);
  }, [s]);

  // Ctrl/Cmd+Shift+H toggles privacy mode (same as the title-bar eye).
  const showUsernames = s?.ui.showUsernames;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (
        !(e.ctrlKey || e.metaKey) ||
        !e.shiftKey ||
        keyLetter(e) !== "h" ||
        showUsernames === undefined
      )
        return;
      e.preventDefault();
      setSettings({ ui: { showUsernames: !showUsernames } });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [showUsernames, setSettings]);

  return (
    <div className="app-win flex flex-col">
      <Festive />
      <SelectionPruner />
      <WhatsNewEffect />
      <TitleBar os={caps?.os}>
        <Tabs automation={!!s?.automation.enabled} mac={caps?.os === "macos"} />
      </TitleBar>
      {/* unlocking fades the content in rather than swapping it in on one frame. Not the window
          itself: its tint and rim would cut to the bare backdrop first */}
      <div className="flex min-h-0 flex-1 animate-[fade-in_var(--dur-hero)_var(--ease-out)]">
        <main className="flex min-w-0 flex-1 flex-col">
          <ErrorBanner queryError={settingsErr ?? capsErr} retry={retry} />
          <UpdateBanner />
          <Notices />
          <CheckBar />
          <TosNote />
          {/* clipped: a page gliding in must not give its scroller a scrollbar for that moment,
              which squeezes the whole page and lets it snap back */}
          <div className="relative min-h-0 flex-1 overflow-clip">
            <FarmCard />
            <RecapCard />
            <div
              key={page}
              className="page-in h-full"
              style={{ "--dx": `${at.dx}px` } as CSSProperties}
            >
              <div
                className={clsx(
                  "h-full overflow-auto",
                  // no scrollbar: it would cut the art off 10px before the window's edge
                  page === "home" && "fade-b [scrollbar-width:none]",
                )}
              >
                <Page page={page} autoOff={!!autoOff} />
              </div>
            </div>
          </div>
          <PlaybarSlot route={page} />
        </main>
        <Palette />
        <ReauthSheet />
        <LazySheets />
        {s && caps && tourSteps(s, caps).length > 0 && <Tour caps={caps} />}
      </div>
    </div>
  );
}
