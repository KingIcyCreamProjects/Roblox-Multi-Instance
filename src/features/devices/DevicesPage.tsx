import "@/lib/i18n/devices";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import { Laptop, Monitor, MonitorSmartphone, RotateCw, Server, Smartphone } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/Button";
import { Empty } from "@/components/ui/Empty";
import { Glider } from "@/components/ui/Glider";
import { Sheet } from "@/components/ui/Sheet";
import { openExternal } from "@/lib/events";
import { reportError } from "@/lib/report";
import {
  call,
  errMessage,
  type AccountView,
  type RemoteConnect,
  type RemotePeer,
  type RemotePeers,
} from "@/lib/ipc";
import { t, type MsgKey } from "@/lib/i18n";
import { inputCls, listRowCls } from "@/features/settings/controls";
import { OS_KEY, Step } from "@/features/settings/FriendSetup";
import { useAccounts } from "@/features/accounts/useAccounts";
import { runHere, useElsewhere, useMoving } from "./elsewhere";
import { RemoteSession } from "./RemoteSession";

const DOWNLOAD = "https://tailscale.com/download";

const OS_ICON = { windows: Monitor, macos: Laptop, linux: Server, ios: Smartphone };

function osIcon(os: RemotePeer["os"]) {
  const Icon = os === "android" ? Smartphone : os === "other" ? Monitor : OS_ICON[os];
  return <Icon size={18} strokeWidth={1.75} aria-hidden />;
}

/** Phones and Linux can't host a session (Linux can only view). */
const cantHost = (p: RemotePeer) => !p.rmi && ["ios", "android", "linux"].includes(p.os);

function statusKey(p: RemotePeer, checking: boolean | undefined): MsgKey {
  if (!p.online) return "dev.offline";
  if (!p.rmi && cantHost(p)) return "dev.cantHost";
  if (!p.rmi) return checking ? "dev.checking" : "dev.noRmi";
  if (!p.paired) return "dev.unpaired";
  if (p.screen === false) return "dev.pairedSync";
  return p.busy ? "dev.inUse" : "dev.paired";
}

/** Tailscale missing or signed out: the friend setup's steps, without Funnel. */
function TailscaleGate({ st, os }: { st: RemotePeers; os: string | undefined }) {
  return (
    <div>
      <p className="pb-3 text-13 text-text-2">{t("dev.tsIntro")}</p>
      <ol className="-mx-3">
        <Step
          n={1}
          state={st.installed ? "done" : "current"}
          title={t("fs.step1")}
          desc={t("fs.step1.d")}
        >
          {!st.installed && (
            <Button
              className="mt-2.5"
              sm
              variant="primary"
              onClick={() => void openExternal(DOWNLOAD).catch(reportError)}
            >
              {t("fs.download")}
            </Button>
          )}
        </Step>
        <Step
          n={2}
          state={st.installed ? "current" : "upcoming"}
          title={t("fs.step2")}
          desc={t(OS_KEY[os === "macos" || os === "linux" ? os : "windows"])}
        />
      </ol>
    </div>
  );
}

