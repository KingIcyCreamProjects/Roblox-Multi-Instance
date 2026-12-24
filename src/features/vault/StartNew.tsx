import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Button } from "@/components/ui/Button";
import { call } from "@/lib/ipc";
import { t } from "@/lib/i18n";
import { vaultError } from "./useVault";

/**
 * The way out of a vault nobody can open: Rust puts it with the backups, and the first-run screen
 * comes up. `forgot`: it is fine, only its password is gone.
 */
export function StartNew({ forgot }: { forgot?: boolean }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState(false);
  const [pending, setPending] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const start = async () => {
    setPending(true);
    setErr(null);
    try {
      await call("vault_start_new");
      await qc.invalidateQueries({ queryKey: ["vault"] });
    } catch (e) {
      setErr(vaultError(e));
    } finally {
      setPending(false);
    }
  };

  if (!open)
    return (
      <Button variant="ghost" className="self-center" onClick={() => setOpen(true)}>
        {t(forgot ? "vault.new.forgot" : "vault.new.open")}
      </Button>
    );
  return (
    <section
      aria-label={t("vault.new.open")}
      className="flex flex-col gap-3 rounded-control bg-surface-2 p-4"
    >
      <h2 className="text-14 font-semibold text-text-1">{t("vault.new.open")}</h2>
      <p className="text-13 text-text-2">
        {forgot && <>{t("vault.new.lost")} </>}
        {t("vault.new.body")}
      </p>
      {err && (
        <p role="alert" className="text-13 text-error">
          {err}
        </p>
      )}
      <div className="flex gap-2">
        <Button disabled={pending} onClick={() => void start()}>
          {pending ? t("vs.working") : t("vault.new.go")}
        </Button>
        <Button
          variant="ghost"
          autoFocus
          className="scroll-mb-10"
          disabled={pending}
          onClick={() => setOpen(false)}
        >
          {t("vault.new.cancel")}
        </Button>
      </div>
    </section>
  );
}
