import * as Tooltip from "@radix-ui/react-tooltip";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useUi } from "@/app/store";
import { useToasts } from "@/components/Toasts";
import { usePlayBar } from "@/features/playbar/store";
import { launchBusy, useLaunch } from "@/features/playbar/usePlay";
import { t } from "@/lib/i18n";
import * as ipc from "@/lib/ipc";
import { resetDiscoverMock } from "@/lib/mockDiscover";
import { Servers } from "./Servers";
import { useDiscover } from "./shared";

// jsdom has no layout: the virtualizer renders no rows, but the grid's active row
// (aria-activedescendant) and the keyboard model still run.
Element.prototype.scrollTo ??= () => {};

const PLACE = 74260430392611;
const wrap = () =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Tooltip.Provider>
        <Servers />
      </Tooltip.Provider>
    </QueryClientProvider>,
  );
/** End-of-test cleanup. On a slow machine the mock stream has already ended and Stop is gone. */
const stopStream = async (user: ReturnType<typeof userEvent.setup>) => {
  const stop = screen.queryByRole("button", { name: t("servers.stop") });
  if (stop) await user.click(stop);
};

const page = () =>
  Number(screen.queryByText(/loading page \d+/)?.textContent?.match(/page (\d+)/)?.[1] ?? 0);
const active = () => screen.getByRole("grid").getAttribute("aria-activedescendant");

beforeEach(() => {
  resetDiscoverMock(false);
  useDiscover.setState({ place: String(PLACE), refreshPending: false });
  usePlayBar.setState({ destination: "", server: "", mode: "any" });
});
afterEach(() => useUi.setState({ sel: { ids: [], anchor: null, cursor: null } }));

test("the active JobId survives new pages and a sort", async () => {
  const user = userEvent.setup();
  wrap();
  await user.click(screen.getByRole("button", { name: t("servers.refresh") }));
  await waitFor(() => expect(page()).toBeGreaterThan(0));
  const grid = screen.getByRole("grid");
  act(() => grid.focus());
  fireEvent.keyDown(grid, { key: "ArrowDown" });
  const picked = active();
  expect(picked).toBeTruthy();
  // more pages arrive
  const seen = page();
  await waitFor(() => expect(page()).toBeGreaterThan(seen + 1));
  expect(active()).toBe(picked);
  await user.click(screen.getByRole("button", { name: t("servers.col.ping") }));
  expect(active()).toBe(picked);
  // Enter sends that same JobId
  fireEvent.keyDown(grid, { key: "Enter" });
  const { server } = usePlayBar.getState();
  expect(server).toMatch(/^[0-9a-f-]{36}$/);
  expect(picked!.endsWith(server)).toBe(true);
  expect(usePlayBar.getState().mode).toBe("specific");
  await stopStream(user);
});

test("the public list, the picked row and the filters are still there after leaving the page", async () => {
  const user = userEvent.setup();
  const qc = new QueryClient();
  const ui = (
    <QueryClientProvider client={qc}>
      <Tooltip.Provider>
        <Servers />
      </Tooltip.Provider>
    </QueryClientProvider>
  );
  const first = render(ui);
  await user.click(screen.getByRole("button", { name: t("servers.refresh") }));
  await waitFor(() => expect(page()).toBeGreaterThan(1));
  await stopStream(user);
  await user.click(screen.getByLabelText(t("servers.hideFull")));
  const grid = screen.getByRole("grid");
  act(() => grid.focus());
  fireEvent.keyDown(grid, { key: "ArrowDown" });
  const picked = active()!.slice(-36); // the JobId; the rest is this mount's own id
  const rows = grid.getAttribute("aria-rowcount");
  first.unmount();
  render(ui);
  expect(active()!.slice(-36)).toBe(picked);
  expect(screen.getByRole("grid")).toHaveAttribute("aria-rowcount", rows!);
  expect(screen.getByLabelText(t("servers.hideFull"))).toBeChecked();
});

test("a place without servers says so instead of asking for the place again", async () => {
  const orig = ipc.call;
  const spy = vi
    .spyOn(ipc, "call")
    .mockImplementation(((cmd: string, args: never) =>
      cmd === "servers_stream"
        ? Promise.resolve({ streamId: "s1" })
        : orig(cmd as never, args)) as typeof ipc.call);
  const user = userEvent.setup();
  wrap();
  expect(screen.getByText(t("servers.empty"))).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: t("servers.refresh") }));
  const detail = { streamId: "s1", rows: [], page: 1, done: true, error: null, stopped: false };
  act(() => void ipc.mockBus.dispatchEvent(new CustomEvent("servers://page", { detail })));
  expect(await screen.findByText(t("servers.none"))).toBeInTheDocument();
  spy.mockRestore();
});

