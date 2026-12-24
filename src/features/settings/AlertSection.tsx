import "@/lib/i18n/settings";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import { useState, type FormEvent } from "react";
import { useSettings } from "@/app/useSettings";
import { Button } from "@/components/ui/Button";
import { call, errMessage, type AlertStatus } from "@/lib/ipc";
import { t } from "@/lib/i18n";
import { inputCls, Row, SubHeading } from "./controls";

const KEY = ["alert"];

/** Phone alert: a Discord webhook link. Rust keeps it; the page only ever learns its end. */
export function AlertSection() {
  const { data: watching } = useSettings((s) => !!s.watcher.enabled);
  return (
    <section data-path="#watcher/alert.title" aria-labelledby="alert-h" className="pt-3.5">
      <SubHeading>
        <span id="alert-h">{t("alert.title")}</span>
      </SubHeading>
      <p className="text-13 text-pretty text-text-2">{t("alert.d")}</p>
      {watching === false && <p className="mt-1 text-13 text-text-3">{t("alert.watcherOff")}</p>}
      <AlertSetup />
    </section>
  );
}

/** The link itself. In the tour the primary button is Next. */
export function AlertSetup({ tour }: { tour?: boolean }) {
  const qc = useQueryClient();
  const { data: st, error } = useQuery({
    queryKey: KEY,
    queryFn: () => call("alert_status"),
    meta: { silent: true },
  });
  const [link, setLink] = useState("");
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ text: string; err: boolean } | null>(null);

  const run = (work: Promise<AlertStatus | void>, done: string) => {
    setBusy(true);
    setMsg(null);
    void work
      .then(
        (r) => {
          if (r) {
            qc.setQueryData(KEY, r);
            setLink("");
          }
          setMsg({ text: done, err: false });
        },
        (e) => setMsg({ text: errMessage(e), err: true }),
      )
      .finally(() => setBusy(false));
  };
  const save = (e: FormEvent) => {
    e.preventDefault();
    if (!busy && link.trim()) run(call("alert_set", { link }), t("alert.saved"));
  };
  const said = msg ?? (error ? { text: errMessage(error), err: true } : null);

  return (
    <div>
      {st?.hint ? (
        <Row id="alert" label={t("alert.on")} desc={t("alert.ends", { end: st.hint })}>
          <Button disabled={busy} onClick={() => run(call("alert_test"), t("alert.sent"))}>
            {t("alert.test")}
          </Button>
          <Button
            variant="danger"
            disabled={busy}
            onClick={() => run(call("alert_set", { link: null }), t("alert.removed"))}
          >
            {t("alert.remove")}
          </Button>
        </Row>
      ) : (
        st && (
          <>
            <ol className="mt-3 flex flex-col gap-2.5 text-13 text-pretty text-text-1">
              {[t("alert.step1"), t("alert.step2"), t("alert.step3")].map((text, i) => (
                <li key={i} className="flex items-start gap-3">
                  <span
                    aria-hidden
                    className="inline-grid size-5 shrink-0 place-items-center rounded-full bg-surface-3 text-12 font-semibold text-text-2 tabular-nums"
                  >
                    {i + 1}
                  </span>
                  {text}
                </li>
              ))}
            </ol>
            <form onSubmit={save} className="mt-3.5 flex items-center gap-2">
              <input
                type="password"
                autoComplete="off"
                spellCheck={false}
                maxLength={300}
                aria-label={t("alert.link")}
                placeholder="https://discord.com/api/webhooks/…"
                value={link}
                onChange={(e) => setLink(e.target.value)}
                className={clsx(inputCls, "min-w-0 flex-1 text-13")}
              />
              <Button
                type="submit"
                variant={tour ? "secondary" : "primary"}
                disabled={busy || !link.trim()}
              >
                {t("alert.save")}
              </Button>
            </form>
          </>
        )
      )}
      {said && (
        <p
          role={said.err ? "alert" : "status"}
          className={clsx("mt-2 text-13", said.err ? "text-error" : "text-text-2")}
        >
          {said.text}
        </p>
      )}
    </div>
  );
}
