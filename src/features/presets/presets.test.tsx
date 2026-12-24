import * as Tooltip from "@radix-ui/react-tooltip";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { label } from "@/features/accounts/model";
import { t } from "@/lib/i18n";
import * as ipc from "@/lib/ipc";
import { call, type Preset } from "@/lib/ipc";
import { mockPresets, resetAccountsMock } from "@/lib/mock";
import { LockNote } from "./LockNote";
import { clock, sumText, whenText, whyNot } from "./model";
import { PresetsPage } from "./PresetsPage";

const night: Preset = {
  id: "p1",
  name: "Night farm",
  accounts: ["acc-0", "acc-1", "gone"],
  ...{ destination: "", server: "", mode: "any", graphics: null },
  schedule: { on: true, days: [1, 2], start: "22:00", stop: "08:00" },
};
const show = (el: ReactNode) =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <Tooltip.Provider>{el}</Tooltip.Provider>
    </QueryClientProvider>,
  );
beforeEach(() => resetAccountsMock(4));
const saved = async () => (await call("settings_get")).presets!;

test("a new preset is saved with its accounts, days and times, and only on Save", async () => {
  show(<PresetsPage />);
  await userEvent.click(await screen.findByRole("button", { name: t("pre.new") }));
  const dialog = within(await screen.findByRole("dialog"));
  const save = dialog.getByRole("button", { name: t("pre.ed.save") });
  expect(save).toBeDisabled(); // nobody is picked
  const [one, two] = (await call("accounts_list")).accounts;
  await userEvent.click(dialog.getByRole("checkbox", { name: label(two!) }));
  await userEvent.click(dialog.getByRole("checkbox", { name: label(one!) }));
  await userEvent.clear(dialog.getByLabelText(t("pre.ed.name")));
  await userEvent.type(dialog.getByLabelText(t("pre.ed.name")), "Evening");
  await userEvent.click(dialog.getByRole("switch", { name: t("pre.ed.clock") }));
  for (const d of ["Saturday", "Sunday"])
    await userEvent.click(dialog.getByRole("button", { name: d }));
  fireEvent.change(dialog.getByLabelText(t("pre.ed.start")), { target: { value: "18:30" } });
  expect(await saved()).toEqual([]);
  await userEvent.click(save);
  await waitFor(async () =>
    expect(await saved()).toMatchObject([
      {
        name: "Evening",
        accounts: [one!.id, two!.id], // in list order, not in the order of the clicks
        schedule: { on: true, days: [1, 2, 3, 4, 5], start: "18:30", stop: "08:00" },
      },
    ]),
  );
});

test("a row says why the clock did not start it, starts, stops, and deletes with a way back", async () => {
  await call("settings_set", { patch: { presets: [night] } });
  mockPresets.state = {
    p1: { miss: { at: "2026-12-21T22:00", why: "locked", text: null }, next: null },
  };
  show(<PresetsPage />);
  expect(await screen.findByText(/RMI was locked/)).toBeInTheDocument();
  expect(screen.getByText(t("pre.count", { n: 2 }), { exact: false })).toBeInTheDocument();

  mockPresets.state = { p1: { on: true, up: 2, until: "2026-12-24T08:00" } };
  await userEvent.click(screen.getByRole("button", { name: t("pre.edit", { name: night.name }) }));
  await userEvent.click(await screen.findByRole("button", { name: t("pre.ed.save") }));
  // the account that is gone left with the save
  await waitFor(async () => expect((await saved())[0]!.accounts).toEqual(["acc-0", "acc-1"]));
  await userEvent.click(
    await screen.findByRole("button", { name: t("pre.stopNamed", { name: night.name }) }),
  );
  expect(
    await screen.findByRole("button", { name: t("pre.startNamed", { name: night.name }) }),
  ).toBeEnabled();

  await userEvent.click(screen.getByRole("button", { name: t("pre.edit", { name: night.name }) }));
  await userEvent.click(await screen.findByRole("button", { name: t("pre.ed.delete") }));
  await waitFor(async () => expect(await saved()).toEqual([]));
  expect(await screen.findByText(t("pre.empty"))).toBeInTheDocument();
});

test("what would keep the clock from starting is said before, with the switch for it", async () => {
  await call("settings_set", {
    patch: { presets: [night], vault: { autoLockMin: 15, lockOnSleep: true } },
  });
  mockPresets.sleepMin = 30;
  show(<PresetsPage />);
  expect(await screen.findByText(/goes to sleep after 30 minutes/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: t("pre.chk.keepOpen") }));
  await waitFor(async () =>
    expect((await call("settings_get")).vault).toMatchObject({
      autoLockMin: 0,
      lockOnSleep: false,
    }),
  );
  await waitFor(() => expect(screen.queryByText(/locks itself/)).toBeNull());
});

test("when the accounts do not load it says so and tries again, instead of loading forever", async () => {
  await call("settings_set", { patch: { presets: [night] } });
  const real = ipc.call;
  const spy = vi
    .spyOn(ipc, "call")
    .mockImplementation((cmd, args) =>
      cmd === "accounts_list" ? Promise.reject("no") : real(cmd as never, args as never),
    );
  show(<PresetsPage />);
  expect(await screen.findByRole("alert")).toHaveTextContent(t("accounts.loadErr"));
  spy.mockRestore();
  await userEvent.click(screen.getByRole("button", { name: t("error.retry") }));
  expect(await screen.findByText("Night farm")).toBeInTheDocument();
});

test("the lock screen says what will not start, without its name in privacy mode", async () => {
  const p = (n: number) => String(n).padStart(2, "0");
  const d = new Date(Date.now() + 3_600_000);
  const next = `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:00`;
  await call("settings_set", { patch: { presets: [night], ui: { showUsernames: true } } });
  mockPresets.state = { p1: { next } };
  const { unmount } = show(<LockNote />);
  expect(await screen.findByRole("status")).toHaveTextContent(/^Night farm starts/);
  unmount();
  await call("settings_set", { patch: { ui: { showUsernames: false } } });
  show(<LockNote />);
  expect(await screen.findByRole("status")).toHaveTextContent(/^A preset starts/);
});

test("the sentences know midnight, tomorrow and what is missing", () => {
  const s = night.schedule;
  expect(clock("22:00")).toBe("10:00 PM");
  expect(sumText(s)).toBe(
    "Mon, Tue at 10:00 PM. At 8:00 AM the next day RMI closes these accounts.",
  );
  expect(sumText({ ...s, start: "07:00" })).toContain("At 8:00 AM RMI closes");
  const now = new Date("2026-12-23T23:30");
  expect(whenText("2026-12-23T23:59", now)).toBe("today, 11:59 PM");
  expect(whenText("2026-12-24T00:01", now)).toBe("tomorrow, 12:01 AM");
  expect(whenText("2026-12-26T08:00", now)).toBe("Sat, 8:00 AM");
  expect(whyNot({ ...night, accounts: [] })).toBe(t("pre.ed.noWho"));
  expect(whyNot({ ...night, schedule: { ...s, days: [] } })).toBe(t("pre.ed.noDays"));
  expect(whyNot({ ...night, schedule: { ...s, on: false, days: [] } })).toBeNull();
});
