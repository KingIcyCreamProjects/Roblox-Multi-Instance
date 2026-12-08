import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { useUi } from "@/app/store";
import { mockBus, UPDATE_PROGRESS } from "@/lib/ipc";
import { t } from "@/lib/i18n";
import { mockUpdate } from "@/lib/mock";
import { UpdateBanner, UpdateGate } from "./UpdateGate";

const wrap = (ui: ReactNode) =>
  render(<QueryClientProvider client={new QueryClient()}>{ui}</QueryClientProvider>);

test("the screen says it is checking, then shows the update's download", () => {
  const { rerender } = wrap(<UpdateGate phase={{ phase: "checking" }} />);
  expect(screen.getByText(t("upd.checking"))).toBeInTheDocument();
  rerender(
    <QueryClientProvider client={new QueryClient()}>
      <UpdateGate phase={{ phase: "installing", version: "1.2.0" }} />
    </QueryClientProvider>,
  );
  expect(screen.getByText(t("upd.installing", { v: "1.2.0" }))).toBeInTheDocument();
  act(() => {
    mockBus.dispatchEvent(
      new CustomEvent(UPDATE_PROGRESS, { detail: [5 * 1048576, 20 * 1048576] }),
    );
  });
  expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "25");
  expect(screen.getByText(t("upd.progress", { done: "5.0", total: "20.0" }))).toBeInTheDocument();
});

test("the bar shows a found update; a failed restart leaves the reason in the error bar", async () => {
  const user = userEvent.setup();
  mockUpdate.version = null;
  const { unmount } = wrap(<UpdateBanner />);
  expect(screen.queryByText(t("upd.restart"))).toBeNull();
  unmount();
  mockUpdate.version = "9.9.9";
  wrap(<UpdateBanner />);
  expect(await screen.findByText(t("upd.ready", { v: "9.9.9" }))).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: t("upd.restart") }));
  await waitFor(() => expect(useUi.getState().lastError).toMatch(/could not be installed/));
  expect(screen.getByRole("button", { name: t("upd.restart") })).toBeEnabled();
  mockUpdate.version = null;
});
