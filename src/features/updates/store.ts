import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { create } from "zustand";
import { useUi } from "@/app/store";
import { useSettings, useSetSettings } from "@/app/useSettings";
import { tourSteps } from "@/features/onboarding/steps";
import { call } from "@/lib/ipc";

/** `pick`: version shown in detail; null = the list. */
export const useUpdateLog = create<{ open: boolean; pick: string | null }>(() => ({
  open: false,
  pick: null,
}));
export const openUpdateLog = (pick: string | null = null) =>
  useUpdateLog.setState({ open: true, pick });

// Mutual exclusion with useUi modals: opening UpdateLog closes other modals and vice versa.
useUpdateLog.subscribe((u, prev) => {
  if (!u.open || prev.open) return;
  const ui = useUi.getState();
  if (ui.add.open || ui.importOpen || ui.toolsOpen || ui.paletteOpen) {
    useUi.setState({
      add: { ...ui.add, open: false },
      importOpen: false,
      toolsOpen: false,
      paletteOpen: false,
    });
  }
});
useUi.subscribe((u, prev) => {
  const opened =
    (u.add.open && !prev.add.open) ||
    (u.importOpen && !prev.importOpen) ||
    (u.toolsOpen && !prev.toolsOpen) ||
    (u.paletteOpen && !prev.paletteOpen);
  if (opened && useUpdateLog.getState().open) useUpdateLog.setState({ open: false });
});

/** Once per new version, open its notes. Not on first run (the tour covers that).
 * After an update that added tour steps, wait for that tour to close: no stacked dialogs. */
export function useWhatsNew() {
  const { data: s } = useSettings();
  const { data: info } = useQuery({ queryKey: ["info"], queryFn: () => call("app_info") });
  const { data: caps } = useQuery({
    queryKey: ["caps"],
    queryFn: () => call("platform_capabilities"),
  });
  const blocked = useUi(
    (u) => u.remoteOpen || u.add.open || u.importOpen || u.toolsOpen || u.paletteOpen,
  );
  const { mutate } = useSetSettings();
  const v = info?.version;
  // once per version per mount: a failed save refetches the old `seen` and must not loop
  const done = useRef<string | null>(null);
  useEffect(() => {
    if (!s || !v || s.updates.seen === v || done.current === v) return;
    if (s.onboarding.tourDone && (!caps || tourSteps(s, caps).length)) return; // tour first
    if (blocked || document.querySelector('[role="dialog"]')) return;
    done.current = v;
    mutate({ updates: { seen: v } });
    if (s.onboarding.tourDone) {
      void import("./log").then(({ UPDATES }) => {
        if (UPDATES.some((u) => u.version === v)) openUpdateLog(v);
      });
    }
  }, [s, v, caps, blocked, mutate]);
}
