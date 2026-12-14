// The game-launcher update flow: a screen while RMI checks as it opens and while an update
// installs (no skip; Rust drives it, so a headless start updates too), and a bar in the app
// when a later check finds one.
import { useQuery } from "@tanstack/react-query";
import { Download, LoaderCircle } from "lucide-react";
import { useEffect, useState } from "react";
import { useUi } from "@/app/store";
import { Button } from "@/components/ui/Button";
import { call, errMessage, hasCode, onEvent, UPDATE_PROGRESS, type UpdatePhase } from "@/lib/ipc";
import { t } from "@/lib/i18n";

export function useUpdatePhase() {
  return useQuery({
    queryKey: ["updatePhase"],
    queryFn: () => call("update_phase"),
    // also polled while the screen is up: a change sent before the page listened isn't lost
    refetchInterval: (q) => (q.state.data && q.state.data.phase !== "done" ? 1000 : false),
  });
}

const mb = (n: number) => (n / 1048576).toFixed(1);

/** Full-window screen for `checking` and `installing`. */
export function UpdateGate({ phase }: { phase: Exclude<UpdatePhase, { phase: "done" }> }) {
  const [p, setP] = useState<[number, number | null] | null>(null);
  useEffect(() => onEvent<[number, number | null]>(UPDATE_PROGRESS, setP), []);
  const [got, total] = p ?? [0, null];
  const pct = total ? Math.min(100, Math.round((got * 100) / total)) : null;
  return (
    <main className="grid min-h-full place-items-center p-6">
      <div role="status" className="flex w-full max-w-[20rem] flex-col items-center gap-4">
        {phase.phase === "checking" ? (
          <>
            <LoaderCircle
              size={22}
              strokeWidth={1.75}
              className="text-text-3 motion-safe:animate-spin"
              aria-hidden
            />
            <p className="text-14 text-text-2">{t("upd.checking")}</p>
          </>
        ) : (
          <>
            <p className="text-16 font-semibold text-text-1">
              {t("upd.installing", { v: phase.version })}
            </p>
            <div
              role="progressbar"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={pct ?? undefined}
              aria-label={t("upd.installing", { v: phase.version })}
              className="h-1.5 w-full overflow-hidden rounded-full bg-surface-4"
            >
              <div
                className="h-full rounded-full bg-accent transition-[width] duration-[var(--dur-quick)]"
                style={{ width: `${pct ?? 0}%` }}
              />
            </div>
            <p className="text-13 text-text-3 tnum">
              {got > 0 &&
                (total ? t("upd.progress", { done: mb(got), total: mb(total) }) : `${mb(got)} MB`)}
            </p>
            <p className="text-13 text-text-3">{t("upd.restarts")}</p>
          </>
        )}
      </div>
    </main>
  );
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
      className="glass-panel mx-7 mb-2 flex items-center gap-3 rounded-panel px-4 py-2 text-13 text-text-2"
    >
      <Download size={14} strokeWidth={1.75} className="shrink-0 text-accent" aria-hidden />
      <p className="min-w-0 flex-1">{t("upd.ready", { v: version })}</p>
      <Button variant="primary" sm disabled={busy} onClick={restart}>
        {t("upd.restart")}
      </Button>
    </div>
  );
}
