import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import * as Tooltip from "@radix-ui/react-tooltip";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { t } from "@/lib/i18n";
import { mockBus, type FarmRow } from "@/lib/ipc";
import { mockFarm, mockVault, resetAccountsMock } from "@/lib/mock";
import { FarmCard } from "./FarmCard";
import { STATE_CHANGED, useStateSync } from "./useStateSync";

const row = (n: number, more: Partial<FarmRow> = {}): FarmRow => ({
  ...{ accountId: `acc-${n}`, ranSec: 3 * 3600 + 5 * 60, drops: 0, rejoins: 0, down: false },
  ...more,
});

function open() {
  function Synced() {
    useStateSync();
    return <FarmCard />;
  }
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Tooltip.Provider>
        <Synced />
      </Tooltip.Provider>
    </QueryClientProvider>,
  );
}
/** Rust: back after a while, or news for the open card. */
const send = (rows: FarmRow[]) =>
  act(async () => {
    mockFarm.rows = rows;
    mockBus.dispatchEvent(new CustomEvent(STATE_CHANGED, { detail: ["farm"] }));
    await new Promise((r) => setTimeout(r, 50));
  });
const card = () => screen.queryByRole("region", { name: t("farm.title") });

beforeEach(() => {
  resetAccountsMock(3);
  mockFarm.rows = [];
});

test("the summary shows up when Rust has one, in its order, and closing it clears it", async () => {
  open();
  await send([]);
  expect(card()).toBeNull(); // nothing to say

  await send([
    row(1, { drops: 3, rejoins: 2, down: true, ranSec: 59 }),
    row(0),
    row(9), // removed meanwhile
  ]);
  const rows = within(card()!).getAllByRole("listitem");
  expect(rows).toHaveLength(2);
  expect(rows[0]).toHaveTextContent("Dropped 3× · Rejoined 2×");
  expect(rows[0]).toHaveTextContent("0 min");
  expect(rows[0]).toHaveTextContent(t("farm.down"));
  expect(rows[1]).toHaveTextContent("3 h 5 min");
  expect(rows[1]).not.toHaveTextContent("Dropped");
  // hide-names mode blurs whatever carries data-pii
  expect(rows[0].querySelectorAll("[data-pii]")).toHaveLength(2);

  await userEvent.click(screen.getByRole("button", { name: t("farm.close") }));
  await waitFor(() => expect(card()).toBeNull());
  expect(mockVault.lastArgs).toHaveProperty("farm_clear");
});
