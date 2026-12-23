import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { t } from "@/lib/i18n";
import * as ipc from "@/lib/ipc";
import { mockAlert } from "@/lib/mock";
import { AlertSection } from "./AlertSection";

const LINK = "https://discord.com/api/webhooks/123456/secret-token-wxyz";
const field = () => screen.findByLabelText(t("alert.link"));

beforeEach(() => {
  mockAlert.hint = null;
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <AlertSection />
    </QueryClientProvider>,
  );
});
afterEach(() => vi.restoreAllMocks());

test("a link is pasted hidden, saved, and from then on only its end is shown", async () => {
  const input = await field();
  expect(input).toHaveAttribute("type", "password");
  expect(screen.getAllByRole("listitem")).toHaveLength(3);
  expect(await screen.findByText(t("alert.watcherOff"))).toBeInTheDocument();

  await userEvent.type(input, LINK);
  await userEvent.click(screen.getByRole("button", { name: t("alert.save") }));
  expect(await screen.findByText(t("alert.ends", { end: "wxyz" }))).toBeInTheDocument();
  expect(document.body.innerHTML).not.toContain("secret-token");

  await userEvent.click(screen.getByRole("button", { name: t("alert.test") }));
  expect(await screen.findByText(t("alert.sent"))).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: t("alert.remove") }));
  expect(await field()).toHaveValue("");
});

test("a refused link and a failed test say why, and the buttons work again", async () => {
  const input = await field();
  await userEvent.type(input, "https://evil.example/x");
  await userEvent.click(screen.getByRole("button", { name: t("alert.save") }));
  expect(await screen.findByRole("alert")).toHaveTextContent("not a Discord webhook link");
  expect(input).toHaveValue("https://evil.example/x");

  await userEvent.clear(input);
  await userEvent.type(input, LINK);
  await userEvent.click(screen.getByRole("button", { name: t("alert.save") }));
  const test = await screen.findByRole("button", { name: t("alert.test") });
  vi.spyOn(ipc, "call").mockRejectedValueOnce(new Error("Can't reach Discord"));
  await userEvent.click(test);
  expect(await screen.findByRole("alert")).toHaveTextContent("Can't reach Discord");
  expect(test).toBeEnabled();
});
