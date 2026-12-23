import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useUi } from "@/app/store";
import { SECTIONS } from "@/features/settings/catalog";
import * as ipc from "@/lib/ipc";
import { call } from "@/lib/ipc";
import { resetVaultMock } from "@/lib/mock";
import pkg from "../../../package.json";
import tauriConf from "../../../src-tauri/tauri.conf.json";
import { UPDATES } from "./log";
import { UpdateLog, useUpdateLog, useWhatsNew } from "./UpdateLog";

// useWhatsNew opens the log only when it has an entry for the running version
test("the newest update-log entry is the app version", () => {
  expect(UPDATES[0]!.version).toBe(tauriConf.version);
  expect(pkg.version).toBe(tauriConf.version);
});

function Probe() {
  useWhatsNew();
  return null;
}

/** The app running at `version`; settings still go through the mock. */
function mountAt(version: string) {
  const orig = ipc.call;
  vi.spyOn(ipc, "call").mockImplementation((cmd, args) =>
    cmd === "app_info" ? Promise.resolve({ version } as never) : orig(cmd, args as never),
  );
  const qc = new QueryClient();
  render(
    <QueryClientProvider client={qc}>
      <Probe />
    </QueryClientProvider>,
  );
  return qc;
}

const seed = (onboarding: object, seen: string) =>
  call("settings_set", { patch: { onboarding, updates: { seen } } });
const seenNow = async () => (await call("settings_get")).updates.seen;

beforeEach(() => {
  resetVaultMock();
  useUpdateLog.setState({ open: false, pick: null });
});
afterEach(() => vi.restoreAllMocks());

const ALL_STEPS = [
  "welcome",
  "add",
  "pick",
  "perf",
  "tabs",
  "friend",
  "remote",
  "homelab",
  "quiet",
  "afk",
  "presets",
  "alert",
  "def",
  "mac",
];

test("after the tour, a release with notes opens its log and is recorded as seen", async () => {
  await seed({ tourDone: true, tourSeen: ALL_STEPS }, "0.2.1");
  mountAt("1.0.0");
  await waitFor(() => expect(useUpdateLog.getState()).toMatchObject({ open: true, pick: "1.0.0" }));
  await waitFor(async () => expect(await seenNow()).toBe("1.0.0"));
});

test("an update that added tour steps waits for that tour before opening the log", async () => {
  await seed({ tourDone: true, tourSeen: [] }, "0.2.1"); // 0.2.1 tour done: newer steps still to show
  const qc = mountAt("1.0.0");
  await waitFor(() => expect(qc.getQueryData(["caps"])).toBeDefined());
  await new Promise((r) => setTimeout(r, 20));
  expect(useUpdateLog.getState().open).toBe(false);
  expect(await seenNow()).toBe("0.2.1");
  await call("settings_set", { patch: { onboarding: { tourSeen: ALL_STEPS } } }); // the tour's done()
  void qc.invalidateQueries({ queryKey: ["settings"] });
  await waitFor(() => expect(useUpdateLog.getState()).toMatchObject({ open: true, pick: "1.0.0" }));
});

test("first run records the version but leaves the log closed", async () => {
  await seed({ tourDone: false, tourSeen: [] }, "0.2.1");
  mountAt("1.0.0");
  await waitFor(async () => expect(await seenNow()).toBe("1.0.0"));
  expect(useUpdateLog.getState().open).toBe(false);
});

test("Show me closes the log and opens the tab or the settings row", () => {
  useUi.setState({ route: "accounts", settingsJump: null });
  useUpdateLog.setState({ open: true, pick: "1.0.0" });
  render(<UpdateLog />);
  const btns = () => screen.getAllByRole("button", { name: "Show me" });
  fireEvent.click(btns()[0]!); // Home
  expect(useUpdateLog.getState().open).toBe(false);
  expect(useUi.getState().route).toBe("home");
  act(() => useUpdateLog.setState({ open: true }));
  fireEvent.click(btns()[5]!); // Friend remote
  expect(useUi.getState()).toMatchObject({
    route: "settings",
    settingsJump: "friend.enabled",
  });
});

test("every Show me target is a tab or a settings row that exists", () => {
  const rows = new Set(SECTIONS.flatMap((s) => s.items.map((i) => i.path)));
  const tabs = ["home", "accounts", "wall", "discover", "presets", "devices"];
  for (const u of UPDATES)
    for (const l of [
      ...(u.highlights ?? []),
      ...(u.added ?? []),
      ...(u.improved ?? []),
      ...(u.fixed ?? []),
    ])
      if (typeof l !== "string" && l.to)
        expect(tabs.includes(l.to) || rows.has(l.to), l.to).toBe(true);
});

test("a version without notes is recorded but does not open the log", async () => {
  await seed({ tourDone: true, tourSeen: ALL_STEPS }, "0.2.1");
  mountAt("0.1.0-dev");
  await waitFor(async () => expect(await seenNow()).toBe("0.1.0-dev"));
  expect(useUpdateLog.getState().open).toBe(false);
});

test("useWhatsNew waits while remote session is open; UpdateLog is mutually exclusive with modals", async () => {
  await seed({ tourDone: true, tourSeen: ALL_STEPS }, "0.2.1");
  useUi.setState({ remoteOpen: true });
  mountAt("1.0.0");
  await new Promise((r) => setTimeout(r, 30));
  expect(useUpdateLog.getState().open).toBe(false);
  act(() => useUi.setState({ remoteOpen: false }));
  await waitFor(() => expect(useUpdateLog.getState()).toMatchObject({ open: true, pick: "1.0.0" }));
  act(() => useUi.getState().openAdd());
  expect(useUpdateLog.getState().open).toBe(false);
  expect(useUi.getState().add.open).toBe(true);
  act(() => useUpdateLog.setState({ open: true }));
  expect(useUi.getState().add.open).toBe(false);
});

test("coming from 1.2.0: the 1.2.2 notes open and 1.2.1 is listed right below", async () => {
  await seed({ tourDone: true, tourSeen: ALL_STEPS }, "1.2.0");
  mountAt("1.2.2");
  render(<UpdateLog />);
  expect(await screen.findByText(/everything in 1\.2\.1/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "All updates" }));
  const rows = screen.getAllByRole("listitem").map((r) => r.textContent);
  const at = rows.findIndex((r) => r?.includes("Version 1.2.2"));
  expect(rows[at + 1]).toContain("Version 1.2.1");
});

test("release with speed metrics renders before/now comparison table", () => {
  useUpdateLog.setState({ open: true, pick: "1.2.1" });
  render(<UpdateLog />);
  expect(screen.getByText("Cold-boot update wait")).toBeInTheDocument();
  expect(screen.getByText("0 ms (background)")).toBeInTheDocument();
  expect(screen.getByText("621 kB (-40%)")).toBeInTheDocument();
});

test("the big things of a release come first, with a picture, and long lists are sorted by area", () => {
  useUi.setState({ route: "home", settingsJump: null });
  useUpdateLog.setState({ open: true, pick: "1.3.0" });
  render(<UpdateLog />);
  const u = UPDATES.find((x) => x.version === "1.3.0")!;
  expect(document.querySelectorAll("article img")).toHaveLength(u.highlights!.length);
  expect(screen.getAllByText("Accounts", { selector: "h5" })).toHaveLength(1);
  expect(screen.getByRole("columnheader", { name: "Faster" })).toBeInTheDocument();
  fireEvent.click(screen.getAllByRole("button", { name: "Show me" })[0]!); // Christmas look
  expect(useUi.getState()).toMatchObject({ route: "settings", settingsJump: "ui.christmas" });
});
