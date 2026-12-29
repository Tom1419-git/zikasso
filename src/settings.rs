//! Sources réglables depuis l'interface (page Réglages > Sources), réservées aux administrateurs.
//!
//! Les mots de passe et clés restent sur le serveur : l'interface sait seulement s'ils sont remplis.
//! Le fichier `.env` fournit les valeurs de départ ; dès qu'un administrateur enregistre la page,
//! c'est `sources.json` qui fait foi.
use crate::{config::{Config, Service}, torrents, AppState};
use axum::{extract::State, http::{HeaderMap, StatusCode}, response::{IntoResponse, Response}, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, sync::{Arc, RwLock}, time::Duration};

pub const TIERS: [&str; 3] = ["soulseek", "torrents", "extra"];
const NAMES: [&str; 4] = ["slskd", "prowlarr", "qbittorrent", "audiobookshelf"];

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Source {
    pub enabled: bool,
    pub url: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub pass: String,
    #[serde(default)]
    pub api_key: String,
}
impl Source {
    pub fn enabled(&self) -> bool { self.enabled && !self.url.is_empty() }
    fn from_env(s: &Service) -> Self {
        Source { enabled: s.enabled(), url: s.url.clone(), user: s.user.clone(), pass: s.pass.clone(), api_key: s.api_key.clone() }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Sources {
    #[serde(default)]
    pub slskd: Source,
    #[serde(default)]
    pub prowlarr: Source,
    #[serde(default)]
    pub qbittorrent: Source,
    #[serde(default)]
    pub audiobookshelf: Source,
    /// Dossier d'arrivée des torrents, tel que qBittorrent le voit.
    pub torrent_path: String,
    /// Ordre d'essai des sources pour un titre demandé.
    pub order: Vec<String>,
}
impl Sources {
    fn from_env(c: &Config) -> Self {
        Sources { slskd: Source::from_env(&c.slskd), prowlarr: Source::from_env(&c.prowlarr), qbittorrent: Source::from_env(&c.qbittorrent),
            audiobookshelf: Source::from_env(&c.podcasts), torrent_path: c.qbittorrent_dir.clone(), order: TIERS.map(String::from).to_vec() }
    }
    pub fn torrents(&self) -> bool { self.prowlarr.enabled() && self.qbittorrent.enabled() }
    fn get(&self, name: &str) -> Option<&Source> {
        match name { "slskd" => Some(&self.slskd), "prowlarr" => Some(&self.prowlarr), "qbittorrent" => Some(&self.qbittorrent), "audiobookshelf" => Some(&self.audiobookshelf), _ => None }
    }
    fn get_mut(&mut self, name: &str) -> Option<&mut Source> {
        match name { "slskd" => Some(&mut self.slskd), "prowlarr" => Some(&mut self.prowlarr), "qbittorrent" => Some(&mut self.qbittorrent), "audiobookshelf" => Some(&mut self.audiobookshelf), _ => None }
    }
}

pub struct Store { path: PathBuf, now: RwLock<Arc<Sources>>, extra: bool, recognize: bool, catalog: bool, standby: bool }
impl Store {
    pub fn open(cfg: &Config) -> Result<Self, String> {
        let path = cfg.data_dir.join("sources.json");
        let now = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("sources.json illisible : {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Sources::from_env(cfg),
            Err(e) => return Err(format!("sources.json : {e}")),
        };
        Ok(Store { path, now: RwLock::new(Arc::new(now)), extra: cfg.source_command.is_some(), recognize: cfg.recognize_command.is_some(), catalog: cfg.external_metadata, standby: cfg.standby })
    }
    #[cfg(test)]
    pub fn for_tests() -> Self { Self::open(&Config::for_tests()).unwrap() }
    pub fn get(&self) -> Arc<Sources> { self.now.read().unwrap().clone() }
    pub fn downloads(&self) -> bool { let s = self.get(); s.slskd.enabled() || s.torrents() || self.extra || self.standby }
    pub fn features(&self) -> Value {
        let s = self.get();
        json!({ "downloads": self.downloads(), "soulseek": s.slskd.enabled(), "torrents": s.torrents(), "podcasts": s.audiobookshelf.enabled(),
            "catalog": self.catalog, "recognize": self.recognize, "paused": self.standby })
    }
    /// En secours, ce qui change des fichiers ou un service attend le serveur principal.
    pub fn waits(&self, path: &str) -> bool {
        self.standby && ["/api/upload", "/api/slskd/", "/api/torrents/", "/api/podcast/", "/api/admin/sources", "/api/admin/scan"].iter().any(|p| path.starts_with(p))
    }
    /// Un module éteint répond « introuvable », comme s'il n'existait pas.
    pub fn allows(&self, path: &str) -> bool {
        let s = self.get();
        if path.starts_with("/api/slskd/") { s.slskd.enabled() }
        else if path.starts_with("/api/torrents/") { s.torrents() }
        else if path.starts_with("/api/podcast") { s.audiobookshelf.enabled() }
        else if path == "/api/catalog/queue-tracks" { self.downloads() }
        else if path == "/api/recognize" { self.recognize }
        else { true }
    }
}

#[derive(Deserialize)]
pub struct Change {
    enabled: Option<bool>,
    url: Option<String>,
    user: Option<String>,
    /// Vide ou absent : le secret enregistré est gardé.
    password: Option<String>,
    key: Option<String>,
    #[serde(default)]
    forget: bool,
}

fn clean_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim().trim_end_matches('/');
    if raw.is_empty() { return Ok(String::new()); }
    let u = reqwest::Url::parse(raw).map_err(|_| "Adresse invalide. Exemple : http://slskd:5030")?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() { return Err("L'adresse doit commencer par http:// ou https://".into()); }
    if !u.username().is_empty() || u.password().is_some() || u.query().is_some() || u.fragment().is_some() { return Err("L'adresse ne doit contenir ni mot de passe ni paramètre.".into()); }
    Ok(raw.into())
}

/// Applique une modification. Un secret enregistré ne part jamais vers une nouvelle adresse.
fn merged(name: &str, old: &Source, c: &Change) -> Result<Source, String> {
    if c.forget { return Ok(Source::default()); }
    let mut n = old.clone();
    if let Some(u) = &c.url { n.url = clean_url(u)?; }
    if let Some(u) = &c.user { n.user = u.trim().chars().take(200).collect(); }
    if let Some(e) = c.enabled { n.enabled = e; }
    let given = |v: &Option<String>| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(String::from);
    let (pass, key) = (given(&c.password), given(&c.key));
    if [&pass, &key].into_iter().flatten().any(|v| v.len() > 1000 || v.chars().any(char::is_control)) { return Err("Mot de passe ou clé non valide.".into()); }
    if n.url != old.url && !(old.pass.is_empty() && old.api_key.is_empty()) {
        if pass.is_none() && key.is_none() { return Err("L'adresse a changé : entre de nouveau le mot de passe ou la clé.".into()); }
        n.pass.clear(); n.api_key.clear();
    }
    if let Some(p) = pass { n.pass = p; }
    if let Some(k) = key { n.api_key = k; }
    if n.enabled {
        if n.url.is_empty() { return Err("Il manque l'adresse.".into()); }
        let login = !n.user.is_empty() && !n.pass.is_empty();
        let missing = match name {
            "prowlarr" if n.api_key.is_empty() => Some("Il manque la clé d'API (Prowlarr : Settings, General)."),
            "qbittorrent" if !login => Some("Il manque le nom d'utilisateur ou le mot de passe de qBittorrent."),
            "slskd" | "audiobookshelf" if n.api_key.is_empty() && !login => Some("Il manque la clé d'API, ou le nom et le mot de passe."),
            _ => None,
        };
        if let Some(m) = missing { return Err(m.into()); }
    }
    Ok(n)
}

fn refuse(code: StatusCode, msg: &str) -> Response { (code, Json(json!({ "error": msg }))).into_response() }

pub async fn show(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if !crate::is_admin(&headers) { return refuse(StatusCode::FORBIDDEN, "Réservé à l'administrateur."); }
    let s = st.sources.get();
    let mut out = json!({ "order": s.order, "torrentPath": s.torrent_path, "extra": st.cfg.source_command.is_some(), "recognize": st.cfg.recognize_command.is_some() });
    for n in NAMES {
        let x = s.get(n).unwrap();
        out[n] = json!({ "enabled": x.enabled, "url": x.url, "user": x.user, "hasPassword": !x.pass.is_empty(), "hasKey": !x.api_key.is_empty() });
    }
    Json(out).into_response()
}

#[derive(Deserialize)]
pub struct SaveReq { service: Option<String>, change: Option<Change>, order: Option<Vec<String>>, #[serde(rename = "torrentPath")] torrent_path: Option<String> }

pub async fn save(State(st): State<AppState>, headers: HeaderMap, Json(r): Json<SaveReq>) -> Response {
    if !crate::is_admin(&headers) { return refuse(StatusCode::FORBIDDEN, "Réservé à l'administrateur."); }
    let done = (|| -> Result<(), String> {
        let mut g = st.sources.now.write().unwrap();
        let mut n = Sources::clone(&g);
        if let (Some(name), Some(c)) = (&r.service, &r.change) {
            let slot = n.get_mut(name).ok_or("Service inconnu.")?;
            *slot = merged(name, slot, c)?;
        }
        if let Some(o) = &r.order {
            let mut sorted: Vec<&str> = o.iter().map(String::as_str).collect(); sorted.sort_unstable();
            let mut all = TIERS; all.sort_unstable();
            if sorted != all { return Err("Ordre des sources invalide.".into()); }
            n.order = o.clone();
        }
        if let Some(p) = &r.torrent_path {
            let p = p.trim().trim_end_matches(['/', '\\']);
            if p.is_empty() || p.len() > 500 || p.chars().any(char::is_control) || p.split(['/', '\\']).any(|x| x == "..") { return Err("Dossier des torrents invalide. Exemple : /downloads/torrents".into()); }
            n.torrent_path = p.into();
        }
        crate::write_private_json(&st.sources.path, &n).map_err(|_| "Écriture impossible dans le dossier de données.")?;
        *g = Arc::new(n);
        Ok(())
    })();
    if let Err(e) = done { return refuse(StatusCode::BAD_REQUEST, &e); }
    *st.slskd_token.write().await = None;
    *st.abs_token.write().await = None;
    Json(json!({ "ok": true, "features": st.sources.features() })).into_response()
}

#[derive(Deserialize)]
pub struct TestReq { service: String, change: Change }

pub async fn test(State(st): State<AppState>, headers: HeaderMap, Json(mut r): Json<TestReq>) -> Response {
    if !crate::is_admin(&headers) { return refuse(StatusCode::FORBIDDEN, "Réservé à l'administrateur."); }
    let s = st.sources.get();
    let Some(old) = s.get(&r.service) else { return refuse(StatusCode::BAD_REQUEST, "Service inconnu.") };
    r.change.enabled = Some(true);
    let result = match merged(&r.service, old, &r.change) {
        Ok(x) => match r.service.as_str() {
            "slskd" => test_slskd(&x, &st.cfg.slskd_dir).await,
            "prowlarr" => torrents::test_prowlarr(&x).await,
            "qbittorrent" => torrents::test_qbit(&x, &st.cfg.torrents_dir).await,
            _ => test_abs(&x, &st.cfg.podcasts_dir).await,
        },
        Err(e) => Err(e),
    };
    Json(match result { Ok(m) => json!({ "ok": true, "message": m }), Err(m) => json!({ "ok": false, "message": m }) }).into_response()
}

/// Client pour les services configurés : sans redirection, pour qu'une clé ne parte jamais ailleurs.
pub fn client() -> &'static reqwest::Client {
    static C: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(|| reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(15)).build().expect("client HTTP"));
    &C
}

