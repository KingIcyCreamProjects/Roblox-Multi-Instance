import { useQuery, useQueryClient } from "@tanstack/react-query";
import { MonitorUp } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/Button";
import { call, errMessage, onEvent } from "@/lib/ipc";
import { t } from "@/lib/i18n";

/** The always-on-top bar Rust shows while another computer is connected (window
 *  `remote-indicator`): who, viewing or controlling, and Stop. Closing the window stops the
 *  session too. */
export function RemoteIndicator() {
  const qc = useQueryClient();
  const [visible, setVisible] = useState(() => document.visibilityState !== "hidden");
  const { data } = useQuery({
    queryKey: ["remoteStatus"],
    queryFn: () => call("remote_status"),
    // Only poll as fallback while visible; hidden indicator window stays idle.
    refetchInterval: visible ? 2000 : false,
  });
  const [busy, setBusy] = useState(false);
  // no banner or toasts in this window: a failed Stop says so in the bar, Stop stays to retry
  const [err, setErr] = useState<string | null>(null);
  const s = data?.session;
  const sessionKey = s ? `${s.peer}:${s.control ? 1 : 0}` : "";

  useEffect(() => {
    const onVis = () => {
      const shown = document.visibilityState !== "hidden";
      setVisible(shown);
      if (shown) {
        setErr(null);
        void qc.invalidateQueries({ queryKey: ["remoteStatus"] });
      }
    };
    document.addEventListener("visibilitychange", onVis);
    // React immediately to remote session changes instead of waiting for the 2 s poll.
    const off = onEvent<string[]>("state://changed", (keys) => {
      if (keys.includes("remoteStatus")) void qc.invalidateQueries({ queryKey: ["remoteStatus"] });
    });
    return () => {
      document.removeEventListener("visibilitychange", onVis);
      off();
    };
  }, [qc]);

  // Clear a previous session's Stop error when the session changes or ends.
  useEffect(() => {
    setErr(null);
  }, [sessionKey]);

  const stop = () => {
    setBusy(true);
    setErr(null);
    call("remote_stop")
      .catch((e: unknown) => setErr(errMessage(e)))
      .finally(() => setBusy(false));
  };
  return (
    <div
      data-tauri-drag-region
      className="flex h-screen items-center gap-3 border border-error/40 bg-bg px-4 text-text-1"
    >
      <MonitorUp size={18} strokeWidth={1.75} className="shrink-0 text-error" aria-hidden />
      {err ? (
        <p role="alert" className="min-w-0 flex-1 truncate text-13 text-error" title={err}>
          {err}
        </p>
      ) : (
        <p role="status" data-tauri-drag-region className="min-w-0 flex-1 truncate text-13">
          {s ? t(s.control ? "rs.liveControl" : "rs.liveView", { peer: s.peer }) : t("ri.title")}
        </p>
      )}
      <Button sm variant="danger" disabled={busy} onClick={stop}>
        {t("rs.stop")}
      </Button>
    </div>
  );
}
