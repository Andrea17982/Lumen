use super::*;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    body::{Bytes, Incoming},
    header,
    server::conn::http1,
    service::service_fn,
    Request, Response, StatusCode,
};
use hyper_util::rt::TokioIo;
use lumen_core::remote::{execute, Operation};
use std::convert::Infallible;
use tokio::{task::JoinSet, time::timeout};

type Reply = Response<Full<Bytes>>;
fn reply(status: StatusCode, mime: &str, data: impl Into<Bytes>) -> Reply {
    Response::builder().status(status)
      .header(header::CONTENT_TYPE,mime)
      .header(header::CACHE_CONTROL,"no-store")
      .header("X-Content-Type-Options","nosniff")
      .header("Referrer-Policy","no-referrer")
      .header("Content-Security-Policy","default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; manifest-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
      .body(Full::new(data.into())).expect("fixed headers")
}
fn json_reply(value: Value) -> Reply {
    reply(StatusCode::OK, "application/json", value.to_string())
}
pub(super) async fn serve(listener: TcpListener, tls: TlsAcceptor, state: Arc<State>) {
    let mut tasks = JoinSet::new();
    let slots = Slots::default();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            _=tick.tick()=>{
                let Some(service)=state.service.upgrade() else{break};
                if !active(&service.core){
                    if audit(&service.core,"desktop","stop","","inactive").is_err() {
                        eprintln!("Could not journal automatic remote shutdown");
                    }
                    break
                }
            },
            joined=tasks.join_next(),if !tasks.is_empty()=>{
                if let Some(Err(e))=joined {eprintln!("Remote connection interrupted (panic: {})",e.is_panic());}
            },
            connection=listener.accept(),if tasks.len()<32=>{
                let Ok((stream,peer))=connection else{
                    eprintln!("Remote listener could not accept a connection");
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue
                };
                let std::net::IpAddr::V4(ip)=peer.ip() else{continue};
                if !local(ip){continue}
                let Some(slot)=slots.take(ip) else{continue};
                let state=state.clone();
                let tls=tls.clone();
                tasks.spawn(async move{
                    let _slot=slot;
                    let Ok(Ok(stream))=timeout(Duration::from_secs(4),tls.accept(stream)).await else{return};
                    let handler=service_fn(move |request|{
                        let state=state.clone();
                        async move{
                            let res=handle(state,ip,request).await.unwrap_or_else(|status|reply(status,"application/json","{}"));
                            Ok::<_,Infallible>(res)
                        }
                    });
                    let _=timeout(Duration::from_secs(45),http1::Builder::new().keep_alive(false).max_buf_size(32768)
                        .serve_connection(TokioIo::new(stream),handler)).await;
                });
            }
        }
    }
}

