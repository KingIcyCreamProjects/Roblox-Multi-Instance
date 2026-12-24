import * as Tooltip from "@radix-ui/react-tooltip";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { t } from "@/lib/i18n";
import type { AccountHistory } from "@/lib/ipc";
import * as ipc from "@/lib/ipc";
import { mockHistory, mockWeek } from "@/lib/mock";
import { History, when } from "./History";

function open(h: AccountHistory | null) {
  if (h) mockHistory.accounts = { a: h };
  else vi.spyOn(ipc, "call").mockResolvedValue(null);
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <Tooltip.Provider>
        <History id="a" />
      </Tooltip.Provider>
    </QueryClientProvider>,
  );
}
afterEach(() => {
  mockHistory.accounts = {};
  vi.restoreAllMocks();
});

test("the week, and every drop with its reason in words", async () => {
  const now = Math.floor(Date.now() / 1000);
  const whys = ["idle", "connection", "elsewhere", "server", "rule", "unknown"] as const;
  const days = mockWeek([1, 0, 0, 0, 0, 2.5, 0.2], [0, 0, 0, 0, 0, 2, 0]);
  days[6].idle = 4;
  open({ days, drops: whys.map((why, i) => ({ at: now - i, why, back: i === 0 ? 14 : null })) });
  expect(await screen.findByText("3 h 42 min")).toBeInTheDocument();
  const [week, drops] = screen.getAllByRole("list");
  const day = within(week).getAllByRole("listitem");
  expect(day).toHaveLength(7);
  expect(day[5].getAttribute("aria-label")).toMatch(/: 2 h 30 min, dropped 2×$/);
  expect(day[6].getAttribute("aria-label")).toMatch(/: 12 min$/);
  expect(within(drops).getAllByRole("listitem")).toHaveLength(3);
  expect(within(drops).getAllByRole("listitem")[0]).toHaveTextContent(/back after 14 s/);
  expect(within(drops).getAllByRole("listitem")[1]).toHaveTextContent(/not back/);
  await userEvent.click(screen.getByRole("button", { name: t("history.all", { n: 6 }) }));
  // no reason Rust sends may show up as a raw key
  for (const why of whys)
    expect(within(drops).getByText(t(`history.why.${why}`))).toBeInTheDocument();
  expect(drops).not.toHaveTextContent("history.");
  expect(screen.getByText(t("history.idle", { n: 4 }))).toBeInTheDocument();
});

test("nothing played says so, and switched off shows nothing", async () => {
  const { unmount } = open({ days: mockWeek([]), drops: [] });
  expect(await screen.findByText(t("history.none"))).toBeInTheDocument();
  unmount();
  const { container } = open(null);
  await new Promise((r) => setTimeout(r, 20));
  expect(container).toBeEmptyDOMElement();
});

test("when a drop was: today, yesterday, a weekday, a date", () => {
  const now = new Date(2026, 11, 23, 15, 0).getTime();
  const at = (d: number, h: number) => new Date(2026, 11, d, h, 5).getTime() / 1000;
  expect(when(at(23, 0), now)).toBe("Today 00:05");
  expect(when(at(22, 23), now)).toBe("Yesterday 23:05");
  expect(when(at(18, 9), now)).toBe("Friday 09:05");
  expect(when(at(2, 9), now)).toBe("Dec 2 09:05");
});

test("an account opened again a minute later shows its new hours at once", async () => {
  const now = vi.spyOn(Date, "now");
  const at = Date.now();
  const spy = vi.spyOn(ipc, "call").mockResolvedValue({ days: mockWeek([]), drops: [] });
  // as in the app: nothing goes stale by itself
  const qc = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
  const show = () =>
    render(
      <QueryClientProvider client={qc}>
        <Tooltip.Provider>
          <History id="a" />
        </Tooltip.Provider>
      </QueryClientProvider>,
    );
  const first = show();
  await screen.findByText(t("history.none"));
  first.unmount();
  const again = show();
  expect(spy).toHaveBeenCalledTimes(1);
  again.unmount();
  now.mockReturnValue(at + 90_000);
  show();
  expect(spy).toHaveBeenCalledTimes(2);
  await screen.findByText(t("history.none"));
});
