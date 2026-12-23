import { useEffect, useState, type ComponentType } from "react";

const ahead: (() => Promise<unknown>)[] = [];

/** A component in its own chunk, fetched by `warmUp` (`early`) or when it first shows. Instead of
 * `React.lazy`: once React 19 has shown a Suspense fallback, even an empty one, it holds the real
 * content back for 300 ms, 10 times what the chunk takes. */
export function lazyReady<P extends object>(load: () => Promise<ComponentType<P>>, early = true) {
  let ready: ComponentType<P> | undefined;
  let loading: Promise<ComponentType<P>> | undefined;
  const get = () =>
    (loading ??= load().then(
      (C) => (ready = C),
      (e: unknown) => {
        loading = undefined; // a failed warm-up is tried again when the page opens
        throw e;
      },
    ));
  if (early) ahead.push(get);
  return function Ready(props: P) {
    const [Page, setPage] = useState(() => ready);
    const [failed, setFailed] = useState<{ e: unknown }>();
    useEffect(() => {
      if (Page) return;
      get().then(
        (C) => setPage(() => C),
        (e: unknown) => setFailed({ e }),
      );
    }, [Page]);
    if (failed) throw failed.e; // for the ErrorBoundary, like React.lazy
    return Page ? <Page {...props} /> : <div data-route-loading hidden />;
  };
}

/** Fetches the `early` chunks once the window has nothing better to do. */
export function warmUp() {
  // WebKit (macOS, Linux) has no requestIdleCallback
  const idle = window.requestIdleCallback ?? ((f: () => void) => setTimeout(f, 50));
  idle(() => ahead.forEach((get) => void get().catch(() => {})));
}
