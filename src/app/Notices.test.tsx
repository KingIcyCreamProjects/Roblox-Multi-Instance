import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useReport } from "@/features/report/store";
import { t } from "@/lib/i18n";
import { call } from "@/lib/ipc";
import { mockPresets, mockProblem } from "@/lib/mock";
import { Notices } from "./Notices";
import { useUi } from "./store";

const show = () =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Notices />
    </QueryClientProvider>,
  );
beforeEach(() => {
  localStorage.clear();
  useUi.setState({ route: "home" });
  useReport.setState({ open: false });
});

test("a crash is asked about once, whatever the answer", async () => {
  mockProblem.crash = true;
  const { unmount } = show();
  await userEvent.click(await screen.findByRole("button", { name: t("rep.crash.no") }));
  expect(screen.queryByText(t("rep.crash"))).toBeNull();
  expect(useReport.getState().open).toBe(false);
  await waitFor(async () => expect(await call("crash_pending")).toBe(false));
  unmount();

  mockProblem.crash = true;
  show();
  await userEvent.click(await screen.findByRole("button", { name: t("rep.crash.yes") }));
  expect(useReport.getState().open).toBe(true);
});

test("a version that was put back is said until it is read", async () => {
  mockProblem.back = { bad: "1.5.0", now: "1.4.0" };
  show();
  expect(await screen.findByText(/^Version 1\.5\.0 did not start/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: t("rep.back.ok") }));
  expect(screen.queryByText(/did not start/)).toBeNull();
  await waitFor(async () => expect(await call("update_started")).toBeNull());
});

test("a missed start is said once, and a later one again", async () => {
  await call("settings_set", {
    patch: {
      presets: [
        {
          ...{ id: "p1", name: "Night farm", accounts: ["acc-0"], destination: "", server: "" },
          ...{ mode: "any", graphics: null },
          schedule: { on: true, days: [1], start: "22:00", stop: null },
        },
      ],
    },
  });
  const miss = (at: string) => ({ miss: { at, why: "offline" as const, text: null } });
  mockPresets.state = { p1: miss("2026-12-21T22:00") };
  const first = show();
  expect(await screen.findByText(/^Night farm did not start .* no internet/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: t("pre.bar.ok") }));
  first.unmount();
  const second = show();
  await call("presets_status");
  await waitFor(() => expect(screen.queryByText(/did not start/)).toBeNull());
  second.unmount();
  mockPresets.state = { p1: miss("2026-12-22T22:00") };
  show();
  expect(await screen.findByText(/^Night farm did not start/)).toBeInTheDocument();
});
