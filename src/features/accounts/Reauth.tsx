import { useEffect, useRef } from "react";
import { create } from "zustand";
import { lazyReady } from "@/lib/lazyReady";

const ReauthDialog = lazyReady(() => import("./ReauthDialog").then((m) => m.ReauthDialog));

const useReauth = create<{ resolve: ((ok: boolean) => void) | null }>(() => ({ resolve: null }));

let pending: Promise<boolean> | null = null;

/** Opens the re-auth sheet; resolves true once the vault accepted fresh credentials.
 * A request while the sheet is open shares its answer (it doesn't cancel the first). */
export const requestReauth = () => {
  pending ??= new Promise<boolean>((resolve) =>
    useReauth.setState({
      resolve: (ok) => {
        pending = null;
        resolve(ok);
      },
    }),
  );
  return pending;
};

export function ReauthSheet() {
  const resolve = useReauth((s) => s.resolve);
  const seen = useRef(false);
  if (resolve) seen.current = true;
  // Unmounted (lock, route change) with a request open: settle it as cancelled.
  useEffect(
    () => () => {
      useReauth.getState().resolve?.(false);
      useReauth.setState({ resolve: null });
    },
    [],
  );
  if (!seen.current) return null;
  return (
    <ReauthDialog
      resolve={resolve}
      currentResolve={() => useReauth.getState().resolve}
      clear={() => useReauth.setState({ resolve: null })}
    />
  );
}
