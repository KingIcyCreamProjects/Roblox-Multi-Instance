//! `net.scope`: who reaches the control server and the local API. This PC alone (default), the
//! owner's own Tailscale devices too, or the whole network.

use super::{http, ws, Ctx, STOP_GRACE};
use serde::Serialize;
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Notify};
use tokio_util::sync::CancellationToken;

/// Tailscale may start after RMI, or the port may free up.
const RETRY: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Pc,
    Tailscale,
    Lan,
}

impl Scope {
    /// Anything else is this PC only.
    pub fn of(s: &Value) -> Self {
        match s.pointer("/net/scope").and_then(Value::as_str) {
            Some("tailscale") => Scope::Tailscale,
            Some("lan") => Scope::Lan,
            _ => Scope::Pc,
        }
    }

    /// The `Host` a request names. A web page can point its own name at this PC (DNS
    /// rebinding), so only names no stranger can own pass, unless the whole network may connect.
    pub fn host_ok(self, host: Option<&str>) -> bool {
        self == Scope::Lan
            || host.is_some_and(|h| {
                super::is_loopback_host(h) || (self == Scope::Tailscale && is_tailnet_host(h))
            })
    }

    /// Where the request comes from. No address (tests, in-process) is this PC.
    pub fn peer_ok(self, peer: Option<IpAddr>) -> bool {
        self == Scope::Lan
            || peer.is_none_or(|p| match p.to_canonical() {
                IpAddr::V4(v4) => {
                    v4.is_loopback() || (self == Scope::Tailscale && crate::remote::bind_ok(v4))
                }
                p => p.is_loopback(),
            })
    }
}

/// A Tailscale address, a `*.ts.net` name, or a bare computer name (MagicDNS).
fn is_tailnet_host(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(&format!("http://{raw}")) else {
        return false;
    };
    let plain = u.username().is_empty()
        && u.password().is_none()
        && u.path() == "/"
        && u.query().is_none()
        && u.fragment().is_none();
    plain
        && match u.host() {
            Some(url::Host::Ipv4(ip)) => crate::remote::bind_ok(ip),
            Some(url::Host::Domain(d)) => {
                let d = d.trim_end_matches('.').to_ascii_lowercase();
                !d.is_empty() && (!d.contains('.') || d.ends_with(".ts.net"))
            }
            _ => false,
        }
}

/// The Tailscale address both servers also listen on right now.
pub type Bound = Arc<Mutex<Option<Ipv4Addr>>>;

fn set(b: &Bound, ip: Option<Ipv4Addr>, changed: &Notify) {
    *b.lock().unwrap_or_else(PoisonError::into_inner) = ip;
    changed.notify_one();
}

/// Tailscale scope: both servers on this PC's Tailscale address as well, until `stop`. Follows
/// Tailscale coming up and its address changing. `ports`: control server, local API.
pub(super) async fn listen(
    ctx: Ctx,
    ports: (u16, u16),
    at: Bound,
    changed: Arc<Notify>,
    mut stop: oneshot::Receiver<()>,
) {
    let mut warned = false;
    loop {
        if let Some(ip) = crate::remote::tailnet_ip().await {
            match serve(&ctx, ip, ports, &at, &changed, &mut stop).await {
                Ok(true) => return,
                Ok(false) => {
                    warned = false;
                    continue; // another address now
                }
                Err(e) if !warned => {
                    warned = true;
                    log::warn!("automation: could not listen on the Tailscale address: {e}");
                }
                Err(_) => {}
            }
        } else if !warned {
            warned = true;
            log::info!("automation: waiting for Tailscale; only this PC can connect until then");
        }
        tokio::select! {
            _ = &mut stop => return,
            _ = tokio::time::sleep(RETRY) => {}
        }
    }
}

