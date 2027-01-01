//! « Nouvelle version disponible » : à la demande de l'administrateur, éteint au départ.
//!
//! Au plus une demande par jour à GitHub. Rien ne s'installe. De la réponse, on ne garde que
//! trois nombres : le lien affiché est toujours fabriqué ici, vers le dépôt officiel.
use crate::{is_admin, write_private_json, AppState};
use axum::{extract::State, http::{header, HeaderMap, StatusCode}, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::PathBuf, time::{Duration, SystemTime, UNIX_EPOCH}};
use tokio::sync::Mutex;

pub const LATEST: &str = "https://api.github.com/repos/Tom1419-git/zikasso/releases/latest";
const RELEASES: &str = "https://github.com/Tom1419-git/zikasso/releases/tag";
const DAY: u64 = 86_400;

type Version = (u32, u32, u32);

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved { on: bool, checked: u64, latest: String, hidden: String }

pub struct Store { path: PathBuf, url: String, lock: Mutex<()> }

/// « v1.2.3 » ou « 1.2.3 », rien d'autre : une préversion n'est pas lue.
fn parse(tag: &str) -> Option<Version> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.').map(|p| if p.bytes().all(|b| b.is_ascii_digit()) { p.parse().ok() } else { None });
    let v = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(v)
}
fn text((a, b, c): Version) -> String { format!("{a}.{b}.{c}") }

impl Store {
    pub fn open(path: PathBuf, url: String) -> Self { Store { path, url, lock: Default::default() } }
    fn read(&self) -> Saved { std::fs::read(&self.path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

    /// `allowed` est faux en secours ou sans recherches Internet : aucun appel.
    async fn view(&self, http: &reqwest::Client, allowed: bool, running: &str, now: u64) -> Value {
        let _guard = self.lock.lock().await;
        let mut s = self.read();
        if allowed && s.on && now.saturating_sub(s.checked) >= DAY {
            s.checked = now;
            // Noté avant l'appel : une panne ne provoque pas de nouvel essai avant demain.
            if write_private_json(&self.path, &s).is_ok() {
                if let Some(v) = ask(http, &self.url).await {
                    s.latest = text(v);
                    let _ = write_private_json(&self.path, &s);
                }
            }
        }
        let newer = parse(&s.latest).filter(|v| allowed && s.on && parse(running).is_some_and(|r| *v > r) && s.latest != s.hidden);
        json!({ "on": s.on, "allowed": allowed, "version": newer.map(text), "url": newer.map(|v| format!("{RELEASES}/v{}", text(v))) })
    }

    async fn change(&self, on: Option<bool>, hide: Option<&str>) -> Result<(), StatusCode> {
        let _guard = self.lock.lock().await;
        let mut s = self.read();
        if let Some(on) = on { s.on = on; }
        if let Some(v) = hide { s.hidden = text(parse(v).ok_or(StatusCode::BAD_REQUEST)?); }
        write_private_json(&self.path, &s)
    }
}

async fn ask(http: &reqwest::Client, url: &str) -> Option<Version> {
    // GitHub exige un nom de programme ; le numéro de version n'est pas envoyé.
    let r = http.get(url).header(header::USER_AGENT, env!("APP_SLUG")).timeout(Duration::from_secs(3)).send().await.ok()?.error_for_status().ok()?;
    if r.content_length().is_some_and(|n| n > 1_000_000) { return None; }
    let v: Value = r.json().await.ok()?;
    if v["draft"].as_bool() != Some(false) || v["prerelease"].as_bool() != Some(false) { return None; }
    parse(v["tag_name"].as_str()?)
}

async fn answer(st: &AppState) -> Json<Value> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    Json(st.update.view(&st.http, st.cfg.external_metadata && !st.cfg.standby, env!("CARGO_PKG_VERSION"), now).await)
}

pub async fn show(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
    if !is_admin(&headers) { return Err(StatusCode::FORBIDDEN); }
    Ok(answer(&st).await)
}

#[derive(Deserialize)]
pub struct Change { on: Option<bool>, hide: Option<String> }

pub async fn change(State(st): State<AppState>, headers: HeaderMap, Json(c): Json<Change>) -> Result<Json<Value>, StatusCode> {
    if !is_admin(&headers) { return Err(StatusCode::FORBIDDEN); }
    st.update.change(c.on, c.hide.as_deref()).await?;
    Ok(answer(&st).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{future::IntoFuture, sync::{Arc, atomic::{AtomicUsize, Ordering}}};

    #[test]
    fn versions_compare_as_numbers_and_prereleases_are_ignored() {
        assert!(parse("v1.10.0") > parse("1.9.0"));
        for bad in ["1.2", "1.2.3.x", "v1.2.3-rc1", "v1.2.x", "+1.2.3", "", "<script>"] { assert_eq!(parse(bad), None, "{bad}"); }
    }

    async fn fake(body: &'static str) -> (String, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let app = axum::Router::new().route("/", axum::routing::get(move |h: HeaderMap| { let seen = seen.clone(); async move {
            assert!(!h[header::USER_AGENT].to_str().unwrap().contains('/'), "aucun numéro de version envoyé");
            seen.fetch_add(1, Ordering::SeqCst); body } }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", l.local_addr().unwrap());
        tokio::spawn(axum::serve(l, app).into_future());
        (url, calls)
    }
    fn store(url: String) -> Store { Store::open(std::env::temp_dir().join(format!("maj-{:016x}.json", rand::random::<u64>())), url) }

    #[tokio::test]
    async fn off_by_default_once_a_day_and_the_link_is_ours() {
        let (url, calls) = fake(r#"{"tag_name":"v1.10.0","draft":false,"prerelease":false,"html_url":"https://evil.example"}"#).await;
        let (s, http) = (store(url), reqwest::Client::new());
        assert_eq!(s.view(&http, true, "1.9.0", DAY).await["on"], false);
        s.change(Some(true), None).await.unwrap();
        assert!(s.view(&http, false, "1.9.0", DAY).await["version"].is_null());
        assert_eq!(calls.load(Ordering::SeqCst), 0, "ni éteint, ni en secours");
        let v = s.view(&http, true, "1.9.0", DAY).await;
        assert_eq!((v["version"].as_str(), v["url"].as_str()), (Some("1.10.0"), Some("https://github.com/Tom1419-git/zikasso/releases/tag/v1.10.0")));
        s.view(&http, true, "1.9.0", DAY + 100).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(s.view(&http, true, "1.10.0", DAY + 100).await["version"].is_null(), "déjà à jour");
        s.change(None, Some("1.10.0")).await.unwrap();
        assert!(s.view(&http, true, "1.9.0", DAY + 100).await["version"].is_null(), "masquée");
        std::fs::remove_file(s.path).unwrap();
    }

    #[tokio::test]
    async fn odd_answers_and_outages_show_nothing_and_wait_a_day() {
        for body in ["pas du json", "{\"message\":\"rate limit\"}", r#"{"tag_name":"v9.0.0","draft":false,"prerelease":true}"#] {
            let (url, calls) = fake(body).await;
            let (s, http) = (store(url), reqwest::Client::new());
            s.change(Some(true), None).await.unwrap();
            for t in [DAY, DAY + 5] { assert!(s.view(&http, true, "1.0.0", t).await["version"].is_null()); }
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            std::fs::remove_file(s.path).unwrap();
        }
    }
}
