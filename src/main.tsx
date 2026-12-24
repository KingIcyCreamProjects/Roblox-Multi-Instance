import { QueryClientProvider } from "@tanstack/react-query";
import React, { type ComponentType } from "react";
import ReactDOM from "react-dom/client";
import { ErrorBoundary } from "./app/ErrorBoundary";
import { call, inTauri } from "./lib/ipc";
import { warmUp } from "./lib/lazyReady";
import { queryClient } from "./lib/queryClient";
import { logError } from "./lib/report";
import { holdAnimations, webkit } from "./lib/webkit";
import "./styles/index.css";

// The "being controlled" bar (its own small window, see src-tauri/src/remote) renders alone.
const indicator = location.hash === "#remote-indicator";
// an opaque window: index.css gives it a flat base instead of the dev build's fake desktop
if (indicator) document.documentElement.dataset.indicator = "";

// Start fetching the active entry chunk immediately in parallel with startup IPC queries.
const load: Promise<ComponentType> = indicator
  ? import("./features/devices/RemoteIndicator").then((m) => m.RemoteIndicator)
  : import("./app/App").then((m) => m.App);

if (webkit) {
  document.documentElement.dataset.webkit = ""; // tokens.css: a softer curve
  holdAnimations();
}

// Native window: acrylic is behind the page. Browser dev build: CSS fakes it (see .app-win).
if (inTauri && !indicator) {
  document.documentElement.dataset.native = "";
  // Only Windows 11 rounds our frameless window; Linux corners stay square, macOS clips its own.
  if (navigator.userAgent.includes("Windows")) document.documentElement.dataset.os = "windows";
  // Transparency effects off: keep the opaque fallback instead of a see-through window.
  // Fire all cold-boot IPC queries in parallel while App.js parses so mount has zero waterfall.
  void queryClient
    .fetchQuery({ queryKey: ["info"], queryFn: () => call("app_info") })
    .then((i) => i.acrylic && (document.documentElement.dataset.acrylic = ""))
    .catch(() => {});
  void queryClient
    .prefetchQuery({ queryKey: ["vault"], queryFn: () => call("vault_status") })
    // the first screen has what it needs: now the chunks behind it
    .then(() => load.then(warmUp, () => {}));
  void queryClient.prefetchQuery({ queryKey: ["settings"], queryFn: () => call("settings_get") });
  void queryClient.prefetchQuery({
    queryKey: ["caps"],
    queryFn: () => call("platform_capabilities"),
  });
  void queryClient.prefetchQuery({
    queryKey: ["updatePhase"],
    queryFn: () => call("update_phase"),
  });
}

// The web view's own right-click menu (Reload, Save as, Print) has no place in an app. It stays
// where it helps: in a text field and on marked text.
if (inTauri)
  addEventListener("contextmenu", (e) => {
    const field = e.target instanceof Element && e.target.closest("input, textarea");
    if (!field && getSelection()?.isCollapsed !== false) e.preventDefault();
  });

// Last resolved theme and Christmas look, applied before first render so neither flashes in.
try {
  const theme = localStorage.getItem("rmi.theme");
  if (theme === "light" || theme === "dark") document.documentElement.dataset.theme = theme;
  const xmas = localStorage.getItem("rmi.christmas"); // "1" with snow, "0" without
  if (xmas) document.documentElement.dataset.christmas = xmas === "1" ? "snow" : "";
} catch {
  /* storage unavailable */
}

// ErrorBoundary only sees render errors: handlers, timers and stray promises go to the log file too
const why = (x: unknown) => (x instanceof Error ? (x.stack ?? x.message) : String(x));
addEventListener("error", (e) => logError(`uncaught: ${why(e.error ?? e.message)}`));
addEventListener("unhandledrejection", (e) => logError(`unhandled rejection: ${why(e.reason)}`));

const root = ReactDOM.createRoot(document.getElementById("root") as HTMLElement);
const show = (Main: ComponentType) =>
  root.render(
    <React.StrictMode>
      <ErrorBoundary>
        <QueryClientProvider client={queryClient}>
          <Main />
        </QueryClientProvider>
      </ErrorBoundary>
    </React.StrictMode>,
  );
// An empty window until the chunk is here (some 10 ms); Suspense would add 300: see lazyReady.
if (!indicator) root.render(<div className="app-win" />);
void load.then(show, (e: unknown) =>
  show(() => {
    throw e;
  }),
);