/// True: stopped. False: the address changed.
async fn serve(
    ctx: &Ctx,
    ip: Ipv4Addr,
    ports: (u16, u16),
    at: &Bound,
    changed: &Notify,
    stop: &mut oneshot::Receiver<()>,
) -> std::io::Result<bool> {
    let (w, a) = (
        TcpListener::bind((ip, ports.0)).await?,
        TcpListener::bind((ip, ports.1)).await?,
    );
    log::info!("automation servers also on the Tailscale address {ip}");
    let end = CancellationToken::new();
    let run = |l: TcpListener, r: axum::Router| {
        let svc = r.into_make_service_with_connect_info::<SocketAddr>();
        let end = end.clone().cancelled_owned();
        tokio::spawn(async move { axum::serve(l, svc).with_graceful_shutdown(end).await })
    };
    let tasks = [
        run(w, ws::router(ctx.clone())),
        run(a, http::router(ctx.clone())),
    ];
    set(at, Some(ip), changed);
    let stopped = tokio::select! {
        _ = stop => true,
        _ = crate::remote::ip_changed(ip.into()) => false,
    };
    end.cancel();
    for mut t in tasks {
        if tokio::time::timeout(STOP_GRACE / 2, &mut t).await.is_err() {
            t.abort();
        }
    }
    set(at, None, changed);
    Ok(stopped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_names_and_addresses_of_the_owners_devices() {
        use Scope::{Lan, Pc, Tailscale};
        assert_eq!(Scope::of(&crate::settings::defaults()), Pc);
        assert_eq!(Scope::of(&json!({"net": {"scope": "world"}})), Pc);
        for (host, pc, ts) in [
            ("127.0.0.1:7811", true, true),
            ("localhost", true, true),
            ("100.101.2.3:7811", false, true),
            ("my-pc:7811", false, true),
            ("my-pc.tail1234.ts.net", false, true),
            ("MY-PC.Tail1234.TS.NET.:7811", false, true),
            ("192.168.1.5:7811", false, false),
            ("100.200.1.1:7811", false, false),
            ("evil.example:7811", false, false),
            ("evilts.net", false, false),
            ("ts.net.evil.example", false, false),
            ("my-pc@evil.example", false, false),
            ("my-pc/path", false, false),
            ("", false, false),
        ] {
            assert_eq!(Pc.host_ok(Some(host)), pc, "pc {host}");
            assert_eq!(Tailscale.host_ok(Some(host)), ts, "tailscale {host}");
            assert!(Lan.host_ok(Some(host)));
        }
        assert!(!Pc.host_ok(None) && !Tailscale.host_ok(None));
        for (peer, pc, ts) in [
            ("127.0.0.1", true, true),
            ("::1", true, true),
            ("::ffff:127.0.0.1", true, true),
            ("100.101.2.3", false, true),
            ("192.168.1.9", false, false),
            ("8.8.8.8", false, false),
        ] {
            let ip = Some(peer.parse().unwrap());
            assert_eq!(Pc.peer_ok(ip), pc, "pc {peer}");
            assert_eq!(Tailscale.peer_ok(ip), ts, "tailscale {peer}");
            assert!(Lan.peer_ok(ip));
        }
    }

    /// Both servers answer on the second address and are gone after a stop.
    #[tokio::test]
    async fn the_second_address_answers_until_it_is_stopped() {
        let a = super::super::testkit::automation(json!({"enableRead": true}));
        let free = || {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let (ports, at) = ((free(), free()), Bound::default());
        let (tx, mut rx) = oneshot::channel();
        let (ctx, at2, token) = (a.ctx.clone(), at.clone(), a.token());
        let task = tokio::spawn(async move {
            let changed = Notify::new();
            serve(&ctx, Ipv4Addr::LOCALHOST, ports, &at2, &changed, &mut rx).await
        });
        let get = || async {
            let u = format!("http://127.0.0.1:{}/v1/accounts", ports.1);
            let r = reqwest::Client::new().get(u).bearer_auth(&token);
            r.send().await.map(|r| r.status().as_u16()).ok()
        };
        for _ in 0..100 {
            if at.lock().unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(get().await, Some(200));
        tx.send(()).unwrap();
        assert!(task.await.unwrap().unwrap(), "stopped");
        assert_eq!(get().await, None);
        assert_eq!(*at.lock().unwrap(), None);
    }
}
