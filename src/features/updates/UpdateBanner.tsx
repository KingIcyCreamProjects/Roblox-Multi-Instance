import { useQuery } from "@tanstack/react-query";
import { Download } from "lucide-react";
import { useEffect, useState } from "react";
import { useUi } from "@/app/store";
import { Button } from "@/components/ui/Button";
import { call, errMessage, hasCode } from "@/lib/ipc";
import { t } from "@/lib/i18n";

export function useUpdatePhase() {
  return useQuery({
    queryKey: ["updatePhase"],
    queryFn: () => call("update_phase"),
    // also polled while the screen is up: a change sent before the page listened isn't lost
    refetchInterval: (q) => (q.state.data && q.state.data.phase !== "done" ? 1000 : false),
  });
}

/** In the app: an update a later check found waits for the user's restart. */
export function UpdateBanner() {
  const { data: version } = useQuery({
    queryKey: ["update"],
    queryFn: () => call("update_check", { force: false }),
    meta: { silent: true },
  });
  const { data: phase, refetch: refetchPhase } = useUpdatePhase();
  const [busy, setBusy] = useState(false);
  const [waitingOther, setWaitingOther] = useState(false);
  // If an install rejected with UPDATE_BUSY (another install already running) and that install
  // later settles back to "done" without restarting, clear busy so Restart re-enables.
  useEffect(() => {
    if (waitingOther && phase?.phase === "done") {
      setWaitingOther(false);
      setBusy(false);
    }
  }, [waitingOther, phase]);
  if (!version) return null;
  const restart = () => {
    if (busy) return;
    setBusy(true);
    // the update screen takes over; a failure brings the app (and this bar) back with the reason
    call("update_install").catch((e) => {
      const already = hasCode(e, "UPDATE_BUSY");
      if (already) {
        setWaitingOther(true);
        void refetchPhase();
      } else {
        setBusy(false);
        useUi.getState().setError(errMessage(e));
      }
    });
  };
  return (
    <div
      role="status"
      className="glass-panel mx-7 mb-2 flex animate-fade-in items-center gap-3 rounded-panel px-4 py-2 text-13 text-text-2"
    >
      <Download size={14} strokeWidth={1.75} className="shrink-0 text-accent-text" aria-hidden />
      <p className="min-w-0 flex-1">{t("upd.ready", { v: version })}</p>
      <Button variant="primary" sm disabled={busy} onClick={restart}>
        {t("upd.restart")}
      </Button>
    </div>
  );
}
