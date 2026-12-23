import { create } from "zustand";
import { useSettings } from "./useSettings";

/** How much of the Christmas look is gone on `now`, 0 to 1. With `ui.christmas` on "auto" it is whole
 * from December 1 to January 24, melts by an eighth a day from then on, and is over on February 1. */
export function melted(mode: string | undefined, now = new Date()) {
  if (mode === "always") return 0;
  const month = now.getMonth();
  if (mode === "never" || (month !== 11 && month !== 0)) return 1;
  return month === 0 ? Math.max(0, now.getDate() - 24) / 8 : 0;
}

/** `gliding`: the look is on its way in or out (`glide`). */
export const useSeason = create(() => ({ day: new Date().toDateString(), gliding: false }));
// for an app that stays open past midnight
setInterval(() => useSeason.setState({ day: new Date().toDateString() }), 60_000);

export function useMelt() {
  const { data: mode } = useSettings((s) => s.ui.christmas);
  useSeason((s) => s.day);
  return melted(mode);
}

/** Same rule as index.css: the setting first, then the OS. */
export const still = () => {
  const mode = document.documentElement.dataset.reducedMotion;
  return (
    mode === "on" || (mode !== "off" && matchMedia("(prefers-reduced-motion: reduce)").matches)
  );
};

let end: number | undefined;
/** Call it as `data-christmas` comes or goes: the change then fades over in a second (christmas.css). */
export function glide() {
  if (still()) return;
  const root = document.documentElement;
  root.dataset.glide = "";
  useSeason.setState({ gliding: true });
  clearTimeout(end);
  end = window.setTimeout(() => {
    delete root.dataset.glide;
    useSeason.setState({ gliding: false });
  }, 1000);
}