test("Use this server sends the place the search ran in", async () => {
  useUi.setState({ sel: { ids: ["acc-1"], anchor: "acc-1", cursor: "acc-1" } });
  const user = userEvent.setup();
  wrap();
  await user.type(screen.getByLabelText(t("servers.find.label")), "kestrel");
  await user.click(screen.getByRole("button", { name: t("servers.find.go") }));
  // the place input changes while searching
  act(() => useDiscover.setState({ place: "123" }));
  await user.click(await screen.findByRole("button", { name: t("servers.setServer") }));
  const bar = usePlayBar.getState();
  expect(bar.destination).toBe(String(PLACE));
  expect(bar.server).toMatch(/^[0-9a-f-]{36}$/);
  expect(bar.mode).toBe("specific");
});

test("a region filter typed before loading regions still lets Load regions look rows up", async () => {
  useUi.setState({ sel: { ids: ["acc-1"], anchor: "acc-1", cursor: "acc-1" } });
  await ipc.call("settings_set", { patch: { geo: { enabled: true } } });
  const regionsCall = vi.spyOn(ipc, "call");
  const user = userEvent.setup();
  wrap();
  await user.click(screen.getByRole("button", { name: t("servers.refresh") }));
  await waitFor(() => expect(page()).toBeGreaterThan(0));
  await user.click(screen.getByRole("button", { name: t("servers.stop") }));
  await user.type(screen.getByLabelText(t("servers.regionFilter")), "Frankfurt");
  const load = screen.getByRole("button", { name: t("servers.loadRegions") });
  await waitFor(() => expect(load).toBeEnabled());
  await user.click(load);
  await waitFor(() => {
    const c = regionsCall.mock.calls.find(([cmd]) => cmd === "servers_regions");
    const ids = (c?.[1] as { jobIds: string[] } | undefined)?.jobIds ?? [];
    expect(ids.length).toBeGreaterThan(0);
    expect(ids.length).toBeLessThanOrEqual(50);
  });
  regionsCall.mockRestore();
  await ipc.call("settings_set", { patch: { geo: { enabled: false } } });
});

test("setDestination resets server and mode", () => {
  usePlayBar.setState({ server: "job", mode: "specific" });
  usePlayBar.getState().setDestination("42");
  expect(usePlayBar.getState()).toMatchObject({ destination: "42", server: "", mode: "any" });
});

test("Set server, then join is busy while the reservations run", async () => {
  useUi.setState({ sel: { ids: ["acc-1"], anchor: "acc-1", cursor: "acc-1" } });
  useLaunch.setState({ batch: null });
  const orig = ipc.call;
  let finish!: (v: { batchId: string }) => void;
  const spy = vi
    .spyOn(ipc, "call")
    .mockImplementation(((cmd: string, args: never) =>
      cmd === "servers_reserve_join"
        ? new Promise((r) => (finish = r))
        : orig(cmd as never, args)) as typeof ipc.call);
  const user = userEvent.setup();
  wrap();
  await user.click(screen.getByRole("button", { name: t("servers.refresh") }));
  await waitFor(() => expect(page()).toBeGreaterThan(0));
  const grid = screen.getByRole("grid");
  act(() => grid.focus());
  fireEvent.keyDown(grid, { key: "ArrowDown" });
  fireEvent.contextMenu(grid);
  await user.click(await screen.findByRole("menuitem", { name: t("servers.reserveJoin") }));
  expect(launchBusy()).toBe(true); // Play / Join are refused until the reserve call returns
  await act(async () => finish({ batchId: "b1" }));
  // Placeholder promotes directly to the returned batchId (no idle gap between reserve and launch)
  expect(launchBusy()).toBe(true);
  expect(useLaunch.getState().batch).toMatchObject({ id: "b1", reserve: false });
  act(() => useLaunch.setState({ batch: null }));
  spy.mockRestore();
  await stopStream(user);
});