function PairSheet({
  peer,
  onClose,
  onConnect,
}: {
  peer: RemotePeer | null;
  onClose: () => void;
  onConnect: (p: RemotePeer) => void;
}) {
  const qc = useQueryClient();
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  /** Name the other computer answered with once paired. */
  const [paired, setPaired] = useState<string | null>(null);
  // the sheet fades out after `peer` is cleared: it keeps showing the computer it was opened for
  const last = useRef(peer);
  if (peer) last.current = peer;
  const shown = peer ?? last.current;
  // not while the code is on its way: its answer would land on the next sheet
  const close = () => {
    if (busy) return;
    setCode("");
    setErr(null);
    onClose();
  };
  // "Paired" clears when the next sheet opens, not on close: the title must not flip mid-fade
  useLayoutEffect(() => {
    if (peer) setPaired(null);
  }, [peer]);
  // only the letters and digits count (shown as "ABCD 2345"): each wrong try burns one of the
  // host's five, so a short code is never sent
  const clean = code.replace(/[^A-Za-z0-9]/g, "").toUpperCase();
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!peer || busy || clean.length < 8) return;
    setBusy(true);
    setErr(null);
    call("remote_pair", { ip: peer.ip, code: clean })
      .then(
        (name) => {
          void qc.invalidateQueries({ queryKey: ["remotePeers"] });
          setPaired(name);
        },
        (e: unknown) => setErr(errMessage(e)),
      )
      .finally(() => setBusy(false));
  };
  const name = paired ?? shown?.rmi ?? shown?.name ?? "";
  return (
    <Sheet
      centered
      width={420}
      open={!!peer}
      onOpenChange={(o) => !o && close()}
      title={t(paired ? "dev.pairedTitle" : "dev.pairTitle", { name })}
      description={t(paired ? "dev.pairedDesc" : "dev.pairDesc")}
    >
      {paired && shown ? (
        <div className="flex justify-end gap-2 pt-1">
          <Button autoFocus={shown.screen === false} onClick={close}>
            {t("dev.done")}
          </Button>
          {/* a computer that listens only for account sync has no screen to connect to */}
          {shown.screen !== false && (
            <Button
              autoFocus
              variant="primary"
              onClick={() => {
                close();
                onConnect(shown);
              }}
            >
              {t("dev.connect")}
            </Button>
          )}
        </div>
      ) : (
        <form onSubmit={submit} className="flex flex-col gap-3 pt-1">
          <input
            autoFocus
            value={code}
            onChange={(e) => setCode(e.target.value)}
            aria-label={t("dev.code")}
            aria-describedby={err ? "pair-err" : undefined}
            placeholder={t("dev.codePlaceholder")}
            maxLength={12}
            autoComplete="off"
            spellCheck={false}
            className={clsx(inputCls, "font-mono text-16 tracking-[0.2em] uppercase")}
          />
          {err && (
            <p id="pair-err" role="alert" className="text-13 text-error">
              {err}
            </p>
          )}
          <div className="flex justify-end gap-2 pt-1">
            <Button type="button" disabled={busy} onClick={close}>
              {t("set.cancel")}
            </Button>
            <Button type="submit" variant="primary" disabled={busy || clean.length < 8}>
              {busy ? t("dev.pairing") : t("dev.pair")}
            </Button>
          </div>
        </form>
      )}
    </Sheet>
  );
}

