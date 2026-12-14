import { Suspense, lazy, useEffect, useRef } from "react";
import { keyLetter, useUi } from "./store";

const PaletteDialog = lazy(() =>
  import("./PaletteDialog").then((m) => ({ default: m.PaletteDialog })),
);

/** Ctrl/Cmd+K command palette: closed state loads no Dialog bundle, query subscriptions, or command arrays. */
export function Palette() {
  const open = useUi((u) => u.paletteOpen);
  const seen = useRef(false);
  if (open) seen.current = true;
  const setOpen = (o: boolean) => useUi.setState({ paletteOpen: o });

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && keyLetter(e) === "k") {
        e.preventDefault();
        const { paletteOpen } = useUi.getState();
        // never stack on another open dialog (sheet, tools, import)
        if (!paletteOpen && document.querySelector('[role="dialog"]')) return;
        useUi.setState({ paletteOpen: !paletteOpen });
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      useUi.setState({ paletteOpen: false }); // unmounted on lock: stay closed after unlock
    };
  }, []);

  if (!seen.current) return null;
  return (
    <Suspense fallback={null}>
      <PaletteDialog open={open} setOpen={setOpen} />
    </Suspense>
  );
}
