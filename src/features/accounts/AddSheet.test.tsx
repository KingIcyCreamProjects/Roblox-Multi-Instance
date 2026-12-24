import * as Tooltip from "@radix-ui/react-tooltip";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useUi } from "@/app/store";
import { useToasts } from "@/components/Toasts";
import { t } from "@/lib/i18n";
import * as ipc from "@/lib/ipc";
import { AddSheet } from "./AddSheet";

afterEach(() => {
  vi.restoreAllMocks();
  useUi.setState((u) => ({ lastError: null, add: { ...u.add, open: false } }));
  useToasts.setState({ items: [] });
});

/** Paste two lines, press Add, close the pop-up before the answer comes. */
async function addThenClose() {
  let ok!: (r: ipc.AddResult[]) => void;
  let bad!: (e: Error) => void;
  vi.spyOn(ipc, "call").mockImplementation(
    (() => new Promise((res, rej) => ((ok = res), (bad = rej)))) as typeof ipc.call,
  );
  useUi.setState((u) => ({ add: { ...u.add, open: true, tab: "pending" } }));
  const user = userEvent.setup();
  const view = render(
    <QueryClientProvider client={new QueryClient()}>
      <Tooltip.Provider>
        <AddSheet />
      </Tooltip.Provider>
    </QueryClientProvider>,
  );
  const area = screen.getByLabelText<HTMLTextAreaElement>(t("add.pending.body"));
  await user.type(area, "orbit:pw{Enter}oops");
  await user.click(within(area.form!).getByRole("button", { name: t("add.cta") }));
  view.unmount();
  return { ok, bad };
}

test("closed while adding: a failure still shows", async () => {
  const { bad } = await addThenClose();
  await act(async () => bad(new Error("accounts_add_pending: Save failed")));
  expect(useUi.getState().lastError).toBe("Save failed");
});

test("closed while adding: lines that were not added are told", async () => {
  const { ok } = await addThenClose();
  await act(async () =>
    ok([
      { line: 1, status: "added", username: "orbit", message: null },
      { line: 2, status: "invalid", username: null, message: "no" },
    ]),
  );
  expect(useToasts.getState().items.map((x) => x.message)).toEqual([
    t("add.toast1"),
    t("add.toastBad1"),
  ]);
});