test("Load regions works again right after a refresh while an older load is still running", async () => {
  useUi.setState({ sel: { ids: ["acc-1"], anchor: "acc-1", cursor: "acc-1" } });
  await ipc.call("settings_set", { patch: { geo: { enabled: true } } });
  const orig = ipc.call;
  const spy = vi
    .spyOn(ipc, "call")
    .mockImplementation(((cmd: string, args: never) =>
      cmd === "servers_regions"
        ? new Promise(() => {})
        : orig(cmd as never, args)) as typeof ipc.call);
  const user = userEvent.setup();
  wrap();
  const refresh = screen.getByRole("button", { name: t("servers.refresh") });
  await user.click(refresh);
  await waitFor(() => expect(page()).toBeGreaterThan(0));
  await user.click(screen.getByRole("button", { name: t("servers.stop") }));
  await user.type(screen.getByLabelText(t("servers.regionFilter")), "Frankfurt");
  const load = screen.getByRole("button", { name: t("servers.loadRegions") });
  await waitFor(() => expect(load).toBeEnabled());
  await user.click(load);
  await user.click(refresh);
  await waitFor(() => expect(page()).toBeGreaterThan(0));
  await user.click(screen.getByRole("button", { name: t("servers.stop") }));
  const again = screen.getByRole("button", { name: t("servers.loadRegions") });
  await waitFor(() => expect(again).toBeEnabled());
  await user.click(again);
  expect(spy.mock.calls.filter(([c]) => c === "servers_regions")).toHaveLength(2);
  spy.mockRestore();
  await ipc.call("settings_set", { patch: { geo: { enabled: false } } });
});

test("Set server, then join starts a reserved batch", async () => {
  useUi.setState({ sel: { ids: ["acc-1"], anchor: "acc-1", cursor: "acc-1" } });
  useToasts.setState({ items: [] });
  const user = userEvent.setup();
  wrap();
  await user.click(screen.getByRole("button", { name: t("servers.refresh") }));
  await waitFor(() => expect(page()).toBeGreaterThan(0));
  const grid = screen.getByRole("grid");
  act(() => grid.focus());
  fireEvent.keyDown(grid, { key: "ArrowDown" });
  fireEvent.contextMenu(grid);
  await user.click(await screen.findByRole("menuitem", { name: t("servers.reserveJoin") }));
  await waitFor(() =>
    expect(useToasts.getState().items.map((x) => x.message)).toContain(t("servers.reserveStarted")),
  );
  await stopStream(user);
});

test("a player found before their server is in the list gets the row once its page arrives", async () => {
  useUi.setState({ sel: { ids: ["acc-1"], anchor: "acc-1", cursor: "acc-1" } });
  const orig = ipc.call;
  const spy = vi
    .spyOn(ipc, "call")
    .mockImplementation(((cmd: string, args: never) =>
      cmd === "servers_stream" || cmd === "servers_find_player"
        ? Promise.resolve({ streamId: cmd })
        : orig(cmd as never, args)) as typeof ipc.call);
  const send = (event: string, detail: object) =>
    act(() => void ipc.mockBus.dispatchEvent(new CustomEvent(event, { detail })));
  const rows = (...ids: string[]) =>
    ids.map((jobId) => ({ jobId, playing: 3, maxPlayers: 10, ping: 40, fps: 60, kind: "public" }));
  const pageOf = (n: number, ...ids: string[]) =>
    send("servers://page", {
      streamId: "servers_stream",
      rows: rows(...ids),
      page: n,
      done: false,
      error: null,
      stopped: false,
    });
  const user = userEvent.setup();
  wrap();
  await user.click(screen.getByRole("button", { name: t("servers.refresh") }));
  pageOf(1, "job-a", "job-b");
  await user.type(screen.getByLabelText(t("servers.find.label")), "kestrel");
  await user.click(screen.getByRole("button", { name: t("servers.find.go") }));
  send("servers://find", {
    streamId: "servers_find_player",
    pagesScanned: 3,
    found: { jobId: "job-c" },
    done: true,
    error: null,
  });
  expect(active()).toBeNull();
  pageOf(2, "job-c");
  expect(await screen.findByText(t("servers.find.found"))).toBeInTheDocument();
  expect(active()).toMatch(/job-c$/);
  spy.mockRestore();
});

test("View servers hands the keyboard to the list, and the first arrow picks the first server", async () => {
  const user = userEvent.setup();
  wrap();
  act(() => useDiscover.getState().viewServers(PLACE));
  const grid = screen.getByRole("grid");
  expect(grid).toHaveFocus();
  await waitFor(() => expect(page()).toBeGreaterThan(0));
  fireEvent.keyDown(grid, { key: "ArrowDown" });
  expect(active()).toBeTruthy();
  await stopStream(user);
});
