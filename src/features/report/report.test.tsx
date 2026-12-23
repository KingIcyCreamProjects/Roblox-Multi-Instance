import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import * as events from "@/lib/events";
import { t } from "@/lib/i18n";
import { mockProblem } from "@/lib/mock";
import { issueUrl, reportText } from "./issue";
import { ReportSheet } from "./ReportSheet";
import { openReport } from "./store";

const parts = (url: string) => new URL(url).searchParams;

test("a long log loses its oldest lines, never the words of the user", () => {
  const log = Array.from({ length: 200 }, (_, i) => `line ${i} ${"é&".repeat(20)}`);
  const text = reportText({ info: ["RMI 1.4.0"], log, locked: false });
  const { url, cut } = issueUrl("It broke\nafter a click", text);
  expect(cut).toBe(true);
  expect(url.length).toBeLessThanOrEqual(7500);
  const body = parts(url).get("body")!;
  expect(parts(url).get("title")).toBe("It broke");
  expect(body).toContain("It broke\nafter a click");
  expect(body).toContain("RMI 1.4.0");
  expect(body).toContain("line 199");
  expect(body).not.toContain("line 0 ");
  expect(issueUrl("", "short")).toMatchObject({ cut: false });
});

test("what the owner reads and changes is what goes to GitHub", async () => {
  const open = vi.spyOn(events, "openExternal").mockResolvedValue(undefined);
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ReportSheet />
    </QueryClientProvider>,
  );
  openReport();
  const text = await screen.findByRole<HTMLTextAreaElement>("textbox", { name: t("rep.with") });
  expect(text.value).toBe(reportText(mockProblem.report));
  fireEvent.change(text, { target: { value: "only this" } });
  await userEvent.type(screen.getByLabelText(t("rep.what")), "No sound");
  expect(open).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: t("rep.open") }));
  const q = parts(open.mock.calls[0]![0]);
  expect(q.get("title")).toBe("No sound");
  expect(q.get("body")).toBe("No sound\n\n~~~~~~\nonly this\n~~~~~~\n");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});
