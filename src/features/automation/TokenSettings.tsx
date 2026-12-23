import "@/lib/i18n/automation";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import { Check, Copy } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/Button";
import { useSettings } from "@/app/useSettings";
import { Confirm, lineCls, Row } from "@/features/settings/controls";
import { call } from "@/lib/ipc";
import { t } from "@/lib/i18n";
import { reportError } from "@/lib/report";
import { curlCmd, maskToken, wsUrl } from "./lib";

/** Rust copies the token (`template`: `{token}` filled in) as a secret: kept out of clipboard
 *  history, cleared after 30 s and on lock. "done" only once it resolves; errors go to the banner. */
function useCopy(template: string | null) {
  const [done, setDone] = useState(0);
  // Keyed on the copy time: a repeat click restarts the 1.5 s, unmount clears it.
  useEffect(() => {
    if (!done) return;
    const id = setTimeout(() => setDone(0), 1500);
    return () => clearTimeout(id);
  }, [done]);
  const copy = () =>
    call("automation_token_copy", { template }).then(() => setDone(Date.now()), reportError);
  return [done > 0, copy] as const;
}

/** Copies the token, or `template` with `{token}` filled in by Rust. */
export function CopyButton({
  label,
  template = null,
  sm,
  ghost,
}: {
  label: string;
  template?: string | null;
  sm?: boolean;
  ghost?: boolean;
}) {
  const [done, copy] = useCopy(template);
  return (
    <Button
      sm={sm}
      variant={ghost ? "ghost" : undefined}
      aria-label={t("auto.copyNamed", { what: label })}
      onClick={() => void copy()}
    >
      {done ? <Check size={14} strokeWidth={1.75} /> : <Copy size={14} strokeWidth={1.75} />}
      {/* both labels share one cell: the button keeps its width while it says "Copied" */}
      <span className="grid *:col-start-1 *:row-start-1">
        <span className={done ? "invisible" : undefined}>{t("auto.copy")}</span>
        <span className={done ? undefined : "invisible"}>{t("auto.copied")}</span>
      </span>
    </Button>
  );
}

function CopyBlock({ label, shown, template }: { label: string; shown: string; template: string }) {
  return (
    <div className={clsx("flex flex-col gap-1.5 py-3.5", lineCls)}>
      <span className="text-14 font-medium text-text-1">{label}</span>
      <div className="flex items-start gap-2">
        <code className="flex-1 rounded-control bg-surface-2 px-3 py-2 font-mono text-12 break-all text-text-2 select-text">
          {shown}
        </code>
        <CopyButton label={label} template={template} />
      </div>
    </div>
  );
}

/** Settings → Automation token rows. Masked on screen (last 4 visible); copies carry the real value. */
export function TokenRows() {
  const qc = useQueryClient();
  // While Automation is off the backend only has a throwaway token: the saved one loads on enable.
  const on = !!useSettings().data?.automation.enabled;
  const { data: tok = "" } = useQuery({
    queryKey: ["autoToken"],
    queryFn: () => call("automation_token"),
    enabled: on,
  });
  const { data: st } = useQuery({
    queryKey: ["autoStatus"],
    queryFn: () => call("automation_status"),
  });
  const [confirm, setConfirm] = useState(false);
  const [busy, setBusy] = useState(false);

  // A failed regenerate keeps the confirm open and shows the error. One at a time: each one
  // disconnects every client.
  const regenerate = () => {
    setBusy(true);
    return call("automation_token_regenerate")
      .then((next) => {
        qc.setQueryData(["autoToken"], next);
        setConfirm(false);
      }, reportError)
      .finally(() => setBusy(false));
  };

  if (!on) return null;
  return (
    <>
      <div className={lineCls}>
        <Row id="token" label={t("settings.token")} desc={t("settings.tokenNote")}>
          <code className="inline-flex h-[var(--control-h)] items-center rounded-control bg-surface-2 px-3 font-mono text-13 text-text-1">
            {maskToken(tok)}
          </code>
          <CopyButton label={t("settings.token")} />
          <Button id="token-new" disabled={confirm} onClick={() => setConfirm(true)}>
            {t("set.regenerate")}
          </Button>
        </Row>
        {confirm && (
          <div className="pb-3.5">
            <Confirm
              ask={t("set.regenConfirm")}
              yes={t("set.regenYes")}
              busy={busy}
              back="token-new"
              onYes={() => void regenerate()}
              onNo={() => setConfirm(false)}
            />
          </div>
        )}
      </div>
      {st && (
        <>
          <CopyBlock
            label={t("set.curl")}
            shown={curlCmd(st.apiPort, maskToken(tok))}
            template={curlCmd(st.apiPort, "{token}")}
          />
          <CopyBlock
            label={t("set.wsExample")}
            shown={wsUrl(st.wsPort, maskToken(tok))}
            template={wsUrl(st.wsPort, "{token}")}
          />
        </>
      )}
    </>
  );
}
