import { call } from "@/lib/ipc";

/** Asked once by App, whatever screen comes first: the page is up, so this version starts. The
 * answer is the version it replaced because that one did not. */
export const STARTED = {
  queryKey: ["updateStarted"],
  queryFn: () => call("update_started"),
  staleTime: Infinity,
  meta: { silent: true },
};
