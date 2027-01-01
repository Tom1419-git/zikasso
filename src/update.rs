//! « Nouvelle version disponible » : à la demande de l'administrateur, éteint au départ.
//!
//! Au plus une demande par jour à GitHub. Rien ne s'installe sans un clic. De la réponse, on ne garde que
//! trois nombres : le lien affiché est toujours fabriqué ici, vers le dépôt officiel.
use crate::{is_admin, write_private_json, AppState};
use axum::{extract::State, http::{header, HeaderMap, StatusCode}, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, time::{Duration, SystemTime, UNIX_EPOCH}};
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

    async fn change(&self, on: Option<bool>, hide: Option<&str>, check: Option<u64>) -> Result<(), StatusCode> {
        let _guard = self.lock.lock().await;
        let mut s = self.read();
        // « Vérifier maintenant » : la lecture qui suit interroge GitHub sans attendre demain.
        if let Some(now) = check {
            if !s.on { return Err(StatusCode::CONFLICT); }
            if now.saturating_sub(s.checked) < PAUSE { return Err(StatusCode::TOO_MANY_REQUESTS); }
            s.checked = 0; s.hidden.clear();
        }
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

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

// Le programme de mise à jour (maj/maj.sh) est facultatif et tourne à part. Zikasso dépose un fichier
// vide et lit un état : ni adresse, ni commande, ni version ne part d'ici.
const STATES: [&str; 5] = ["encours", "reussie", "remise", "refusee", "bloquee"];
const REASONS: [&str; 14] = ["moment", "telechargement", "signature", "compose", "figee", "construite", "ajour", "ancienne", "arretee", "place", "coupure", "sauvegarde", "demarrage", ""];
/// Secondes entre deux demandes, comme dans maj.sh.
const PAUSE: u64 = 300;

fn asked(dir: &Path) -> bool { dir.join("demande/demande").symlink_metadata().is_ok() }
/// Le programme signe sa présence toutes les dix secondes.
fn helper(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir.join("etat/vivant")).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().map_or(true, |d| d < Duration::from_secs(60)))
}
/// Seules des valeurs connues passent : le fichier d'état est traité comme un texte non sûr.
fn job(dir: &Path) -> Option<(&'static str, String, &'static str, u64)> {
    let path = dir.join("etat/etat.json");
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() < 1000) { return None; }
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let known = |list: &[&'static str], k: &str| list.iter().copied().find(|x| v[k].as_str() == Some(x));
    Some((known(&STATES, "etat")?, v["version"].as_str().and_then(parse).map(text).unwrap_or_default(), known(&REASONS, "raison")?, v["le"].as_u64()?))
}
fn ask_helper(dir: &Path, now: u64) -> Result<(), (StatusCode, &'static str)> {
    if !helper(dir) { return Err((StatusCode::CONFLICT, "Le programme de mise à jour ne répond pas.")); }
    let last = job(dir);
    if asked(dir) || last.as_ref().is_some_and(|j| j.0 == "encours") { return Err((StatusCode::CONFLICT, "Une mise à jour est déjà en cours.")); }
    if last.is_some_and(|j| now.saturating_sub(j.3) < PAUSE) { return Err((StatusCode::TOO_MANY_REQUESTS, "Attends cinq minutes avant de recommencer.")); }
    std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join("demande/demande")).map(|_| ()).map_err(|_| (StatusCode::CONFLICT, "La demande n'a pas pu être déposée."))
}

async fn answer(st: &AppState) -> Json<Value> {
    let (now, dir) = (now(), &st.cfg.update_dir);
    let mut v = st.update.view(&st.http, st.cfg.external_metadata && !st.cfg.standby, env!("CARGO_PKG_VERSION"), now).await;
    let alive = !st.cfg.standby && helper(dir);
    v["install"] = json!(match st.cfg.install.as_str() { k @ ("image" | "source") => k, _ => "" });
    v["helper"] = json!(alive);
    v["running"] = json!(env!("CARGO_PKG_VERSION"));
    // Un résultat reste affiché un jour.
    v["job"] = if alive && asked(dir) { json!({ "state": "encours", "version": "", "reason": "" }) } else {
        job(dir).filter(|j| !st.cfg.standby && (j.0 != "encours" || alive) && now.saturating_sub(j.3) < DAY)
            .map_or(Value::Null, |(state, version, reason, _)| json!({ "state": state, "version": version, "reason": reason }))
    };
    Json(v)
}

pub async fn start(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let refuse = |(code, text): (StatusCode, &str)| (code, Json(json!({ "error": text })));
    if !is_admin(&headers) { return Err(refuse((StatusCode::FORBIDDEN, "Réservé à l'administrateur."))); }
    if st.cfg.standby { return Err(refuse((StatusCode::FORBIDDEN, "Indisponible sur un serveur de secours."))); }
    ask_helper(&st.cfg.update_dir, now()).map_err(refuse)?;
    Ok(answer(&st).await)
}

pub async fn show(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
    if !is_admin(&headers) { return Err(StatusCode::FORBIDDEN); }
    Ok(answer(&st).await)
}

