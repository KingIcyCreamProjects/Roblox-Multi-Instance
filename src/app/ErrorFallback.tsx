import * as Tooltip from "@radix-ui/react-tooltip";
import { QueryClientProvider } from "@tanstack/react-query";
import { LifeBuoy, Lock } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { ReportSheet } from "@/features/report/ReportSheet";
import { openReport } from "@/features/report/store";
import { GateHead } from "@/features/vault/GateHead";
import { call } from "@/lib/ipc";
import { queryClient } from "@/lib/queryClient";
import { logError } from "@/lib/report";
import { t } from "@/lib/i18n";
import { TitleBar } from "./TitleBar";

export function ErrorFallback({ error }: { error: Error }) {
  // frameless transparent window: keep the opaque base, drag region and window controls
  return (
    <QueryClientProvider client={queryClient}>
      <Tooltip.Provider>
        <div className="app-win flex flex-col">
          <TitleBar minimal />
          <div
            role="alert"
            className="flex min-h-0 flex-1 flex-col items-center justify-center gap-6 p-8"
          >
            <GateHead title={t("error.title")}>
              {/* long paths wrap, long text scrolls, and the message can be selected to copy */}
              <p
                data-selectable
                className="max-h-[40vh] max-w-[30rem] overflow-auto text-13 break-words text-text-2"
              >
                {error.message}
              </p>
            </GateHead>
            <div className="flex gap-2">
              <Button variant="primary" onClick={() => window.location.reload()}>
                {t("error.reload")}
              </Button>
              {/* App (Ctrl+L, the title-bar Lock) is gone: never leave the vault open with no way to lock */}
              <Button
                onClick={() =>
                  void call("vault_lock")
                    .catch((e: unknown) => logError(`vault_lock failed: ${String(e)}`))
                    .finally(() => window.location.reload())
                }
              >
                <Lock size={14} strokeWidth={1.75} aria-hidden />
                {t("title.lock")}
              </Button>
              <Button onClick={openReport}>
                <LifeBuoy size={14} strokeWidth={1.75} aria-hidden />
                {t("rep.title")}
              </Button>
            </div>
          </div>
        </div>
        <ReportSheet />
      </Tooltip.Provider>
    </QueryClientProvider>
  );
}
