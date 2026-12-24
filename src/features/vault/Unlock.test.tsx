import * as Tooltip from "@radix-ui/react-tooltip";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactElement } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import * as ipc from "@/lib/ipc";
import { mockCall, mockVault, resetVaultMock } from "@/lib/mock";
import { t } from "@/lib/i18n";
import { Unlock } from "./Unlock";

const status = {
  exists: true,
  unlocked: false,
  mode: "password",
  rememberActive: false,
  damaged: false,
  kept: 0,
} as const;

function setup() {
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <Tooltip.Provider>
        <Unlock status={status} auto={false} onAutoDone={() => {}} />
      </Tooltip.Provider>
    </QueryClientProvider>,
  );
}

beforeEach(resetVaultMock);
afterEach(() => vi.restoreAllMocks());

test("an empty password is refused inline without calling the vault", async () => {
  const user = userEvent.setup();
  setup();
  await user.click(await screen.findByRole("button", { name: t("vault.unlock") }));
  expect(await screen.findByText(t("vault.err.empty"))).toBeInTheDocument();
  expect(mockVault.lastArgs.vault_unlock).toBeUndefined();
});

test("a Lock that cancels the unlock is not shown as an error", async () => {
  const user = userEvent.setup();
  const spy = vi.spyOn(ipc, "call").mockRejectedValue(new Error("vault_unlock: VAULT_WAS_LOCKED"));
  setup();
  await user.type(await screen.findByLabelText(t("vault.password")), "anything");
  await user.click(screen.getByRole("button", { name: t("vault.unlock") }));
  expect(spy).toHaveBeenCalledWith("vault_unlock", { password: "anything", remember: false });
  await vi.waitFor(() =>
    expect(screen.getByRole("button", { name: t("vault.unlock") })).toBeEnabled(),
  );
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByText(t("vault.err.wrong"))).toBeNull();
});

test("a vault from another computer says so and shows the ways on", async () => {
  const user = userEvent.setup();
  vi.spyOn(ipc, "call").mockRejectedValue(new Error("vault_unlock: VAULT_OTHER_PC"));
  setup();
  await user.type(await screen.findByLabelText(t("vault.password")), "anything");
  await user.click(screen.getByRole("button", { name: t("vault.unlock") }));
  expect(await screen.findByText(t("vault.err.otherPc"))).toBeInTheDocument();
  expect(
    await screen.findByRole("button", { name: t("vault.damaged.restore") }),
  ).toBeInTheDocument();
  expect(await screen.findByRole("button", { name: t("vault.new.open") })).toBeInTheDocument();
});

test("a forgotten password: a new vault only after a yes, and the way there stays", async () => {
  const user = userEvent.setup();
  await mockCall("vault_create", { mode: "password", password: "correct horse" });
  await mockCall("vault_lock");
  setup();
  const field = await screen.findByLabelText(t("vault.password"));
  expect(screen.queryByRole("button", { name: t("vault.new.forgot") })).toBeNull();
  await user.type(field, "wrong horse{Enter}");
  const forgot = await screen.findByRole("button", { name: t("vault.new.forgot") });
  await user.type(field, "x"); // the error goes, the button stays
  expect(forgot).toBeInTheDocument();
  await user.click(forgot);
  expect(screen.getByRole("button", { name: t("vault.new.cancel") })).toHaveFocus();
  await user.click(screen.getByRole("button", { name: t("vault.new.cancel") }));
  expect(mockVault.lastArgs).not.toHaveProperty("vault_start_new");
  await user.click(screen.getByRole("button", { name: t("vault.new.forgot") }));
  await user.click(screen.getByRole("button", { name: t("vault.new.go") }));
  await vi.waitFor(() => expect(mockVault.lastArgs).toHaveProperty("vault_start_new"));
  expect(await mockCall("vault_status")).toMatchObject({ exists: false });
});

test("a refused new vault says why and stays open", async () => {
  const user = userEvent.setup();
  const orig = ipc.call;
  vi.spyOn(ipc, "call").mockImplementation((cmd, args) =>
    cmd === "vault_start_new"
      ? Promise.reject(new Error("vault_start_new: The vault opens fine."))
      : cmd === "vault_unlock"
        ? Promise.reject(new Error("vault_unlock: VAULT_DAMAGED"))
        : orig(cmd, args as never),
  );
  setup();
  await user.type(await screen.findByLabelText(t("vault.password")), "anything{Enter}");
  await user.click(await screen.findByRole("button", { name: t("vault.new.open") }));
  await user.click(screen.getByRole("button", { name: t("vault.new.go") }));
  expect(await screen.findByText("The vault opens fine.")).toHaveAttribute("role", "alert");
  expect(screen.getByRole("button", { name: t("vault.new.go") })).toBeEnabled();
});

