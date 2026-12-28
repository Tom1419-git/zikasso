//! Bounded HTTPS fetches for external podcast feeds and media.
//! DNS results are validated and pinned independently for every redirect.
use axum::http::StatusCode;
use futures_util::TryStreamExt;
use reqwest::{redirect::Policy, Client, Response, Url};
use std::{net::{IpAddr, Ipv4Addr, SocketAddr}, str::FromStr, time::Duration};
use tokio::io::AsyncWriteExt;

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a,b,c,_] = ip.octets();
    !(a == 0 || a == 10 || a == 127 || a >= 224 ||
      (a == 100 && (64..=127).contains(&b)) ||
      (a == 169 && b == 254) || (a == 172 && (16..=31).contains(&b)) ||
      (a == 192 && b == 168) || (a == 192 && b == 0 && (c == 0 || c == 2)) ||
      (a == 192 && b == 88 && c == 99) ||
      (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100))) ||
      (a == 203 && b == 0 && c == 113))
}
fn check_url(raw: &str) -> Result<Url, StatusCode> {
    if raw.len() > 8192 { return Err(StatusCode::BAD_REQUEST); }
    let url = Url::parse(raw).map_err(|_| StatusCode::BAD_REQUEST)?;
    if url.scheme() != "https" || url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() || url.port_or_known_default() != Some(443) {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(url)
}
async fn resolved_client(url: &Url, timeout: Duration) -> Result<Client, StatusCode> {
    let host = url.host_str().ok_or(StatusCode::BAD_REQUEST)?;
    let addresses: Vec<SocketAddr> = if let Ok(ip) = IpAddr::from_str(host) {
        vec![SocketAddr::new(ip,443)]
    } else {
        tokio::time::timeout(Duration::from_secs(5),tokio::net::lookup_host((host,443))).await
            .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?.map_err(|_| StatusCode::BAD_GATEWAY)?.collect()
    };
    // Refuse all IPv6 here until IPv6 translation/reserved ranges have been
    // exhaustively classified; dual-stack names continue to work over IPv4.
    let v4: Vec<SocketAddr> = addresses.into_iter().filter(|a| a.is_ipv4()).collect();
    if v4.is_empty() || v4.iter().any(|a| match a.ip() { IpAddr::V4(ip) => !public_v4(ip), _ => true }) {
        return Err(StatusCode::BAD_REQUEST);
    }
    Client::builder().no_proxy().redirect(Policy::none()).connect_timeout(Duration::from_secs(10))
        .timeout(timeout).resolve_to_addrs(host,&v4).user_agent(crate::USER_AGENT)
        .build().map_err(|_| StatusCode::BAD_GATEWAY)
}
pub async fn get(raw: &str, timeout: Duration) -> Result<Response, StatusCode> {
    let mut url = check_url(raw)?;
    for _ in 0..=4 {
        let client=resolved_client(&url,timeout).await?;
        let resp=client.get(url.clone()).send().await.map_err(|e| if e.is_timeout() { StatusCode::GATEWAY_TIMEOUT } else { StatusCode::BAD_GATEWAY })?;
        if resp.status().is_redirection() {
            let location=resp.headers().get(reqwest::header::LOCATION).and_then(|v|v.to_str().ok()).ok_or(StatusCode::BAD_GATEWAY)?;
            url=check_url(url.join(location).map_err(|_| StatusCode::BAD_GATEWAY)?.as_str())?;
            continue;
        }
        if !resp.status().is_success() { return Err(StatusCode::BAD_GATEWAY); }
        return Ok(resp);
    }
    Err(StatusCode::BAD_GATEWAY)
}
pub async fn bytes(raw: &str, max: usize) -> Result<Vec<u8>, StatusCode> {
    let resp=get(raw,Duration::from_secs(30)).await?;
    if resp.content_length().is_some_and(|n| n > max as u64) { return Err(StatusCode::PAYLOAD_TOO_LARGE); }
    let mut stream=resp.bytes_stream(); let mut out=Vec::new();
    while let Some(chunk)=stream.try_next().await.map_err(|_| StatusCode::BAD_GATEWAY)? {
        if out.len().saturating_add(chunk.len()) > max { return Err(StatusCode::PAYLOAD_TOO_LARGE); }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}
pub async fn file(raw: &str, dest: &std::path::Path, max: u64) -> Result<u64, StatusCode> {
    let resp=get(raw,Duration::from_secs(600)).await?;
    if resp.content_length().is_some_and(|n| n > max) { return Err(StatusCode::PAYLOAD_TOO_LARGE); }
    let tmp=dest.with_extension(format!("part-{:016x}",rand::random::<u64>()));
    let mut f=tokio::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let result=async {
        let mut stream=resp.bytes_stream();let mut total=0u64;
        while let Some(chunk)=stream.try_next().await.map_err(|_| StatusCode::BAD_GATEWAY)? {
            total=total.checked_add(chunk.len() as u64).ok_or(StatusCode::PAYLOAD_TOO_LARGE)?;
            if total>max { return Err(StatusCode::PAYLOAD_TOO_LARGE); }
            f.write_all(&chunk).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
        if total < 50_000 { return Err(StatusCode::BAD_GATEWAY); }
        f.sync_all().await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        // Hard-link gives atomic no-overwrite semantics for an existing episode.
        tokio::fs::hard_link(&tmp,dest).await.map_err(|_| StatusCode::CONFLICT)?;
        Ok(total)
    }.await;
    let _=tokio::fs::remove_file(&tmp).await;
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn local_destinations_are_rejected_before_connection() {
        for url in ["https://127.0.0.1/", "https://169.254.169.254/", "http://example.com/"] {
            assert!(get(url, Duration::from_secs(2)).await.is_err());
        }
    }
    #[test]
    fn address_and_scheme_restrictions_are_fail_closed() {
        for s in ["https://127.0.0.1/", "https://169.254.169.254/", "https://192.168.1.1/", "https://100.64.0.1/", "https://198.18.0.1/"] {
            let url=check_url(s).unwrap();let ip=Ipv4Addr::from_str(url.host_str().unwrap()).unwrap();assert!(!public_v4(ip));
        }
        for s in ["http://example.com/", "https://user:pass@example.com/", "https://example.com:8443/"] { assert!(check_url(s).is_err()); }
        assert!(public_v4(Ipv4Addr::new(1,1,1,1)));
    }
}
