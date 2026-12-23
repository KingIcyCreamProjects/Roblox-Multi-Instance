import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { useSettings } from "@/app/useSettings";
import { call } from "@/lib/ipc";
import { presetsOf } from "./model";

const KEY = ["presets"];

/** What the presets do right now. Rust says when its clock did something; `watch` also looks every
 * few seconds, for accounts that come and go. */
export function usePresetsStatus(watch = false) {
  const qc = useQueryClient();
  // a saved preset changes its next start
  const { data: saved } = useSettings((s) => JSON.stringify(presetsOf(s)));
  useEffect(() => void qc.invalidateQueries({ queryKey: KEY }), [qc, saved]);
  return useQuery({
    queryKey: KEY,
    queryFn: () => call("presets_status"),
    refetchInterval: watch ? 4000 : false,
    meta: { silent: true },
  });
}
