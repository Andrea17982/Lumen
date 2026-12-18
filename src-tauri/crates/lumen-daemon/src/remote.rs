//! Local IPC owns the listener. Restart, loss of Pro or Stop destroys all grants.
mod http;
use super::Service;
use lumen_core::remote::{active, audit, validate};
use lumen_ipc::digest;
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::Ipv4Addr,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, sync::Mutex, task::JoinHandle};
use tokio_rustls::{
    rustls::{
        pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer},
        ServerConfig,
    },
    TlsAcceptor,
};

#[derive(Default)]
pub(super) struct Manager(Mutex<Option<Running>>);
struct Running {
    task: JoinHandle<()>,
    state: Arc<State>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
    }
}
struct State {
    service: Weak<Service>,
    authority: String,
    grants: Mutex<Grants>,
}
struct Device {
    id: String,
    project: String,
    account: String,
    expires: Instant,
    rate: Rate,
    /// Write ids seen recently, so a retried write runs once; older ones are forgotten.
    writes: HashMap<String, Instant>,
}
/// A write id is remembered this long: far beyond any retry, and at 90 requests a minute the
/// set stays well under its cap, so a long-lived grant never fills it.
const WRITE_WINDOW: Duration = Duration::from_secs(600);
impl Device {
    fn fresh_write(&mut self, nonce: &str, now: Instant) -> bool {
        self.writes
            .retain(|_, at| now.saturating_duration_since(*at) < WRITE_WINDOW);
        if self.writes.len() >= 4096 || self.writes.contains_key(nonce) {
            return false;
        }
        self.writes.insert(nonce.to_owned(), now);
        true
    }
}
/// Open connections per address: one device on the network cannot hold every slot.
const PER_IP: usize = 8;
#[derive(Clone, Default)]
struct Slots(Arc<std::sync::Mutex<HashMap<Ipv4Addr, usize>>>);
struct Slot(Slots, Ipv4Addr);
impl Slots {
    fn take(&self, ip: Ipv4Addr) -> Option<Slot> {
        let mut open = self.0.lock().ok()?;
        let count = open.entry(ip).or_default();
        if *count >= PER_IP {
            return None;
        }
        *count += 1;
        Some(Slot(self.clone(), ip))
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut open) = (self.0).0.lock() {
            if let Some(count) = open.get_mut(&self.1) {
                *count -= 1;
                if *count == 0 {
                    open.remove(&self.1);
                }
            }
        }
    }
}
struct Invitation {
    hash: String,
    project: String,
    account: String,
    until: Instant,
    pending: Option<(String, String)>,
}
#[derive(Default)]
struct Grants {
    invite: Option<Invitation>,
    devices: HashMap<String, Device>,
    ips: HashMap<Ipv4Addr, Rate>,
}
impl Grants {
    fn expire(&mut self) {
        let now = Instant::now();
        if self.invite.as_ref().is_some_and(|i| i.until <= now) {
            self.invite = None
        }
        self.devices.retain(|_, d| d.expires > now);
        self.ips
            .retain(|_, r| r.start.elapsed() < Duration::from_secs(60));
    }
}
struct Rate {
    start: Instant,
    count: u32,
}
impl Default for Rate {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            count: 0,
        }
    }
}
impl Rate {
    fn allow(&mut self, limit: u32) -> bool {
        if self.start.elapsed() >= Duration::from_secs(60) {
            *self = Self::default()
        }
        self.count = self.count.saturating_add(1);
        self.count <= limit
    }
}
fn secret() -> Result<String, String> {
    let mut bytes = [0; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Random source unavailable")?;
    Ok(digest(&bytes))
}
fn local(ip: Ipv4Addr) -> bool {
    ip.is_private()
        || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
        || (cfg!(debug_assertions) && ip.is_loopback())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    ip: Ipv4Addr,
    host: String,
    port: u16,
    cert: String,
    key: String,
}
impl Config {
    fn authority(&self) -> Result<String, String> {
        let name = &self.host;
        if !local(self.ip)
            || self.port < 1024
            || name.len() > 253
            || name.split('.').any(|s| {
                s.is_empty()
                    || s.len() > 63
                    || s.starts_with('-')
                    || s.ends_with('-')
                    || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
            || name.parse::<Ipv4Addr>().is_ok_and(|ip| ip != self.ip)
        {
            return Err("Invalid private address, hostname or port".into());
        }
        Ok(format!("{}:{}", name.to_ascii_lowercase(), self.port))
    }
    fn tls(&self) -> Result<TlsAcceptor, String> {
        let certs = CertificateDer::pem_file_iter(&self.cert)
            .map_err(|_| "Cannot read certificate")?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "Invalid certificate")?;
        let key = PrivateKeyDer::from_pem_file(&self.key).map_err(|_| "Invalid private key")?;
        let config = ServerConfig::builder_with_provider(
            tokio_rustls::rustls::crypto::ring::default_provider().into(),
        )
        .with_safe_default_protocol_versions()
        .map_err(|_| "TLS unavailable")?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|_| "Certificate and key do not match")?;
        Ok(TlsAcceptor::from(Arc::new(config)))
    }
}
fn field<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    args[name]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 128)
        .ok_or("Missing field".into())
}
impl Manager {
    pub(super) async fn local(
        &self,
        service: &Arc<Service>,
        command: &str,
        args: Value,
    ) -> Result<Value, String> {
        let core = &service.core;
        let mut guard = self.0.lock().await;
        if !active(core) {
            *guard = None;
            return Err("Pro required".into());
        }
        if guard.as_ref().is_some_and(|r| r.task.is_finished()) {
            *guard = None
        }
        match command {
            "remote_start" => {
                if guard.is_some() {
                    return Err("Already running".into());
                }
                let cfg: Config =
                    serde_json::from_value(args).map_err(|_| "Invalid configuration")?;
                let authority = cfg.authority()?;
                let tls = cfg.tls()?;
                let listener = TcpListener::bind((cfg.ip, cfg.port))
                    .await
                    .map_err(|_| "Cannot bind private address")?;
                audit(core, "desktop", "start", "", "ok")?;
                let state = Arc::new(State {
                    service: Arc::downgrade(service),
                    authority,
                    grants: Mutex::default(),
                });
                let task = tokio::spawn(http::serve(listener, tls, state.clone()));
                *guard = Some(Running { task, state });
                return Ok(json!(true));
            }
            "remote_stop" => {
                if let Some(mut running) = guard.take() {
                    running.task.abort();
                    let _ = (&mut running.task).await;
                }
                audit(core, "desktop", "stop", "", "ok")?;
                return Ok(json!(true));
            }
            "remote_status" if guard.is_none() => return Ok(json!({"running":false})),
            "remote_log" => return lumen_core::remote::log(core),
            _ => {}
        }
        let state = &guard.as_ref().ok_or("Server is off")?.state;
        let mut grants = state.grants.lock().await;
        grants.expire();
        match command {
            "remote_status" => Ok(json!({"running":true,"authority":state.authority,
                "pending":grants.invite.as_ref().and_then(|i|i.pending.as_ref().map(|(_,code)|code)),
                "inviting":grants.invite.as_ref().map(|i|json!({"project":i.project,"account":i.account})),
                "devices":grants.devices.values().map(|d|json!({"id":d.id,"project":d.project,"account":d.account})).collect::<Vec<_>>()})),
            "remote_invite" => {
                let project = field(&args, "project")?.to_owned();
                let account = field(&args, "account")?.to_owned();
                validate(core, &project, &account)?;
                if grants.devices.len() >= 8 {
                    return Err("Device limit reached".into());
                }
                let token = secret()?;
                use base64::Engine;
                let url = format!("https://{}/#{}", state.authority, token);
                let svg = qrcode::QrCode::new(&url)
                    .map_err(|_| "QR unavailable")?
                    .render::<qrcode::render::svg::Color>()
                    .min_dimensions(320, 320)
                    .build();
                let qr = base64::engine::general_purpose::STANDARD.encode(svg);
                audit(core, "desktop", "invite", "", "ok")?;
                grants.invite = Some(Invitation {
                    hash: digest(token.as_bytes()),
                    project,
                    account,
                    until: Instant::now() + Duration::from_secs(60),
                    pending: None,
                });
                Ok(json!({"url":url,"qr":qr}))
            }
            "remote_confirm" => {
                let code = field(&args, "code")?;
                let i = grants.invite.take().ok_or("Expired")?;
                let (hash, expected) = i.pending.ok_or("Not claimed")?;
                if code != expected {
                    return Err("Code mismatch".into());
                }
                validate(core, &i.project, &i.account)?;
                let id = secret()?[..12].to_owned();
                audit(core, &id, "pair", "", "ok")?;
                grants.devices.insert(
                    hash,
                    Device {
                        id: id.clone(),
                        project: i.project,
                        account: i.account,
                        expires: Instant::now() + Duration::from_secs(86400),
                        rate: Rate::default(),
                        writes: Default::default(),
                    },
                );
                Ok(json!({"id":id}))
            }
            "remote_reject" => {
                grants.invite = None;
                audit(core, "desktop", "reject-pair", "", "ok")?;
                Ok(json!(true))
            }
            "remote_revoke" => {
                let id = field(&args, "id")?;
                grants.devices.retain(|_, d| d.id != id);
                audit(core, id, "revoke", "", "ok")?;
                Ok(json!(true))
            }
            _ => Err("Unknown remote control".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn device() -> Device {
        Device {
            id: "d".into(),
            project: String::new(),
            account: String::new(),
            expires: Instant::now() + Duration::from_secs(86400),
            rate: Rate::default(),
            writes: Default::default(),
        }
    }
    #[test]
    fn write_ids_refuse_a_retry_but_never_fill_a_long_grant() {
        let mut d = device();
        let start = Instant::now();
        assert!(d.fresh_write("a", start));
        assert!(!d.fresh_write("a", start + Duration::from_secs(1)));
        // A day of writes at the device rate limit: never refused for space.
        for i in 0..(24 * 60 * 90) {
            let at = start + Duration::from_millis(i as u64 * 667);
            assert!(d.fresh_write(&format!("{i:032x}"), at), "write {i}");
        }
    }
    #[test]
    fn one_address_cannot_hold_every_connection() {
        let slots = Slots::default();
        let a = Ipv4Addr::new(192, 168, 1, 2);
        let held: Vec<_> = (0..PER_IP).map(|_| slots.take(a).unwrap()).collect();
        assert!(slots.take(a).is_none());
        assert!(slots.take(Ipv4Addr::new(192, 168, 1, 3)).is_some());
        drop(held);
        assert!(slots.take(a).is_some());
        assert!(slots.0.lock().unwrap().is_empty());
    }
    #[test]
    fn refuses_wildcard_public_and_injected_hosts() {
        let mut c = Config {
            ip: Ipv4Addr::UNSPECIFIED,
            host: "pc.lan".into(),
            port: 8443,
            cert: String::new(),
            key: String::new(),
        };
        assert!(c.authority().is_err());
        c.ip = Ipv4Addr::new(8, 8, 8, 8);
        assert!(c.authority().is_err());
        c.ip = Ipv4Addr::new(192, 168, 1, 10);
        assert!(c.authority().is_ok());
        c.host = "pc.lan@evil".into();
        assert!(c.authority().is_err());
        assert!(c.tls().is_err());
    }
    #[test]
    fn limits_and_expires_grants() {
        let mut rate = Rate::default();
        assert!(rate.allow(1));
        assert!(!rate.allow(1));
        let mut g = Grants {
            invite: Some(Invitation {
                hash: secret().unwrap(),
                project: String::new(),
                account: String::new(),
                until: Instant::now(),
                pending: None,
            }),
            ..Default::default()
        };
        g.expire();
        assert!(g.invite.is_none());
    }
}
