import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import * as Tooltip from "@radix-ui/react-tooltip";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { t } from "@/lib/i18n";
import { mockFarm, mockHistory, mockVault, resetAccountsMock } from "@/lib/mock";
import { FarmCard } from "./FarmCard";
import { RecapCard } from "./RecapCard";

function open() {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Tooltip.Provider>
        <FarmCard />
        <RecapCard />
      </Tooltip.Provider>
    </QueryClientProvider>,
  );
}
const card = () => screen.findByRole("region", { name: new RegExp(t("recap.title")) });

beforeEach(() => {
  resetAccountsMock(3);
  mockFarm.rows = [];
  mockHistory.recap = {
    from: "2026-12-14",
    sec: 40 * 3600,
    before: 38 * 3600,
    rows: [
      { accountId: "acc-1", sec: 30 * 3600, drops: 0 },
      { accountId: "acc-9", sec: 6 * 3600, drops: 1 }, // removed meanwhile
      { accountId: "acc-0", sec: 4 * 3600, drops: 2 },
    ],
  };
});

test("last week in one card until it is closed", async () => {
  open();
  const c = await card();
  expect(c).toHaveTextContent("December 14");
  expect(c).toHaveTextContent("40 h 0 min");
  expect(c).toHaveTextContent(t("recap.more", { time: "2 h 0 min" }));
  const rows = within(c).getAllByRole("listitem");
  expect(rows).toHaveLength(2);
  expect(rows[0]).toHaveTextContent(t("recap.clean"));
  expect(rows[1]).toHaveTextContent(t("recap.dropped", { n: 2 }));
  expect(rows[0].querySelectorAll("[data-pii]")).toHaveLength(2);
  await userEvent.click(within(c).getByRole("button", { name: t("recap.close") }));
  await waitFor(() => expect(screen.queryByRole("region")).toBeNull());
  expect(mockVault.lastArgs).toHaveProperty("history_recap_clear");
});

test("it waits while the away summary is on screen", async () => {
  mockFarm.rows = [{ accountId: "acc-0", ranSec: 60, drops: 0, rejoins: 0, down: false }];
  open();
  await screen.findByRole("region", { name: t("farm.title") });
  expect(screen.getAllByRole("region")).toHaveLength(1);
  await userEvent.click(screen.getByRole("button", { name: t("farm.close") }));
  expect(await card()).toBeInTheDocument();
});

test("an away summary of only removed accounts shows nothing, so it does not hold the week back", async () => {
  mockFarm.rows = [{ accountId: "acc-9", ranSec: 60, drops: 0, rejoins: 0, down: false }];
  open();
  expect(await card()).toBeInTheDocument();
});
