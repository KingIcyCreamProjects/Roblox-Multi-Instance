import { QueryClientProvider } from "@tanstack/react-query";
import React, { Suspense, lazy } from "react";
import ReactDOM from "react-dom/client";
import { ErrorBoundary } from "./app/ErrorBoundary";
import { call, inTauri } from "./lib/ipc";
import { queryClient } from "./lib/queryClient";
import { logError } from "./lib/report";
import "./styles/index.css";

// The "being controlled" bar (its own small window, see src-tauri/src/remote) renders alone.
const indicator = location.hash === "#remote-indicator";
// an opaque window: index.css gives it a flat base instead of the dev build's fake desktop
if (indicator) document.documentElement.dataset.indicator = "";

// Start fetching the active entry chunk immediately in parallel with startup IPC queries.
const loadApp = indicator ? null : import("./app/App").then((m) => ({ default: m.App }));
const loadIndicator = indicator
  ? import("./features/devices/RemoteIndicator").then((m) => ({ default: m.RemoteIndicator }))
  : null;
const App = lazy(() => loadApp ?? import("./app/App").then((m) => ({ default: m.App })));
const RemoteIndicator = lazy(
  () =>
    loadIndicator ??
    import("./features/devices/RemoteIndicator").then((m) => ({ default: m.RemoteIndicator })),
);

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
  void queryClient.prefetchQuery({ queryKey: ["vault"], queryFn: () => call("vault_status") });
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

// Last resolved theme, applied before first render so light mode does not flash dark.
try {
  const theme = localStorage.getItem("rmi.theme");
  if (theme === "light" || theme === "dark") document.documentElement.dataset.theme = theme;
} catch {
  /* storage unavailable */
}

// ErrorBoundary only sees render errors: handlers, timers and stray promises go to the log file too
const why = (x: unknown) => (x instanceof Error ? (x.stack ?? x.message) : String(x));
addEventListener("error", (e) => logError(`uncaught: ${why(e.error ?? e.message)}`));
addEventListener("unhandledrejection", (e) => logError(`unhandled rejection: ${why(e.reason)}`));

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary>
      <QueryClientProvider client={queryClient}>
        <Suspense fallback={indicator ? null : <div className="app-win" />}>
          {indicator ? <RemoteIndicator /> : <App />}
        </Suspense>
      </QueryClientProvider>
    </ErrorBoundary>
  </React.StrictMode>,
);
