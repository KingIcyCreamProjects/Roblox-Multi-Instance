import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { LockOpen } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { shareAccountsList } from "@/features/accounts/useAccounts";
import { call, hasCode, type VaultStatus } from "@/lib/ipc";
import { t } from "@/lib/i18n";
import { lazyReady } from "@/lib/lazyReady";
import { GateHead } from "./GateHead";
import { PasswordField } from "./PasswordField";
import { vaultError } from "./useVault";

// anchored from the top, not centred (like FirstRun): "Wrong password." or the backup list makes the
// form taller, and a centred one would move the field and the button away from the pointer
const mainCls =
  "grid min-h-full content-start justify-items-center p-6 pt-[clamp(1.5rem,50vh-14rem,15rem)]";

const LockNote = lazyReady(() => import("@/features/presets/LockNote").then((m) => m.LockNote));
const Recovery = lazyReady(() => import("./Recovery").then((m) => m.Recovery));
const StartNew = lazyReady(() => import("./StartNew").then((m) => m.StartNew));

/**
 * `auto`: app-startup only. One passwordless attempt (OS-wrapped or remembered vault);
 * the parent clears it via onAutoDone so lock / vault://locked never re-triggers it.
 */
export function Unlock({
  status,
  auto,
  onAutoDone,
}: {
  status: VaultStatus;
  auto: boolean;
  onAutoDone: () => void;
}) {
  const qc = useQueryClient();
  const os = status.mode === "os";
  const [pw, setPw] = useState("");
  const [remember, setRemember] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [damaged, setDamaged] = useState(false);
  // stays through the next tries: the way out must not come and go
  const [wrongPw, setWrongPw] = useState(false);
  // auto-unlock starts busy: no frame of an enabled form before the effect runs (never on damaged)
  const [pending, setPending] = useState(auto && !status.damaged);
  // After an update macOS asks for the Mac password once, in a window of its own: say what it wants.
  const [asks, setAsks] = useState(false);
  useEffect(() => {
    if (!os || !pending || !navigator.userAgent.includes("Mac")) return;
    const id = setTimeout(() => setAsks(true), 1500);
    return () => {
      clearTimeout(id);
      setAsks(false);
    };
  }, [os, pending]);
  const input = useRef<HTMLInputElement>(null);

  // Password lives only in local state (not the mutation cache) and is cleared on success.
  const run = async (password: string | null, rem: boolean, silent: boolean) => {
    setPending(true);
    setError(null);
    setDamaged(false);
    try {
      await call("vault_unlock", { password, remember: rem });
      setPw("");
      // Flip cached vault status immediately and warm Shell/Home queries in parallel so Shell
      // renders without waiting on a second vault_status -> accounts/recents/favorites waterfall.
      // Rust also emits `state://changed ["vault"]`, so we only invalidate when no cached status
      // existed yet (avoids a duplicate back-to-back `vault_status` IPC round-trip).
      const hadStatus = !!qc.getQueryData<VaultStatus>(["vault"]);
      qc.setQueryData<VaultStatus>(["vault"], (old) =>
        old
          ? {
              ...old,
              unlocked: true,
              damaged: false,
              rememberActive:
                password !== null ? rem && old.mode === "password" : old.rememberActive,
            }
          : old,
      );
      void qc.prefetchQuery({
        queryKey: ["accounts"],
        queryFn: () => call("accounts_list"),
        structuralSharing: shareAccountsList,
      });
      void qc.prefetchQuery({
        queryKey: ["recents"],
        queryFn: () => call("recents_list"),
        meta: { silent: true },
      });
      void qc.prefetchQuery({
        queryKey: ["favorites"],
        queryFn: () => call("favorites_list"),
        meta: { silent: true },
      });
      void qc.prefetchQuery({
        queryKey: ["roblox"],
        queryFn: () => call("roblox_status"),
        staleTime: 30_000,
        meta: { silent: true },
      });
      if (!hadStatus) await qc.invalidateQueries({ queryKey: ["vault"] });
    } catch (e) {
      // VAULT_WAS_LOCKED: a Lock (tray) cancelled this unlock. Lock wins; not an error.
      if (!silent && !hasCode(e, "VAULT_WAS_LOCKED")) {
        setError(vaultError(e));
        // made elsewhere, or its key part is damaged: Windows can't tell, so a backup is offered too
        setDamaged(hasCode(e, "VAULT_OTHER_PC") || hasCode(e, "VAULT_DAMAGED"));
        if (hasCode(e, "WRONG_PASSWORD")) setWrongPw(true);
      }
    } finally {
      setPending(false);
    }
  };

  const ran = useRef(false);
  useEffect(() => {
    if (!auto || status.damaged || ran.current) return;
    ran.current = true;
    onAutoDone();
    // Remembered password vault: failure just means the form. OS vault: show why.
    void run(null, false, !os);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!pending) input.current?.focus();
  }, [pending]);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (pending) return;
    if (!os && !pw) return setError(t("vault.err.empty"));
    void run(os ? null : pw, remember, false);
  };

  if (status.damaged)
    return (
      <main className={mainCls}>
        <div className="flex w-full max-w-[20rem] flex-col gap-4">
          <GateHead title={t("vault.damaged.title")}>
            <p role="alert" className="-mt-1 text-13 text-text-2">
              {t("vault.damaged.body")}
            </p>
          </GateHead>
          <Recovery />
          <StartNew />
        </div>
      </main>
    );

  return (
    <main className={mainCls}>
      <div className="flex w-full max-w-[20rem] flex-col gap-4">
        <form onSubmit={submit} className="flex flex-col gap-3.5" noValidate>
          <GateHead title={os ? t("vault.unlock.osTitle") : t("vault.unlock.title")}>
            <p className="-mt-1.5 mb-1.5 text-13 text-balance text-text-2">
              {t(asks ? "vault.unlock.macAsks" : os ? "vault.unlock.osBody" : "vault.unlock.body")}
            </p>
          </GateHead>

          {os ? (
            error && (
              <p role="alert" className="text-center text-13 text-balance text-error">
                {error}
              </p>
            )
          ) : (
            <>
              <PasswordField
                ref={input}
                label={t("vault.password")}
                autoComplete="current-password"
                value={pw}
                onChange={(e) => {
                  setPw(e.target.value);
                  if (!damaged) setError(null); // a new try: the old "Wrong password." no longer applies
                }}
                error={error}
                disabled={pending}
              />
              <label className="flex cursor-pointer items-center gap-2.5 text-13 text-text-2 hover:text-text-1 has-[:disabled]:cursor-default has-[:disabled]:opacity-40">
                <input
                  type="checkbox"
                  checked={remember}
                  disabled={pending}
                  onChange={(e) => setRemember(e.target.checked)}
                  className="size-4 accent-[var(--accent)]"
                />
                {t("vault.remember")}
              </label>
            </>
          )}

          <Button type="submit" variant="primary" disabled={pending} className="h-9">
            {os && !pending && <LockOpen size={16} strokeWidth={1.75} aria-hidden />}
            {pending ? t("vault.unlocking") : t("vault.unlock")}
          </Button>
          {status.kept > 0 && (
            <p role="status" className="text-center text-12 text-balance text-text-3">
              {t(status.kept === 1 ? "vault.kept1" : "vault.kept", { n: status.kept })}
            </p>
          )}
        </form>
        {!pending && <LockNote />}
        {damaged && (
          <Recovery
            onRestored={() => {
              setError(null);
              setDamaged(false);
            }}
          />
        )}
        {(damaged || wrongPw) && <StartNew forgot={!damaged} />}
      </div>
    </main>
  );
}
