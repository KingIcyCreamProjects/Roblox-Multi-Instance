import "@/lib/i18n/report";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { Copy, ExternalLink } from "lucide-react";
import { useEffect, useId, useState } from "react";
import { Button } from "@/components/ui/Button";
import { Sheet } from "@/components/ui/Sheet";
import { openExternal } from "@/lib/events";
import { call, errMessage } from "@/lib/ipc";
import { t } from "@/lib/i18n";
import { issueUrl, reportText } from "./issue";
import { useReport } from "./store";

const areaCls =
  "resize-none rounded-control bg-field px-3 py-2.5 text-13 text-text-1 shadow-[inset_0_0_0_1px_var(--hairline-strong)] placeholder:text-text-3 transition-shadow duration-[var(--dur-quick)] focus-visible:shadow-[var(--focus-ring)]";

function Body() {
  const id = useId();
  const { data, error } = useQuery({
    queryKey: ["problem"],
    queryFn: () => call("problem_report"),
    // made fresh each time, and never swapped under someone who reads or edits it
    staleTime: Infinity,
    gcTime: 0,
    meta: { silent: true },
  });
  const [what, setWhat] = useState("");
  const [text, setText] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (data) setText((old) => old ?? reportText(data));
  }, [data]);
  const failed = err ?? (error ? errMessage(error) : null);
  const { url, cut } = issueUrl(what, text ?? "");
  const head = "text-13 font-semibold text-text-1";
  return (
    <div className="flex h-full flex-col">
      <label htmlFor={`${id}-w`} className={head}>
        {t("rep.what")}
      </label>
      <textarea
        id={`${id}-w`}
        autoFocus
        rows={3}
        value={what}
        placeholder={t("rep.what.ph")}
        onChange={(e) => setWhat(e.target.value)}
        className={clsx(areaCls, "mt-1.5 shrink-0")}
      />
      <label htmlFor={`${id}-t`} className={clsx(head, "mt-5")}>
        {t("rep.with")}
      </label>
      <p id={`${id}-d`} className="mt-0.5 text-13 text-pretty text-text-2">
        {t("rep.with.d")} {data?.locked && t("rep.locked")}
      </p>
      {text === null && !failed ? (
        <div
          role="status"
          aria-label={t("rep.loading")}
          className="mt-2.5 min-h-0 flex-1 animate-pulse rounded-control bg-[var(--skeleton)]"
        />
      ) : (
        <textarea
          id={`${id}-t`}
          aria-describedby={`${id}-d`}
          value={text ?? ""}
          spellCheck={false}
          onChange={(e) => setText(e.target.value)}
          className={clsx(areaCls, "mt-2.5 min-h-0 flex-1 font-mono text-12 leading-relaxed")}
        />
      )}
      <div className="flex shrink-0 items-center gap-2.5 pt-4">
        <p
          role={failed ? "alert" : "status"}
          className={clsx("min-w-0 flex-1 text-13", failed ? "text-error" : "text-text-3")}
        >
          {failed ?? (cut ? t("rep.cut") : null)}
        </p>
        <Button
          onClick={() =>
            void navigator.clipboard.writeText(`${what.trim()}\n\n${text ?? ""}`.trim()).then(
              () => setCopied(true),
              (e: unknown) => setErr(errMessage(e)),
            )
          }
        >
          <Copy size={14} strokeWidth={1.75} aria-hidden />
          {t(copied ? "rep.copied" : "rep.copy")}
        </Button>
        <Button
          variant="primary"
          disabled={text === null}
          onClick={() =>
            void openExternal(url).then(
              () => useReport.setState({ open: false }),
              (e: unknown) => setErr(errMessage(e)),
            )
          }
        >
          <ExternalLink size={14} strokeWidth={1.75} aria-hidden />
          {t("rep.open")}
        </Button>
      </div>
    </div>
  );
}

/** Settings, a crash or the error screen asks for it: the whole text is on screen before anything
 * leaves this computer, and the owner is the one who posts it. */
export function ReportSheet() {
  const open = useReport((r) => r.open);
  return (
    <Sheet
      centered
      width={640}
      height={600}
      open={open}
      onOpenChange={(open) => useReport.setState({ open })}
      title={t("rep.title")}
      description={t("rep.sub")}
    >
      {open && <Body />}
    </Sheet>
  );
}