#[derive(Deserialize)]
pub struct Change { on: Option<bool>, hide: Option<String>, #[serde(default)] check: bool }

pub async fn change(State(st): State<AppState>, headers: HeaderMap, Json(c): Json<Change>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let refuse = |code: StatusCode| (code, Json(json!({ "error": if code == StatusCode::TOO_MANY_REQUESTS { "Attends cinq minutes avant de recommencer." } else { "Impossible pour le moment." } })));
    if !is_admin(&headers) { return Err(refuse(StatusCode::FORBIDDEN)); }
    if c.check && (st.cfg.standby || !st.cfg.external_metadata) { return Err(refuse(StatusCode::CONFLICT)); }
    st.update.change(c.on, c.hide.as_deref(), c.check.then(now)).await.map_err(refuse)?;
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
        s.change(Some(true), None, None).await.unwrap();
        assert!(s.view(&http, false, "1.9.0", DAY).await["version"].is_null());
        assert_eq!(calls.load(Ordering::SeqCst), 0, "ni éteint, ni en secours");
        let v = s.view(&http, true, "1.9.0", DAY).await;
        assert_eq!((v["version"].as_str(), v["url"].as_str()), (Some("1.10.0"), Some("https://github.com/Tom1419-git/zikasso/releases/tag/v1.10.0")));
        s.view(&http, true, "1.9.0", DAY + 100).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(s.view(&http, true, "1.10.0", DAY + 100).await["version"].is_null(), "déjà à jour");
        s.change(None, Some("1.10.0"), None).await.unwrap();
        assert!(s.view(&http, true, "1.9.0", DAY + 100).await["version"].is_null(), "masquée");
        // « Vérifier maintenant » : pas plus souvent que toutes les cinq minutes, et montre à nouveau la version masquée.
        assert_eq!(s.change(None, None, Some(DAY + 100)).await, Err(StatusCode::TOO_MANY_REQUESTS));
        s.change(None, None, Some(DAY + PAUSE)).await.unwrap();
        assert_eq!(s.view(&http, true, "1.9.0", DAY + PAUSE).await["version"], "1.10.0");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        s.change(Some(false), None, None).await.unwrap();
        assert_eq!(s.change(None, None, Some(9 * DAY)).await, Err(StatusCode::CONFLICT), "option éteinte");
        std::fs::remove_file(s.path).unwrap();
    }

    #[tokio::test]
    async fn odd_answers_and_outages_show_nothing_and_wait_a_day() {
        for body in ["pas du json", "{\"message\":\"rate limit\"}", r#"{"tag_name":"v9.0.0","draft":false,"prerelease":true}"#] {
            let (url, calls) = fake(body).await;
            let (s, http) = (store(url), reqwest::Client::new());
            s.change(Some(true), None, None).await.unwrap();
            for t in [DAY, DAY + 5] { assert!(s.view(&http, true, "1.0.0", t).await["version"].is_null()); }
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            std::fs::remove_file(s.path).unwrap();
        }
    }

    fn shared() -> PathBuf {
        let d = std::env::temp_dir().join(format!("maj-{:016x}", rand::random::<u64>()));
        for p in ["demande", "etat"] { std::fs::create_dir_all(d.join(p)).unwrap(); }
        d
    }
    fn say(d: &Path, text: &str) { std::fs::write(d.join("etat/etat.json"), text).unwrap(); }

    #[test]
    fn a_request_is_an_empty_file_and_only_one_at_a_time() {
        let d = shared();
        assert_eq!(ask_helper(&d, 9999).unwrap_err().0, StatusCode::CONFLICT, "programme absent");
        std::fs::write(d.join("etat/vivant"), "").unwrap();
        say(&d, r#"{"etat":"encours","version":"","raison":"","le":1}"#);
        assert!(ask_helper(&d, 9999).is_err(), "déjà en cours");
        say(&d, r#"{"etat":"remise","version":"1.3.1","raison":"demarrage","le":9900}"#);
        assert_eq!(ask_helper(&d, 9999).unwrap_err().0, StatusCode::TOO_MANY_REQUESTS);
        ask_helper(&d, 9900 + PAUSE).unwrap();
        assert_eq!(std::fs::read(d.join("demande/demande")).unwrap(), b"");
        assert!(ask_helper(&d, 99999).is_err(), "une demande attend déjà");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_state_file_is_not_trusted() {
        let d = shared();
        assert!(job(&d).is_none());
        for bad in ["", "[]", r#"{"etat":"<b>","version":"1.3.1","raison":"","le":1}"#, r#"{"etat":"remise","version":"","raison":"<script>","le":1}"#, r#"{"etat":"remise","version":"","raison":"","le":"x"}"#] {
            say(&d, bad); assert!(job(&d).is_none(), "{bad}");
        }
        say(&d, r#"{"etat":"remise","version":"<img>","raison":"place","le":1}"#);
        assert_eq!(job(&d), Some(("remise", String::new(), "place", 1)));
        std::fs::remove_dir_all(d).unwrap();
    }
}
