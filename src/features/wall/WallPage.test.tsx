import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { t } from "@/lib/i18n";
import { call } from "@/lib/ipc";
import { mockWatcher, resetAccountsMock } from "@/lib/mock";
import { mockWall, wallClient } from "@/lib/mockWall";
import { WallPage } from "./WallPage";

const sized = { clientWidth: 1200, clientHeight: 640 };
const real = Object.keys(sized).map(
  (k) => [k, Object.getOwnPropertyDescriptor(Element.prototype, k)!] as const,
);

beforeEach(async () => {
  resetAccountsMock(4);
  const { accounts } = await call("accounts_list");
  // the second one runs without RMI knowing its account
  mockWall.clients = [wallClient(0, accounts[0]), wallClient(1), wallClient(2, accounts[1])];
  Object.assign(mockWall, { rate: null, note: null, calls: [] });
  for (const [k, value] of Object.entries(sized))
    Object.defineProperty(Element.prototype, k, { configurable: true, value });
});
afterEach(() => real.forEach(([k, d]) => Object.defineProperty(Element.prototype, k, d)));

const open = () =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <div className="app-win">
        <div className="page-in">
          <WallPage />
        </div>
      </div>
    </QueryClientProvider>,
  );

test("a click brings that client to the front, and the edge moves with it", async () => {
  open();
  const tile = (await screen.findByText(t("wall.unknown"))).closest("button")!;
  expect(screen.getAllByRole("button")).toHaveLength(3);
  expect(screen.getByText(t("wall.front")).closest("button")).not.toBe(tile);
  fireEvent.click(tile);
  await waitFor(() => expect(mockWall.clients[1]!.front).toBe(true));
  await waitFor(() => expect(screen.getByText(t("wall.front")).closest("button")).toBe(tile), {
    timeout: 3000,
  });
});

test.each([1200, 200])("a client that Roblox kicked says so, %i wide", async (value) => {
  Object.defineProperty(Element.prototype, "clientWidth", { configurable: true, value });
  const of = (pid: number, atCheck: boolean) => ({
    ...{ pid, accountId: null, username: null, memoryMb: 900, title: null, startedAt: 0 },
    ...{ gameClient: true, lastServerEvent: null, atCheck, lost: !atCheck },
  });
  mockWatcher.clients = [of(mockWall.clients[0]!.pid, false), of(mockWall.clients[1]!.pid, true)];
  open();
  expect(await screen.findByText(t("wall.lost"))).toBeInTheDocument();
  expect(screen.getByText(t("wall.check"))).toBeInTheDocument();
  mockWatcher.clients = [];
});

test("pictures behind the page: the tint gets a hole each, and everything ends with the page", async () => {
  const { unmount, container } = open();
  await waitFor(() => expect(mockWall.calls).toContain("wall_show"));
  const win = container.querySelector<HTMLElement>(".app-win")!;
  const path = win.querySelector<HTMLElement>(":scope > .wall-tint")!.style.clipPath;
  expect(path.match(/M/g)).toHaveLength(1 + 3);
  expect(win.dataset.wall).toBe("");
  // a dark cover with the account on it, until the picture is there
  const cover = () => screen.getByText(t("wall.unknown")).closest("button")!.children[0]!;
  expect(cover().className).not.toContain("opacity-0");
  mockWall.clients[1]!.picture = true;
  await waitFor(() => expect(cover().className).toContain("opacity-0"), { timeout: 3000 });

  unmount();
  expect(win.dataset.wall).toBeUndefined();
  await waitFor(() => expect(mockWall.calls.at(-1)).toBe("wall_stop"));
});

test("a monitor with another scaling: the pictures move to the new pixels", async () => {
  const same = new EventTarget();
  const mm = vi.spyOn(window, "matchMedia").mockReturnValue(same as never);
  open();
  const shows = () => mockWall.calls.filter((c) => c === "wall_show");
  await waitFor(() => expect(shows()).toHaveLength(1));
  // the page keeps its size: nothing else tells it
  const k = window.devicePixelRatio;
  window.devicePixelRatio = 1.5;
  act(() => void same.dispatchEvent(new Event("change")));
  await waitFor(() => expect(shows()).toHaveLength(2));
  window.devicePixelRatio = k;
  mm.mockRestore();
});

test("pictures the page asks for: one miss is no pause, and leaving ends them", async () => {
  Object.assign(mockWall, { rate: 15, clients: [mockWall.clients[0]] });
  const ctx = { drawImage: vi.fn() };
  const get = vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(ctx as never);
  vi.stubGlobal("createImageBitmap", async () => ({ width: 8, height: 8, close: () => {} }));
  // a picture, then nothing new, then a picture ...
  const asked: number[] = [];
  mockWall.frame = () => new ArrayBuffer(asked.push(performance.now()) % 2);
  const { unmount } = open();
  await waitFor(() => expect(asked.length).toBeGreaterThan(7), { timeout: 3000 });
  expect(asked[7]! - asked[0]!).toBeLessThan(1000);
  // nothing for long (minimized): only now and then
  mockWall.frame = () => new ArrayBuffer(0 * asked.push(performance.now()));
  await waitFor(() => expect(asked.at(-1)! - asked.at(-2)!).toBeGreaterThan(300), {
    timeout: 3000,
  });
  unmount();
  await waitFor(() => expect(mockWall.calls.at(-1)).toBe("wall_stop"));
  delete mockWall.frame;
  get.mockRestore();
  vi.unstubAllGlobals();
});

test("a Mac that is too old hears about macOS", async () => {
  Object.assign(mockWall, { rate: 15, note: "old" });
  const os = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Macintosh; Intel Mac OS X");
  open();
  expect(await screen.findByText(t("wall.old.macos"))).toBeInTheDocument();
  os.mockRestore();
});

test("privacy mode shows no picture and asks for none", async () => {
  await act(() => call("settings_set", { patch: { ui: { showUsernames: false } } }));
  try {
    mockWall.rate = 15;
    const { container } = open();
    await screen.findByText(t("wall.private"));
    expect(container.querySelector("canvas")).toBeNull();
    const { accounts } = await call("accounts_list");
    const name = await screen.findByText(accounts[0]!.alias || accounts[0]!.displayName);
    expect(name).toHaveAttribute("data-pii");
    expect(mockWall.calls.filter((c) => c !== "wall_list")).toEqual([]);
  } finally {
    await call("settings_set", { patch: { ui: { showUsernames: true } } });
  }
});

test("macOS has to be asked first, and only after a click", async () => {
  Object.assign(mockWall, { rate: 15, note: "permission" });
  open();
  const ask = await screen.findByRole("button", { name: t("wall.allow.go") });
  expect(mockWall.calls).not.toContain("wall_allow");
  expect(mockWall.calls).not.toContain("wall_frame");
  fireEvent.click(ask);
  expect(await screen.findByText(t("wall.allowed"))).toBeInTheDocument();
  expect(mockWall.calls).toContain("wall_allow");
});

test("nothing runs: a way to start something", async () => {
  mockWall.clients = [];
  open();
  expect(await screen.findByText(t("wall.empty"))).toBeInTheDocument();
});
