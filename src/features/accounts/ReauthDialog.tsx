import { ShieldCheck } from "lucide-react";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Button } from "@/components/ui/Button";
import { Sheet } from "@/components/ui/Sheet";
import { PasswordField } from "@/features/vault/PasswordField";
import { useVaultStatus, vaultError } from "@/features/vault/useVault";
import { call } from "@/lib/ipc";
import { t } from "@/lib/i18n";

export function ReauthDialog({
  resolve,
  currentResolve,
  clear,
}: {
  resolve: ((ok: boolean) => void) | null;
  currentResolve: () => ((ok: boolean) => void) | null;
  clear: () => void;
}) {
  const { data: v } = useVaultStatus();
  const [pw, setPw] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const os = v?.mode === "os";
  const { data: caps } = useQuery({
    queryKey: ["caps"],
    queryFn: () => call("platform_capabilities"),
  });
  const osLabel = caps?.os === "windows" ? t("reauth.os") : t("reauth.osOther");

  const finish = (ok: boolean) => {
    // a late result of a request that was closed and reopened must not settle the new one
    if (currentResolve() !== resolve) return;
    resolve?.(ok);
    clear();
    setPw("");
    setErr(null);
    setBusy(false);
  };

  const submit = async () => {
    if (busy || (!os && !pw)) return;
    setBusy(true);
    setErr(null);
    try {
      await call("reauth", { password: os ? null : pw });
      finish(true);
    } catch (e) {
      // closed (or closed and reopened) meanwhile: the old error belongs to no open request
      if (currentResolve() === resolve) setErr(vaultError(e));
    } finally {
      if (currentResolve() === resolve) setBusy(false);
    }
  };

  return (
    <Sheet
      open={!!resolve}
      onOpenChange={(o) => !o && finish(false)}
      title={t("reauth.title")}
      description={t("reauth.body")}
      width={380}
      centered
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        {!os && (
          <PasswordField
            label={t("vault.password")}
            value={pw}
            disabled={busy}
            onChange={(e) => setPw(e.target.value)}
            error={err}
            autoFocus
            autoComplete="current-password"
          />
        )}
        {os && err && (
          <p role="alert" className="text-13 text-error">
            {err}
          </p>
        )}
        <Button type="submit" variant="primary" disabled={busy || (!os && !pw)}>
          {os && <ShieldCheck size={16} strokeWidth={1.75} />}
          {busy ? t("reauth.checking") : os ? osLabel : t("reauth.confirm")}
        </Button>
      </form>
    </Sheet>
  );
}
