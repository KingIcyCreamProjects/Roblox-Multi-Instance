import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { t } from "@/lib/i18n";
import * as ipc from "@/lib/ipc";
import { mockCall, mockWatcher } from "@/lib/mock";
import { CheckBar } from "./CheckBar";
import { STATE_CHANGED, useStateSync } from "./useStateSync";

const client = (pid: number, username: string | null, atCheck: boolean): ipc.WatcherClient => ({
  ...{ pid, accountId: null, username, memoryMb: 1, title: null, startedAt: 0 },
  ...{ gameClient: true, lastServerEvent: null, atCheck, lost: false },
});

afterEach(() => {
  mockWatcher.clients = [];
  vi.restoreAllMocks();
});

test("the bar names each account at the bot check and shows that one window", async () => {
  function Synced() {
    useStateSync();
    return <CheckBar />;
  }
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Synced />
    </QueryClientProvider>,
  );
  const send = (...clients: ipc.WatcherClient[]) =>
    act(async () => {
      mockWatcher.clients = clients;
      ipc.mockBus.dispatchEvent(new CustomEvent(STATE_CHANGED, { detail: ["watcherStatus"] }));
      await new Promise((r) => setTimeout(r, 50));
    });
  await send(client(1, "Playing", false));
  expect(screen.queryByRole("listitem")).toBeNull();

  await send(client(1, "Playing", false), client(2, "Waiting", true), client(3, null, true));
  const rows = screen.getAllByRole("listitem");
  expect(rows).toHaveLength(2);
  expect(rows[0]).toHaveTextContent(`Waiting ${t("check.waits")}`);
  // hide-names mode blurs whatever carries data-pii
  expect(within(rows[0]).getByText("Waiting")).toHaveAttribute("data-pii");
  expect(rows[1]).toHaveTextContent(t("check.anon"));

  const call = vi.spyOn(ipc, "call");
  await userEvent.click(within(rows[0]).getByRole("button", { name: t("check.show") }));
  expect(call).toHaveBeenCalledWith("watcher_show", { pid: 2 });

  await send(client(2, "Waiting", false));
  expect(screen.queryByRole("listitem")).toBeNull();
});

test("botCheck off hides the bar even at a bot check", async () => {
  function Synced() {
    useStateSync();
    return <CheckBar />;
  }
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Synced />
    </QueryClientProvider>,
  );
  const send = (...clients: ipc.WatcherClient[]) =>
    act(async () => {
      mockWatcher.clients = clients;
      ipc.mockBus.dispatchEvent(new CustomEvent(STATE_CHANGED, { detail: ["watcherStatus"] }));
      await new Promise((r) => setTimeout(r, 50));
    });
  await send(client(2, "Waiting", true));
  expect(screen.getAllByRole("listitem")).toHaveLength(1);
  await mockCall("settings_set", { patch: { watcher: { botCheck: false } } });
  act(() => ipc.mockBus.dispatchEvent(new CustomEvent(STATE_CHANGED, { detail: ["settings"] })));
  await new Promise((r) => setTimeout(r, 50));
  expect(screen.queryByRole("listitem")).toBeNull();
  await mockCall("settings_set", { patch: { watcher: { botCheck: true } } });
  act(() => ipc.mockBus.dispatchEvent(new CustomEvent(STATE_CHANGED, { detail: ["settings"] })));
  await new Promise((r) => setTimeout(r, 50));
  expect(screen.getAllByRole("listitem")).toHaveLength(1);
});