test("on a Mac the unlock that waits says what the password window wants", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Macintosh");
  vi.spyOn(ipc, "call").mockReturnValue(new Promise<never>(() => {}));
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Unlock status={{ ...status, mode: "os" }} auto onAutoDone={() => {}} />
    </QueryClientProvider>,
  );
  expect(screen.getByText(t("vault.unlock.osBody"))).toBeInTheDocument();
  expect(
    await screen.findByText(t("vault.unlock.macAsks"), undefined, { timeout: 3000 }),
  ).toBeInTheDocument();
});

const PW = "correct horse";
const lockedPasswordVault = async () => {
  await mockCall("vault_create", { mode: "password", password: PW });
  await mockCall("vault_lock");
};
function mount(el: ReactElement) {
  return render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <Tooltip.Provider>{el}</Tooltip.Provider>
    </QueryClientProvider>,
  );
}

test("a remembered-password auto unlock that fails shows the form, not an error", async () => {
  await lockedPasswordVault();
  const onAutoDone = vi.fn();
  mount(<Unlock status={status} auto onAutoDone={onAutoDone} />);
  expect(onAutoDone).toHaveBeenCalledTimes(1);
  await vi.waitFor(() =>
    expect(mockVault.lastArgs.vault_unlock).toEqual({ password: null, remember: false }),
  );
  await vi.waitFor(() =>
    expect(screen.getByRole("button", { name: t("vault.unlock") })).toBeEnabled(),
  );
  expect(screen.queryByRole("alert")).toBeNull();
});

test("an unlock that finds the file damaged opens the recovery panel", async () => {
  const user = userEvent.setup();
  await lockedPasswordVault();
  mockVault.setDamaged(true);
  mount(<Unlock status={status} auto={false} onAutoDone={() => {}} />);
  await user.type(await screen.findByLabelText(t("vault.password")), "anything");
  await user.click(screen.getByRole("button", { name: t("vault.unlock") }));
  expect(
    await screen.findByRole("button", { name: t("vault.damaged.restore") }),
  ).toBeInTheDocument();
});

test("a locked vault says that running accounts still rejoin", () => {
  mount(<Unlock status={{ ...status, kept: 2 }} auto={false} onAutoDone={() => {}} />);
  expect(screen.getByRole("status")).toHaveTextContent(t("vault.kept", { n: 2 }));
});

test("a damaged vault at startup shows the recovery screen, not the password form", async () => {
  mount(<Unlock status={{ ...status, damaged: true }} auto={false} onAutoDone={() => {}} />);
  expect(screen.getByText(t("vault.damaged.title"))).toBeInTheDocument();
  expect(
    await screen.findByRole("button", { name: t("vault.damaged.restore") }),
  ).toBeInTheDocument();
  expect(screen.queryByLabelText(t("vault.password"))).toBeNull();
});

test("successful unlock updates cached vault status without a duplicate vault_status fetch", async () => {
  const user = userEvent.setup();
  await lockedPasswordVault();
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  qc.setQueryData(["vault"], status);
  const orig = ipc.call;
  const calls: string[] = [];
  vi.spyOn(ipc, "call").mockImplementation((cmd, args) => {
    calls.push(cmd);
    return orig(cmd, args as never);
  });
  render(
    <QueryClientProvider client={qc}>
      <Tooltip.Provider>
        <Unlock status={status} auto={false} onAutoDone={() => {}} />
      </Tooltip.Provider>
    </QueryClientProvider>,
  );
  await user.type(await screen.findByLabelText(t("vault.password")), PW);
  await user.click(screen.getByRole("checkbox"));
  await user.click(screen.getByRole("button", { name: t("vault.unlock") }));
  await vi.waitFor(() =>
    expect(qc.getQueryData(["vault"])).toMatchObject({ unlocked: true, rememberActive: true }),
  );
  expect(calls.filter((c) => c === "vault_status")).toHaveLength(0);
});
