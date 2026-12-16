import { useQuery, useQueryClient } from "@tanstack/react-query";
import { TriangleAlert } from "lucide-react";
import { Suspense, lazy, useEffect, useRef } from "react";
import { call, errMessage, onEvent } from "@/lib/ipc";
import { namesHidden, useAccounts } from "@/features/accounts/useAccounts";
import { t } from "@/lib/i18n";
import { toast, Toaster } from "@/components/Toasts";
import { Button } from "@/components/ui/Button";
import { Home } from "@/features/home/Home";
import { ReauthSheet } from "@/features/accounts/Reauth";
import { PlayBar, RunningBar } from "@/features/playbar/PlayBar";
import { useLaunch } from "@/features/playbar/usePlay";
import { tourSteps } from "@/features/onboarding/steps";
import { useUpdateLog, useWhatsNew } from "@/features/updates/store";
import { UpdateBanner } from "@/features/updates/UpdateBanner";
import { Palette } from "./Palette";
import { Tabs, tabOrder } from "./Tabs";
import { TitleBar } from "./TitleBar";
import { useSettings, useSetSettings } from "./useSettings";
import { keyLetter, useUi, type Route } from "./store";

// Non-default routes, modals, and one-time onboarding are code-split so cold boot parses only Home + chrome.
const Tour = lazy(() => import("@/features/onboarding/Tour").then((m) => ({ default: m.Tour })));
const UpdateLog = lazy(() =>
  import("@/features/updates/UpdateLog").then((m) => ({ default: m.UpdateLog })),
);
const AccountsScreen = lazy(() =>
  import("@/features/accounts/AccountsScreen").then((m) => ({ default: m.AccountsScreen })),
);
const AutomationPage = lazy(() =>
  import("@/features/automation/AutomationPage").then((m) => ({ default: m.AutomationPage })),
);
const Discover = lazy(() =>
  import("@/features/discover/Discover").then((m) => ({ default: m.Discover })),
);
const DevicesPage = lazy(() =>
  import("@/features/devices/DevicesPage").then((m) => ({ default: m.DevicesPage })),
);
const SettingsPage = lazy(() =>
  import("@/features/settings/SettingsPage").then((m) => ({ default: m.SettingsPage })),
);
const AddSheet = lazy(() =>
  import("@/features/accounts/AddSheet").then((m) => ({ default: m.AddSheet })),
);
const ImportSheet = lazy(() =>
  import("@/features/import/ImportSheet").then((m) => ({ default: m.ImportSheet })),
);
const ToolsSheet = lazy(() =>
  import("@/features/tools/ToolsSheet").then((m) => ({ default: m.ToolsSheet })),
);

export function useApplyAppearance() {
  const { data: appearance } = useSettings(
    (s) =>
      `${s.theme}|${s.ui.density}|${s.ui.showUsernames ? 1 : 0}|${s.ui.reducedMotion}|${s.ui.scale}`,
  );
  useEffect(() => {
    if (!appearance) return;
    const [rawTheme, density, show, reducedMotion, scaleStr] = appearance.split("|");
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
      try {
        localStorage.setItem("rmi.theme", theme); // read by main.tsx before first paint
      } catch {
        /* storage unavailable: next start may flash, nothing else */
      }
    };
    apply();
    root.dataset.density = density;
    root.dataset.privacy = show === "1" ? "off" : "on";
    root.dataset.reducedMotion = reducedMotion;
    root.style.setProperty("--ui-scale", String(Number(scaleStr) / 100));
    const mq = matchMedia("(prefers-color-scheme: light)");
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [appearance]);
}

function TosNote() {
  const { data: tosSeen } = useSettings((s) => s.onboarding.tosSeen);
  const set = useSetSettings();
  if (tosSeen !== false) return null;
  return (
    <div
      role="note"
      className="glass-panel mx-7 mb-2 flex items-center gap-4 rounded-panel px-4 py-2 text-13 text-text-2"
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
    if (cur.ids.some((id) => !live.has(id)) || (cur.cursor && !live.has(cur.cursor)))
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
      {playbar ? <PlayBar /> : running && <RunningBar />}
      <Toaster playbar={playbar || running} />
    </>
  );
}

/** Mounts a lazy modal only once opened so closed modals don't parse chunks on startup, while
 * staying mounted afterward so Radix's onCloseAutoFocus restores focus cleanly. */
function useSeen(open: boolean) {
  const seen = useRef(false);
  if (open) seen.current = true;
  return seen.current;
}

function LazySheets() {
  const addSeen = useSeen(useUi((u) => u.add.open));
  const importSeen = useSeen(useUi((u) => u.importOpen));
  const toolsSeen = useSeen(useUi((u) => u.toolsOpen));
  const logSeen = useSeen(useUpdateLog((u) => u.open));
  return (
    <Suspense fallback={null}>
      {addSeen && <AddSheet />}
      {importSeen && <ImportSheet />}
      {toolsSeen && <ToolsSheet />}
      {logSeen && <UpdateLog />}
    </Suspense>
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
      className="glass-panel mx-7 mb-2 flex items-center gap-3 rounded-panel px-4 py-2 text-13 text-text-2"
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
      <div className="grain" aria-hidden />
      <SelectionPruner />
      <WhatsNewEffect />
      <TitleBar os={caps?.os}>
        <Tabs automation={!!s?.automation.enabled} />
      </TitleBar>
      {/* unlocking fades the content in rather than swapping it in on one frame. Not the window
          itself: its tint and rim would cut to the bare backdrop first */}
      <div className="flex min-h-0 flex-1 animate-[fade-in_var(--dur-hero)_var(--ease-out)]">
        <main className="flex min-w-0 flex-1 flex-col">
          <ErrorBanner queryError={settingsErr ?? capsErr} retry={retry} />
          <UpdateBanner />
          <TosNote />
          <div className="min-h-0 flex-1 overflow-auto">
            <Suspense fallback={<div data-route-loading className="p-8 text-text-3" />}>
              {route === "home" ? (
                <Home />
              ) : route === "accounts" ? (
                <AccountsScreen />
              ) : route === "automation" && !autoOff ? (
                <AutomationPage />
              ) : route === "discover" ? (
                <Discover />
              ) : route === "devices" ? (
                <DevicesPage />
              ) : route === "settings" ? (
                <SettingsPage />
              ) : (
                <div className="p-8 text-text-3" />
              )}
            </Suspense>
          </div>
          <PlaybarSlot route={route} />
        </main>
        <Palette />
        <ReauthSheet />
        <LazySheets />
        {s && caps && tourSteps(s, caps).length > 0 && (
          <Suspense fallback={null}>
            <Tour caps={caps} />
          </Suspense>
        )}
      </div>
    </div>
  );
}