async fn handle(
    state: Arc<State>,
    ip: Ipv4Addr,
    req: Request<Incoming>,
) -> Result<Reply, StatusCode> {
    use StatusCode as S;
    let service = state.service.upgrade().ok_or(S::SERVICE_UNAVAILABLE)?;
    let core = &service.core;
    let (parts, body) = req.into_parts();
    let path = parts.uri.path();
    if parts
        .headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        != Some(state.authority.as_str())
        || parts.uri.authority().is_some()
        || parts.uri.query().is_some()
        || !active(core)
    {
        return Err(S::FORBIDDEN);
    }
    {
        let mut g = state.grants.lock().await;
        g.expire();
        if (!g.ips.contains_key(&ip) && g.ips.len() >= 256)
            || !g.ips.entry(ip).or_default().allow(180)
        {
            return Err(S::TOO_MANY_REQUESTS);
        }
    }
    if parts.method == hyper::Method::GET {
        return asset(path).ok_or(S::NOT_FOUND);
    }
    if parts.method != hyper::Method::POST
        || !matches!(path, "/pair" | "/api")
        || parts
            .headers
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
            != Some(&format!("https://{}", state.authority))
        || parts
            .headers
            .get(header::CONTENT_TYPE)
            .is_none_or(|v| v != "application/json")
    {
        return Err(S::FORBIDDEN);
    }
    let bytes = timeout(
        Duration::from_secs(5),
        Limited::new(body, 16 * 1024).collect(),
    )
    .await
    .map_err(|_| S::REQUEST_TIMEOUT)?
    .map_err(|_| S::PAYLOAD_TOO_LARGE)?
    .to_bytes();
    let mut g = state.grants.lock().await;
    g.expire();
    if path == "/pair" {
        let token = serde_json::from_slice::<String>(&bytes).map_err(|_| S::BAD_REQUEST)?;
        let invite = g
            .invite
            .as_mut()
            .filter(|i| i.pending.is_none() && digest(token.as_bytes()) == i.hash)
            .ok_or(S::FORBIDDEN)?;
        let key = secret().map_err(|_| S::INTERNAL_SERVER_ERROR)?;
        let code = secret().map_err(|_| S::INTERNAL_SERVER_ERROR)?[..8].to_uppercase();
        invite.pending = Some((digest(key.as_bytes()), code.clone()));
        return Ok(json_reply(json!({"key":key,"code":code})));
    }
    let token = parts
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .filter(|s| s.len() == 64)
        .ok_or(S::UNAUTHORIZED)?;
    let hash = digest(token.as_bytes());
    if g.invite
        .as_ref()
        .and_then(|i| i.pending.as_ref())
        .is_some_and(|(key, _)| key == &hash)
    {
        return Err(S::LOCKED);
    }
    let device = g.devices.get_mut(&hash).ok_or(S::UNAUTHORIZED)?;
    if !device.rate.allow(90) {
        return Err(S::TOO_MANY_REQUESTS);
    }
    let (id, project, account) = (
        device.id.clone(),
        device.project.clone(),
        device.account.clone(),
    );
    let operation = serde_json::from_slice::<Operation>(&bytes).map_err(|_| S::BAD_REQUEST)?;
    let (action, chat) = operation.label();
    let chat = chat.to_owned();
    if !chat.is_empty()
        && (chat.len() != 36 || !chat.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
    {
        return Err(S::BAD_REQUEST);
    }
    if !matches!(action, "list" | "read") {
        let nonce = parts
            .headers
            .get("x-lumen-id")
            .and_then(|v| v.to_str().ok())
            .filter(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .ok_or(S::BAD_REQUEST)?;
        if !device.fresh_write(nonce, Instant::now()) {
            return Err(S::CONFLICT);
        }
    }
    drop(g);
    let _guard = service.gate.read().await;
    if !state.grants.lock().await.devices.contains_key(&hash)
        || service.stopping.load(std::sync::atomic::Ordering::SeqCst)
    {
        return Err(S::UNAUTHORIZED);
    }
    if !matches!(action, "list" | "read") {
        audit(core, &id, action, &chat, "started").map_err(|_| S::INTERNAL_SERVER_ERROR)?;
    }
    let result = execute(core, service.events.clone(), &project, &account, operation).await;
    if (!matches!(action, "list" | "read") || result.is_err())
        && audit(
            core,
            &id,
            action,
            &chat,
            if result.is_ok() { "ok" } else { "refused" },
        )
        .is_err()
    {
        eprintln!("Remote operation finished but could not journal its result");
    }
    if !active(core) || !state.grants.lock().await.devices.contains_key(&hash) {
        return Err(S::UNAUTHORIZED);
    }
    result.map(json_reply).map_err(|_| S::CONFLICT)
}

fn asset(path: &str) -> Option<Reply> {
    let (mime, data) = match path {
        "/" => ("text/html; charset=utf-8", include_str!("pwa/index.html")),
        "/remote.js" => (
            "text/javascript; charset=utf-8",
            include_str!("pwa/remote.js"),
        ),
        "/remote.css" => ("text/css", include_str!("pwa/remote.css")),
        "/manifest.webmanifest" => (
            "application/manifest+json",
            include_str!("pwa/manifest.webmanifest"),
        ),
        "/icon.svg" => ("image/svg+xml", include_str!("pwa/icon.svg")),
        _ => return None,
    };
    Some(reply(StatusCode::OK, mime, data))
}