/// Traduit une panne réseau en phrase utile, sans jamais citer l'adresse complète ni un secret.
pub fn explain(e: reqwest::Error) -> String {
    use std::error::Error;
    let e = e.without_url();
    let mut text = e.to_string().to_lowercase();
    let mut cause = e.source();
    while let Some(c) = cause { text.push_str(&c.to_string().to_lowercase()); cause = c.source(); }
    if e.is_timeout() { "Pas de réponse à temps. Vérifie l'adresse, et que le service est démarré." }
    else if text.contains("certificate") || text.contains("tls") { "Le certificat HTTPS n'est pas accepté. Essaie l'adresse interne en http://." }
    else if text.contains("dns") || text.contains("resolve") { "Nom introuvable. Dans Docker, utilise le nom du service (exemple : http://slskd:5030)." }
    else if text.contains("refused") { "Connexion refusée. Le port est faux, ou le service est arrêté. Dans Docker, localhost désigne ce conteneur, pas ta machine." }
    else { "Connexion impossible. Vérifie l'adresse et le port." }.into()
}
pub fn status(code: StatusCode, what: &str) -> Result<(), String> {
    if code.is_success() { return Ok(()); }
    Err(match code.as_u16() {
        401 | 403 => format!("{what} répond, mais refuse le mot de passe ou la clé."),
        300..=399 => "Cette adresse redirige vers une autre page, sans doute une page de connexion. Utilise l'adresse interne du service.".into(),
        404 => format!("Quelque chose répond, mais ce n'est pas {what}. Vérifie le port."),
        n => format!("{what} répond par une erreur ({n})."),
    })
}
pub fn folder(dir: &Path) -> String {
    if std::fs::read_dir(dir).is_ok() { String::new() } else { format!(" Attention : le dossier {} n'est pas accessible ici, les fichiers reçus ne pourront pas être importés.", dir.display()) }
}