/** Other computers on the user's tailnet; pair with and control the ones running RMI. */
export function DevicesPage() {
  const qc = useQueryClient();
  const [conn, setConn] = useState<{ c: RemoteConnect; name: string; ip: string } | null>(null);
  const { data, isError, error, refetch } = useQuery({
    queryKey: ["remotePeers"],
    // The full answer waits up to 1.5 s for computers without RMI: a first visit lists them at once
    queryFn: async () => {
      if (!qc.getQueryData(["remotePeers"]))
        qc.setQueryData(["remotePeers"], await call("remote_peers", { quick: true }));
      return call("remote_peers", {});
    },
    // Pause 10 s Tailscale/DPAPI peer polling while hidden behind an active remote session.
    refetchInterval: conn ? false : 10_000,
    meta: { silent: true },
  });
  const { data: caps } = useQuery({
    queryKey: ["caps"],
    queryFn: () => call("platform_capabilities"),
  });
  const [pairing, setPairing] = useState<RemotePeer | null>(null);
  /** ip being connected (one at a time: a double click must not open two sessions) */
  const [connecting, setConnecting] = useState<string | null>(null);
  /** ip whose Remove waits for a yes */
  const [asking, setAsking] = useState<string | null>(null);
  /** ip whose remote_forget is on its way (its confirm row stays, disabled) */
  const [removing, setRemoving] = useState<string | null>(null);
  /** ip whose row gets focus back after its confirm row goes (Remove, or Pair once removed) */
  const [refocus, setRefocus] = useState<string | null>(null);
  useEffect(() => {
    if (!refocus) return;
    // a row left without a button (offline, removed): Refresh, never the page body
    (
      document.querySelector<HTMLElement>(`[data-row-act="${refocus}"]`) ??
      document.querySelector<HTMLElement>("[data-dev-refresh]")
    )?.focus();
    setRefocus(null);
  }, [refocus]);
  /** a Refresh the user asked for (the 10 s polls leave the button alone) */
  const [refreshing, setRefreshing] = useState(false);
  const [msg, setMsg] = useState<string | null>(null);
  const fail = (e: unknown) => setMsg(errMessage(e));
  // a pairing gone also changes where accounts run and where they can be sent
  const done = () => {
    for (const k of ["remotePeers", "elsewhere", "targets"])
      void qc.invalidateQueries({ queryKey: [k] });
  };
  const label = (p: RemotePeer) => p.rmi ?? p.name;
  const where = useElsewhere();
  const { data: list } = useAccounts();
  const moving = useMoving((m) => m.ids);
  const movingSet = useMemo(() => new Set(moving), [moving]);
  /** This computer's accounts that run on each peer IP right now (computed once per render). */
  const byIp = useMemo(() => {
    const m = new Map<string, AccountView[]>();
    if (!list) return m;
    for (const a of list.accounts) {
      if (a.userId === null) continue;
      const ip = where.get(a.userId)?.ip;
      if (!ip) continue;
      const arr = m.get(ip);
      if (arr) arr.push(a);
      else m.set(ip, [a]);
    }
    return m;
  }, [list, where]);

  const connect = (p: RemotePeer) => {
    if (connecting || conn) return;
    setMsg(null);
    setConnecting(p.ip);
    void call("remote_connect", { ip: p.ip })
      .then((c) => setConn({ c, name: label(p), ip: p.ip }), fail)
      .finally(() => setConnecting(null));
  };
  // the other computer no longer knows this one: drop the dead token so Pair comes back
  const ended = (why?: string) => {
    const was = conn;
    setConn(null);
    done(); // its "In use" is stale now
    if (!was || (why !== "auth" && why !== "removed")) return;
    void call("remote_forget", { ip: was.ip }).then(done, fail);
    setMsg(t("dev.removedThere", { name: was.name }));
  };

  const ready = data?.installed && data.running;
  // computers that can never be controlled go last
  const peers = useMemo(
    () =>
      data?.peers
        .map((p, i) => ({ p, i }))
        .sort((a, b) => Number(cantHost(a.p)) - Number(cantHost(b.p)) || a.i - b.i)
        .map((x) => x.p),
    [data?.peers],
  );
  return (
    // the same column as Settings: rem, so it grows with the UI scale
    <div className="mx-auto w-full max-w-[48.75rem] px-10 pt-9 pb-16">
      <div className="flex items-start gap-4">
        <div className="min-w-0 flex-1">
          <h2 className="text-20 font-semibold text-text-1">{t("dev.title")}</h2>
          <p className="mt-0.5 mb-2.5 text-13 text-text-2">{t("dev.desc")}</p>
        </div>
        {ready && (
          <Button
            sm
            variant="ghost"
            data-dev-refresh
            // its text ends where the rows' buttons end
            className="-mr-3"
            disabled={refreshing}
            onClick={() => {
              setRefreshing(true);
              void refetch().finally(() => setRefreshing(false));
            }}
          >
            <RotateCw size={14} strokeWidth={1.75} aria-hidden />
            {t("dev.refresh")}
          </Button>
        )}
      </div>

      {isError && (
        <div role="alert" className="flex items-center gap-3 py-4 text-13 text-error">
          <p>{errMessage(error)}</p>
          <Button sm onClick={() => void refetch()}>
            {t("error.retry")}
          </Button>
        </div>
      )}
      {!data && !isError && (
        // skeleton rows shaped like the device rows (DESIGN: loading)
        <div role="status" aria-label={t("dev.loading")} className="-mx-3 flex flex-col gap-1">
          {[0, 1, 2].map((i) => (
            <div
              key={i}
              aria-hidden
              className="h-14 animate-pulse rounded-control bg-[var(--skeleton)]"
            />
          ))}
        </div>
      )}
      {data && !ready && <TailscaleGate st={data} os={caps?.os} />}
      {ready && data.peers.length === 0 && (
        <Empty
          under
          icon={<MonitorSmartphone size={30} strokeWidth={1.5} aria-hidden />}
          title={t("dev.empty")}
          body={t("dev.empty.d")}
        />
      )}
      {ready && peers && peers.length > 0 && (
        <ul className="-mx-3" aria-label={t("dev.title")}>
          <Glider hoverOnly />
          {peers.map((p) => {
            const onPeer = byIp.get(p.ip);
            const onPeerCount = onPeer?.length ?? 0;
            const peerMoving = onPeer ? onPeer.some((a) => movingSet.has(a.id)) : false;
            return (
              <li key={p.ip} data-hov className={clsx("flex items-center gap-3.5", listRowCls)}>
                <span className="relative inline-grid size-9 shrink-0 place-items-center rounded-control bg-surface-3 text-text-2">
                  {osIcon(p.os)}
                  <i
                    aria-hidden
                    className={clsx(
                      "absolute -right-0.5 -bottom-0.5 size-2.5 rounded-full ring-2 ring-[var(--bg)]",
                      p.online ? "bg-online" : "bg-text-3",
                    )}
                  />
                </span>
                {asking === p.ip ? (
                  <div className="flex min-w-0 flex-1 flex-wrap items-center justify-end gap-2">
                    <span data-pii role="status" className="mr-auto min-w-0 text-13 text-text-2">
                      {t("dev.removeAsk", { name: label(p) })}
                    </span>
                    <Button
                      sm
                      variant="danger"
                      disabled={removing === p.ip}
                      onClick={() => {
                        setRemoving(p.ip);
                        // the row waits for the refetch, so focus lands on its Pair button
                        void call("remote_forget", { ip: p.ip })
                          .then(() => {
                            for (const k of ["elsewhere", "targets"])
                              void qc.invalidateQueries({ queryKey: [k] });
                            return qc.invalidateQueries({ queryKey: ["remotePeers"] });
                          }, fail)
                          .finally(() => {
                            setRemoving(null);
                            setAsking(null);
                            setRefocus(p.ip);
                          });
                      }}
                    >
                      {t("dev.remove")}
                    </Button>
                    <Button
                      autoFocus
                      sm
                      variant="ghost"
                      disabled={removing === p.ip}
                      onClick={() => {
                        setAsking(null);
                        setRefocus(p.ip);
                      }}
                    >
                      {t("set.cancel")}
                    </Button>
                  </div>
                ) : (
                  <>
                    <div className="min-w-0 flex-1">
                      <p data-pii className="truncate text-14 font-medium text-text-1">
                        {label(p)}
                      </p>
                      <p id={`peer-${p.ip}`} className="text-13 text-text-3 tabular-nums">
                        {t(statusKey(p, data.checking))}
                        {onPeerCount > 0 && (
                          <>
                            {" · "}
                            {onPeerCount === 1
                              ? t("elsewhere.countOne")
                              : t("elsewhere.count", { n: onPeerCount })}
                          </>
                        )}
                      </p>
                    </div>
                    <div className="flex shrink-0 items-center gap-2">
                      {p.paired && (
                        <Button
                          sm
                          variant="ghost"
                          aria-label={t("dev.removeNamed", { name: label(p) })}
                          data-row-act={p.ip}
                          onClick={() => {
                            setMsg(null); // the last failure is not about this try
                            setAsking(p.ip);
                          }}
                        >
                          {t("dev.remove")}
                        </Button>
                      )}
                      {/* also from the computer without the token: the ask rides its report */}
                      {onPeer && onPeerCount > 0 && (
                        <Button
                          sm
                          aria-describedby={`peer-${p.ip}`}
                          // offline: it can't let go of them (the status line says Offline)
                          disabled={!p.online || peerMoving}
                          onClick={() => void runHere(onPeer)}
                        >
                          {peerMoving ? t("elsewhere.moving") : t("elsewhere.runAllHere")}
                        </Button>
                      )}
                      {p.paired
                        ? p.screen !== false && (
                            <Button
                              sm
                              variant="primary"
                              aria-label={t("dev.connectNamed", { name: label(p) })}
                              data-connect={p.ip}
                              disabled={!p.rmi || !!connecting || !!conn}
                              onClick={() => connect(p)}
                            >
                              {connecting === p.ip ? t("dev.connecting") : t("dev.connect")}
                            </Button>
                          )
                        : p.rmi && (
                            <Button
                              sm
                              aria-label={t("dev.pairTitle", { name: label(p) })}
                              data-row-act={p.ip}
                              onClick={() => {
                                setMsg(null); // an old "Pair again" must not outlive the new pairing
                                setPairing(p);
                              }}
                            >
                              {t("dev.pair")}
                            </Button>
                          )}
                    </div>
                  </>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {msg && (
        <p role="alert" className="mt-2 text-13 text-error">
          {msg}
        </p>
      )}
      {ready && data.peers.length > 0 && (
        <p className="mt-5 text-13 text-text-3">{t("dev.hint")}</p>
      )}
      <PairSheet peer={pairing} onClose={() => setPairing(null)} onConnect={connect} />
      {conn && (
        <RemoteSession
          conn={conn.c}
          onClose={ended}
          returnFocus={() => document.querySelector(`[data-connect="${conn.ip}"]`)}
        />
      )}
    </div>
  );
}
