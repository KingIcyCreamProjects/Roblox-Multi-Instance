import { useRef } from "react";

/** Mounts a lazy modal only once opened, so closed modals don't parse chunks on startup, while it
 * stays mounted afterward: its exit animation plays and Radix hands focus back on close. */
export function useSeen(open: boolean) {
  const seen = useRef(false);
  if (open) seen.current = true;
  return seen.current;
}
