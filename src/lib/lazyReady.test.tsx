import { render, screen } from "@testing-library/react";
import { ErrorBoundary } from "@/app/ErrorBoundary";
import { lazyReady, warmUp } from "./lazyReady";

test("a warmed-up page is there on its first render", async () => {
  const load = vi.fn(() => Promise.resolve(() => <p>page</p>));
  const Page = lazyReady(load);
  expect(load).not.toHaveBeenCalled(); // nothing is fetched before warmUp or the first visit
  warmUp();
  await vi.waitFor(() => expect(load).toHaveBeenCalledTimes(1));
  await load.mock.results[0]!.value;
  await Promise.resolve();
  const { container } = render(<Page />);
  expect(container).toHaveTextContent("page");
  expect(load).toHaveBeenCalledTimes(1);
});

test("not warmed up: shows once loaded; a failed warm-up is tried again", async () => {
  const load = vi
    .fn<() => Promise<() => React.JSX.Element>>()
    .mockRejectedValueOnce(new Error("offline"))
    .mockResolvedValue(() => <p>late</p>);
  const Page = lazyReady(load);
  const rare = vi.fn(() => Promise.resolve(() => <p>rare</p>));
  lazyReady(rare, false);
  warmUp();
  await vi.waitFor(() => expect(load).toHaveBeenCalledTimes(1));
  await load.mock.results[0]!.value.catch(() => {});
  render(<Page />);
  expect(await screen.findByText("late")).toBeInTheDocument();
  expect(load).toHaveBeenCalledTimes(2);
  expect(rare).not.toHaveBeenCalled(); // only loads when it shows
});

test("a page that cannot load lands in the ErrorBoundary", async () => {
  const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
  try {
    const Page = lazyReady(() => Promise.reject(new Error("chunk gone")), false);
    render(
      <ErrorBoundary>
        <Page />
      </ErrorBoundary>,
    );
    // the screen for it is a chunk of its own, slow to load while other tests run
    expect(await screen.findByRole("alert", {}, { timeout: 5000 })).toBeInTheDocument();
  } finally {
    quiet.mockRestore();
  }
});