async fn test_slskd(s: &Source, dir: &Path) -> Result<String, String> {
    let req = client().get(format!("{}/api/v0/server", s.url));
    let req = if !s.api_key.is_empty() { req.header("X-API-Key", &s.api_key) } else {
        let r = client().post(format!("{}/api/v0/session", s.url)).json(&json!({ "username": s.user, "password": s.pass })).send().await.map_err(explain)?;
        status(r.status(), "slskd")?;
        let v: Value = r.json().await.map_err(|_| "Quelque chose répond, mais ce n'est pas slskd. Vérifie le port.")?;
        req.bearer_auth(v["token"].as_str().ok_or("slskd n'a pas donné de jeton.")?)
    };
    let r = req.send().await.map_err(explain)?;
    status(r.status(), "slskd")?;
    let v: Value = r.json().await.map_err(|_| "Quelque chose répond, mais ce n'est pas slskd. Vérifie le port.")?;
    let online = v["isLoggedIn"].as_bool() == Some(true);
    Ok(format!("Connexion réussie.{}{}", if online { "" } else { " Attention : slskd n'est pas connecté au réseau Soulseek. Remplis tes identifiants Soulseek dans slskd." }, folder(dir)))
}

async fn test_abs(s: &Source, dir: &Path) -> Result<String, String> {
    let token = if !s.api_key.is_empty() { s.api_key.clone() } else {
        let r = client().post(format!("{}/login", s.url)).json(&json!({ "username": s.user, "password": s.pass })).send().await.map_err(explain)?;
        status(r.status(), "Audiobookshelf")?;
        let v: Value = r.json().await.map_err(|_| "Quelque chose répond, mais ce n'est pas Audiobookshelf. Vérifie le port.")?;
        v["user"]["accessToken"].as_str().or_else(|| v["user"]["token"].as_str()).ok_or("Audiobookshelf n'a pas donné de jeton.")?.to_string()
    };
    let r = client().get(format!("{}/api/libraries", s.url)).bearer_auth(token).send().await.map_err(explain)?;
    status(r.status(), "Audiobookshelf")?;
    let v: Value = r.json().await.map_err(|_| "Quelque chose répond, mais ce n'est pas Audiobookshelf. Vérifie le port.")?;
    let n = v["libraries"].as_array().map_or(0, |a| a.iter().filter(|l| l["mediaType"] == "podcast").count());
    Ok(format!("Connexion réussie.{}{}", if n > 0 { "" } else { " Attention : aucune bibliothèque de podcasts dans Audiobookshelf." }, folder(dir)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn change(v: Value) -> Change { serde_json::from_value(v).unwrap() }
    fn saved() -> Source { Source { enabled: true, url: "http://prowlarr:9696".into(), api_key: "secret".into(), ..Default::default() } }

    #[test]
    fn a_standby_server_keeps_requests_but_changes_no_file() {
        let mut s = Store::for_tests();
        assert!(!s.waits("/api/upload") && !s.downloads());
        s.standby = true;
        assert!(s.waits("/api/upload") && s.waits("/api/admin/sources/test") && s.downloads());
        for p in ["/api/playlists/create", "/api/favorites", "/api/play-event", "/api/catalog/queue-tracks"] { assert!(!s.waits(p), "{p}"); }
    }
    #[test]
    fn a_saved_secret_never_follows_a_new_address() {
        assert!(merged("prowlarr", &saved(), &change(json!({ "url": "http://pirate.example" }))).is_err());
        let n = merged("prowlarr", &saved(), &change(json!({ "url": "http://autre:9696", "key": "neuf" }))).unwrap();
        assert_eq!(n.api_key, "neuf");
        assert_eq!(merged("prowlarr", &saved(), &change(json!({ "url": "http://prowlarr:9696/", "key": "" }))).unwrap().api_key, "secret");
        assert!(merged("prowlarr", &saved(), &change(json!({ "forget": true }))).unwrap().api_key.is_empty());
    }
    #[test]
    fn incomplete_or_dangerous_settings_are_refused() {
        let empty = Source::default();
        for (n, v) in [("prowlarr", json!({ "enabled": true, "url": "http://p" })), ("slskd", json!({ "enabled": true, "url": "http://s", "user": "a" })),
            ("qbittorrent", json!({ "enabled": true, "url": "http://q", "user": "a" })), ("slskd", json!({ "enabled": true, "key": "k" })),
            ("slskd", json!({ "url": "file:///etc/passwd" })), ("slskd", json!({ "url": "http://a:b@s" })), ("slskd", json!({ "key": "a\nb" }))] {
            assert!(merged(n, &empty, &change(v.clone())).is_err(), "{n} {v}");
        }
        assert!(merged("slskd", &empty, &change(json!({ "url": "http://s:5030" }))).is_ok());
    }
    #[test]
    fn everything_is_off_at_first() {
        let s = Store::for_tests();
        assert!(!s.downloads());
        for p in ["/api/slskd/search", "/api/torrents/search", "/api/podcasts", "/api/catalog/queue-tracks", "/api/recognize"] { assert!(!s.allows(p), "{p}"); }
        assert!(s.allows("/api/me"));
    }
}
