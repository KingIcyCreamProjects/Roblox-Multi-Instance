import * as Tooltip from "@radix-ui/react-tooltip";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useUi } from "@/app/store";
import * as ipc from "@/lib/ipc";
import { mockCall, mockVault, resetVaultMock } from "@/lib/mock";
import { t } from "@/lib/i18n";
import { Recovery } from "./Recovery";

const PW = "correct horse";
const PICK = t("vault.damaged.pickOf", { name: "vault-20260101-120000.rmiv" });

function setup(onRestored = () => {}) {
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <Tooltip.Provider>
        <Recovery onRestored={onRestored} />
      </Tooltip.Provider>
    </QueryClientProvider>,
  );
}

/** A password vault that is locked and damaged, as the gate sees it. */
async function damagedVault() {
  await mockCall("vault_create", { mode: "password", password: PW });
  await mockCall("vault_lock");
  mockVault.setDamaged(true);
}

beforeEach(resetVaultMock);

test("a wrong password shows the error on the field and does not restore", async () => {
  const user = userEvent.setup();
  const onRestored = vi.fn();
  await damagedVault();
  setup(onRestored);
  await user.click(screen.getByRole("button", { name: t("vault.damaged.restore") }));
  await user.type(await screen.findByLabelText(t("vault.damaged.pw")), "not it at all");
  await user.click(await screen.findByRole("button", { name: PICK }));
  expect(await screen.findByText(t("vault.err.wrong"))).toBeInTheDocument();
  expect(screen.getByLabelText(t("vault.damaged.pw"))).toHaveAttribute("aria-invalid", "true");
  expect(onRestored).not.toHaveBeenCalled();
});

test("the right password restores the picked backup and tells the parent", async () => {
  const user = userEvent.setup();
  const onRestored = vi.fn();
  await damagedVault();
  setup(onRestored);
  await user.click(screen.getByRole("button", { name: t("vault.damaged.restore") }));
  await user.type(await screen.findByLabelText(t("vault.damaged.pw")), PW);
  await user.click(await screen.findByRole("button", { name: PICK }));
  await vi.waitFor(() => expect(onRestored).toHaveBeenCalledTimes(1));
  expect(mockVault.lastArgs.vault_restore).toEqual({
    name: "vault-20260101-120000.rmiv",
    password: PW,
  });
});

test("a restore refused for another reason shows the message as an alert, not on the field", async () => {
  const user = userEvent.setup();
  await mockCall("vault_create", { mode: "password", password: PW });
  await mockCall("vault_lock"); // not damaged, so the mock refuses the restore
  setup();
  await user.click(screen.getByRole("button", { name: t("vault.damaged.restore") }));
  await user.click(await screen.findByRole("button", { name: PICK }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The vault opens fine");
  expect(screen.getByLabelText(t("vault.damaged.pw"))).toHaveAttribute("aria-invalid", "false");
});

test("it says how many backups there are, and offers no restore without one", async () => {
  await damagedVault();
  const orig = ipc.call;
  const list = [
    { name: "vault-20260102-120000.rmiv", createdAt: "2026-01-02T12:00:00Z", size: 1 },
    { name: "vault-20260101-120000.rmiv", createdAt: "2026-01-01T12:00:00Z", size: 1 },
  ];
  const spy = vi
    .spyOn(ipc, "call")
    .mockImplementation((cmd, args) =>
      cmd === "vault_backups" ? Promise.resolve(list as never) : orig(cmd, args as never),
    );
  try {
    setup();
    expect(
      await screen.findByText(/^2 backups found\. The newest is from Jan 2, 2026/),
    ).toBeVisible();
    cleanup();
    list.length = 0;
    setup();
    expect(await screen.findByText(t("vault.backups.0"))).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: t("vault.damaged.restore") })).toBeNull();
  } finally {
    spy.mockRestore();
  }
});

// the locked screen mounts no error banner: reportError would only show it after unlock
test("an Open folder failure is shown here, not queued for the banner", async () => {
  const orig = ipc.call;
  const spy = vi
    .spyOn(ipc, "call")
    .mockImplementation((cmd, args) =>
      cmd === "open_folder" ? Promise.reject(new Error("No folder.")) : orig(cmd, args as never),
    );
  vi.spyOn(console, "error").mockImplementation(() => {});
  try {
    const user = userEvent.setup();
    await damagedVault();
    setup();
    await user.click(screen.getByRole("button", { name: t("vault.damaged.openFolder") }));
    expect(await screen.findByRole("alert")).toHaveTextContent("No folder.");
    expect(useUi.getState().lastError).toBeNull();
  } finally {
    spy.mockRestore();
    vi.mocked(console.error).mockRestore();
  }
});
