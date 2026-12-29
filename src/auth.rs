//! Comptes, sessions et connexion SSO (OpenID Connect).
//!
//! `guard` est le seul endroit qui décide de l'identité : il supprime les en-têtes
//! `Remote-*` venus de l'extérieur, puis pose les siens à partir de la session.
use crate::{i18n, config::{Config, Oidc}, get_username, is_admin, now_secs, write_private_json, AppState};
use argon2::{password_hash::{rand_core::OsRng, SaltString}, Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::{
    extract::{ConnectInfo, Path, Query, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::{BTreeMap, HashMap}, net::SocketAddr, path::PathBuf, time::SystemTime};
use tokio::sync::{Mutex, Semaphore};

pub const ADMIN_GROUP: &str = "app-admin";
const COOKIE: &str = "app_session";
const OIDC_COOKIE: &str = "app_oidc";
const OIDC_WAIT_SECS: u64 = 600;
const LOGIN_WINDOW_SECS: u64 = 15 * 60;
const LOGIN_MAX_FAILURES: u32 = 10;
const MIN_PASSWORD: usize = 8;
static DUMMY_HASH: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| hash_password(&token()).unwrap_or_default());

#[derive(Clone, Debug, Serialize, Deserialize)]
struct User {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
    #[serde(default)]
    admin: bool,
    /// Identité SSO, `émetteur|sujet`. Absente pour un compte local.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sso: Option<String>,
    #[serde(default)]
    created: u64,
}
type Users = BTreeMap<String, User>;

#[derive(Clone, Serialize, Deserialize)]
struct Session { user: String, created: u64, seen: u64 }

struct Pending { verifier: String, nonce: String, at: u64 }

pub struct Auth {
    users_path: PathBuf,
    sessions_path: PathBuf,
    service_user: String,
    session_secs: u64,
    users: Mutex<(Users, Option<SystemTime>)>,
    sessions: Mutex<HashMap<String, Session>>,
    failures: Mutex<HashMap<String, (u32, u64)>>,
    pending: Mutex<HashMap<String, Pending>>,
    hashing: Semaphore,
    /// Code d'installation, à usage unique, gardé en mémoire seulement.
    setup_code: Mutex<Option<String>>,
}

type ApiError = (StatusCode, Json<Value>);
type ApiResult = Result<Response, ApiError>;
fn err(code: StatusCode, msg: &str) -> ApiError { (code, Json(json!({ "error": msg }))) }
fn io_err<E>(_: E) -> ApiError { err(StatusCode::INTERNAL_SERVER_ERROR, "Enregistrement impossible sur le serveur.") }
fn ok() -> Response { Json(json!({ "ok": true })).into_response() }

/// Douze signes faciles à recopier, sans 0, O, 1 ni I : 60 bits.
fn new_setup_code() -> String {
    const SIGNS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    rand::random::<[u8; 12]>().chunks(4).map(|c| c.iter().map(|b| SIGNS[usize::from(b % 32)] as char).collect::<String>()).collect::<Vec<_>>().join("-")
}
fn plain_code(s: &str) -> String { s.chars().filter(char::is_ascii_alphanumeric).take(64).collect::<String>().to_uppercase() }

fn token() -> String { URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()) }
fn digest(s: &str) -> String { Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect() }

fn read_file<T: serde::de::DeserializeOwned + Default>(p: &PathBuf) -> std::io::Result<T> {
    match std::fs::read(p) {
        Ok(b) => serde_json::from_slice(&b).map_err(std::io::Error::other),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e),
    }
}
fn mtime(p: &PathBuf) -> Option<SystemTime> { std::fs::metadata(p).and_then(|m| m.modified()).ok() }

/// Nom de compte : minuscules, chiffres et `. _ - @`. Refuse le reste.
fn valid_name(raw: &str) -> Option<String> {
    let n = raw.trim().to_lowercase();
    let good = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@');
    (n.len() <= 64 && n.starts_with(|c: char| c.is_ascii_alphanumeric()) && n.chars().all(good) && !n.contains("..")).then_some(n)
}
fn hash_password(p: &str) -> Result<String, ApiError> {
    Argon2::default().hash_password(p.as_bytes(), &SaltString::generate(&mut OsRng)).map(|h| h.to_string()).map_err(io_err)
}
fn check_password(p: &str) -> Result<(), ApiError> {
    if p.chars().count() < MIN_PASSWORD { return Err(err(StatusCode::BAD_REQUEST, "Le mot de passe doit avoir au moins 8 caractères.")); }
    if p.len() > 1024 { return Err(err(StatusCode::BAD_REQUEST, "Mot de passe trop long.")); }
    Ok(())
}

impl Auth {
    pub async fn names(&self) -> Vec<String> { self.lock_users().await.0.keys().cloned().collect() }
    /// Sans aucun compte : un nouveau code à afficher dans le journal.
    pub async fn setup_code(&self) -> Option<String> {
        if !self.lock_users().await.0.is_empty() { return None; }
        let code = new_setup_code();
        *self.setup_code.lock().await = Some(code.clone());
        Some(code)
    }
    pub fn open(cfg: &Config) -> std::io::Result<Self> {
        let a = Self::build(cfg.data_dir.join("users.json"), cfg.data_dir.join("sessions.json"), cfg);
        let users = read_file(&a.users_path)?;
        let mut sessions: HashMap<String, Session> = read_file(&a.sessions_path)?;
        let now = now_secs();
        sessions.retain(|_, s| now.saturating_sub(s.seen) < a.session_secs);
        let stamp = mtime(&a.users_path);
        Ok(Self { users: Mutex::new((users, stamp)), sessions: Mutex::new(sessions), ..a })
    }
    fn build(users_path: PathBuf, sessions_path: PathBuf, cfg: &Config) -> Self {
        Self {
            users_path, sessions_path, service_user: cfg.nav_service_user.to_lowercase(), session_secs: cfg.session_days * 86400,
            users: Default::default(), sessions: Default::default(), failures: Default::default(), pending: Default::default(),
            hashing: Semaphore::new(2), setup_code: Default::default(),
        }
    }
    #[cfg(test)]
    pub fn for_tests() -> Self {
        let d = std::env::temp_dir().join(format!("app-auth-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&d).unwrap();
        Self::build(d.join("users.json"), d.join("sessions.json"), &Config::for_tests())
    }

    /// Comptes à jour, y compris après `serveur reset-password` lancé à côté.
    async fn lock_users(&self) -> tokio::sync::MutexGuard<'_, (Users, Option<SystemTime>)> {
        let mut g = self.users.lock().await;
        let now = mtime(&self.users_path);
        if now.is_some() && now != g.1 {
            match read_file(&self.users_path) { Ok(u) => *g = (u, now), Err(e) => eprintln!("users.json illisible, version précédente gardée : {e}") }
        }
        g
    }
    fn save_users(&self, g: &mut (Users, Option<SystemTime>), next: Users) -> Result<(), ApiError> {
        write_private_json(&self.users_path, &next).map_err(io_err)?;
        *g = (next, mtime(&self.users_path));
        Ok(())
    }
    fn free_name(&self, raw: &str) -> Result<String, ApiError> {
        let n = valid_name(raw).ok_or_else(|| err(StatusCode::BAD_REQUEST, "Nom refusé : 1 à 64 caractères, lettres sans accent, chiffres, point, tiret ou @."))?;
        if n == self.service_user { return Err(err(StatusCode::CONFLICT, "Ce nom est réservé.")); }
        Ok(n)
    }
    pub async fn account_kind(&self, name: &str) -> Option<&'static str> {
        self.lock_users().await.0.get(name).map(|u| if u.sso.is_some() { "sso" } else { "local" })
    }

    async fn open_session(&self, user: &str) -> Result<String, ApiError> {
        let t = token();
        let now = now_secs();
        let mut s = self.sessions.lock().await;
        s.retain(|_, x| now.saturating_sub(x.seen) < self.session_secs);
        s.insert(digest(&t), Session { user: user.into(), created: now, seen: now });
        write_private_json(&self.sessions_path, &*s).map_err(io_err)?;
        Ok(t)
    }
    async fn close_sessions(&self, keep: impl Fn(&str, &Session) -> bool) -> Result<(), ApiError> {
        let mut s = self.sessions.lock().await;
        s.retain(|k, x| keep(k, x));
        write_private_json(&self.sessions_path, &*s).map_err(io_err)
    }
    /// (nom, administrateur) de la session portée par la requête.
    pub async fn identify(&self, headers: &HeaderMap) -> Option<(String, bool)> {
        let key = digest(&cookie(headers, COOKIE)?);
        let now = now_secs();
        let user = {
            let mut s = self.sessions.lock().await;
            let x = s.get_mut(&key)?;
            if now.saturating_sub(x.seen) >= self.session_secs { s.remove(&key); return None; }
            let user = x.user.clone();
            // Une écriture par heure au plus : la durée repart de la dernière visite.
            if now.saturating_sub(x.seen) > 3600 { x.seen = now; let _ = write_private_json(&self.sessions_path, &*s); }
            user
        };
        let admin = self.lock_users().await.0.get(&user)?.admin;
        Some((user, admin))
    }

    async fn throttled(&self, key: &str) -> bool {
        let now = now_secs();
        let mut f = self.failures.lock().await;
        f.retain(|_, (_, at)| now.saturating_sub(*at) < LOGIN_WINDOW_SECS);
        f.get(key).is_some_and(|(n, _)| *n >= LOGIN_MAX_FAILURES)
    }
    async fn failed(&self, key: String) {
        let mut f = self.failures.lock().await;
        if f.len() < 10_000 || f.contains_key(&key) { let e = f.entry(key).or_insert((0, now_secs())); e.0 += 1; }
    }

    async fn verify(&self, name: &str, pass: &str) -> bool {
        let stored = self.lock_users().await.0.get(name).and_then(|u| u.hash.clone());
        let known = stored.is_some();
        let pass = pass.to_string();
        let Ok(_permit) = self.hashing.acquire().await else { return false };
        // Un compte inconnu coûte le même temps qu'un compte réel.
        let good = tokio::task::spawn_blocking(move || {
            let h = stored.unwrap_or_else(|| DUMMY_HASH.clone());
            PasswordHash::new(&h).map(|h| Argon2::default().verify_password(pass.as_bytes(), &h).is_ok()).unwrap_or(false)
        }).await.unwrap_or(false);
        good && known
    }
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';'))
        .filter_map(|p| p.trim().split_once('=')).find(|(k, v)| *k == name && !v.is_empty()).map(|(_, v)| v.to_string())
}
fn is_https(headers: &HeaderMap) -> bool {
    let starts = |n: &str, p: &str| headers.get(n).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with(p));
    starts("origin", "https://") || starts("x-forwarded-proto", "https")
}
fn set_cookie(name: &str, value: &str, age: u64, secure: bool) -> HeaderValue {
    HeaderValue::from_str(&format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{}", if secure { "; Secure" } else { "" })).expect("cookie valide")
}
fn with_cookie(mut r: Response, c: HeaderValue) -> Response { r.headers_mut().append(header::SET_COOKIE, c); r }

/// Une requête qui modifie quelque chose doit venir des pages de l'application.
fn same_origin(headers: &HeaderMap, cfg: &Config) -> bool {
    if let Some(site) = headers.get("sec-fetch-site") {
        if !matches!(site.to_str().ok(), Some("same-origin") | Some("none")) { return false; }
    }
    let Some(origin) = headers.get(header::ORIGIN) else { return true };
    let Some(origin) = origin.to_str().ok().and_then(|o| reqwest::Url::parse(o).ok()) else { return false };
    if cfg.public_url.as_ref().is_some_and(|p| p.origin() == origin.origin()) { return true; }
    let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else { return false };
    reqwest::Url::parse(&format!("{}://{host}", origin.scheme())).is_ok_and(|u| u.origin() == origin.origin())
}

/// Tout ce qui n'est pas dans cette liste demande une session.
fn is_public(path: &str) -> bool {
    matches!(path, "/" | "/login" | "/healthz" | "/logo.png" | "/logo-petit.png" | "/logo-masque.png" | "/manifest.json" | "/sw.js" | "/offline.js" | "/ui.css" | "/ui.js"
        | "/polices/titre.woff2" | "/polices/titre-ext.woff2" | "/polices/texte.woff2" | "/polices/texte-ext.woff2"
        | "/api/auth/status" | "/api/auth/setup" | "/api/auth/login" | "/api/auth/logout" | "/api/auth/oidc/start" | "/api/auth/oidc/callback")
        // Liens de partage : chaque fonction vérifie elle-même le lien.
        || path.starts_with("/p/") || path.starts_with("/api/guest/")
}

pub async fn guard(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    let bad: Vec<_> = req.headers().keys().filter(|k| k.as_str().starts_with("remote-")).cloned().collect();
    for k in bad { req.headers_mut().remove(k); }
    let path = req.uri().path().to_string();
    let mut user = None;
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let english = st.langs.english(None, req.headers()).await;
    let refuse = |r: ApiError| async move { let r = r.into_response(); if english { i18n::answer("", r).await } else { r } };
    if !safe && !same_origin(req.headers(), &st.cfg) { return refuse(err(StatusCode::FORBIDDEN, "Requête refusée.")).await; }
    if !st.sources.allows(req.uri().path()) { return StatusCode::NOT_FOUND.into_response(); }
    if !safe && st.sources.waits(&path) { return refuse(err(StatusCode::SERVICE_UNAVAILABLE, "Serveur de secours : cette action sera de nouveau possible au retour du serveur principal.")).await; }
    // Pages communes à tous, mais dans la langue du compte s'il y en a un.
    if matches!(path.as_str(), "/" | "/ui.js" | "/offline.js" | "/manifest.json") { user = st.auth.identify(req.headers()).await.map(|u| u.0); }
    if !is_public(&path) {
        let Some((name, admin)) = st.auth.identify(req.headers()).await else { return refuse(err(StatusCode::UNAUTHORIZED, "Connexion requise.")).await };
        let Ok(value) = HeaderValue::from_str(&name) else { return StatusCode::UNAUTHORIZED.into_response() };
        req.headers_mut().insert("remote-user", value);
        if admin { req.headers_mut().insert("remote-groups", HeaderValue::from_static(ADMIN_GROUP)); }
        user = Some(name);
    }
    let english = st.langs.english(user.as_deref(), req.headers()).await;
    req.headers_mut().insert(i18n::HEADER, HeaderValue::from_static(if english { "en" } else { "fr" }));
    let mut r = next.run(req).await;
    if english && path.starts_with("/api/") { r = i18n::answer(&path, r).await; }
    let h = r.headers_mut();
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    h.insert("referrer-policy", HeaderValue::from_static("same-origin"));
    h.insert("content-security-policy", HeaderValue::from_static("frame-ancestors 'self'; base-uri 'self'; object-src 'none'"));
    r
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/auth/status", get(status))
        .route("/api/auth/setup", post(setup))
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/password", post(change_password))
        .route("/api/auth/oidc/start", get(oidc_start))
        .route("/api/auth/oidc/callback", get(oidc_callback))
        .route("/api/admin/accounts", get(accounts).post(create_account))
        .route("/api/admin/accounts/:name", post(update_account).delete(delete_account))
}

#[derive(Deserialize)]
struct Credentials { username: String, password: String }

#[derive(Deserialize)]
struct FirstAccount { username: String, password: String, #[serde(default)] code: String }

async fn status(State(st): State<AppState>, headers: HeaderMap) -> Json<Value> {
    let empty = st.auth.lock_users().await.0.is_empty();
    Json(json!({
        "setup": empty && st.cfg.local_login, "local": st.cfg.local_login, "sso": st.cfg.oidc.as_ref().map(|o| &o.name),
        "connected": st.auth.identify(&headers).await.is_some(),
    }))
}

/// Premier démarrage : crée l'administrateur, seulement tant qu'aucun compte n'existe.
/// Le code du journal prouve que la personne a bien accès au serveur.
async fn setup(State(st): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(c): Json<FirstAccount>) -> ApiResult {
    if !st.cfg.local_login { return Err(err(StatusCode::FORBIDDEN, "La connexion par mot de passe est désactivée.")); }
    if !st.auth.lock_users().await.0.is_empty() { return Err(err(StatusCode::CONFLICT, "Le serveur est déjà installé : connecte-toi.")); }
    let key = format!("installation|{}", peer.ip());
    if st.auth.throttled(&key).await { return Err(err(StatusCode::TOO_MANY_REQUESTS, "Trop d'essais. Réessaie dans 15 minutes.")); }
    let good = st.auth.setup_code.lock().await.as_deref().is_some_and(|k| digest(&plain_code(k)) == digest(&plain_code(&c.code)));
    if !good {
        st.auth.failed(key).await;
        return Err(err(StatusCode::FORBIDDEN, "Code d'installation incorrect. Il est affiché dans le journal du serveur."));
    }
    let name = st.auth.free_name(&c.username)?;
    check_password(&c.password)?;
    {
        let mut g = st.auth.lock_users().await;
        if !g.0.is_empty() { return Err(err(StatusCode::CONFLICT, "Le serveur est déjà installé : connecte-toi.")); }
        let hash = hash_password(&c.password)?;
        st.auth.save_users(&mut g, BTreeMap::from([(name.clone(), User { hash: Some(hash), admin: true, sso: None, created: now_secs() })]))?;
        *st.auth.setup_code.lock().await = None;
    }
    let t = st.auth.open_session(&name).await?;
    Ok(with_cookie(ok(), set_cookie(COOKIE, &t, st.auth.session_secs, is_https(&headers))))
}

async fn login(State(st): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(c): Json<Credentials>) -> ApiResult {
    if !st.cfg.local_login { return Err(err(StatusCode::FORBIDDEN, "La connexion par mot de passe est désactivée.")); }
    let wrong = || err(StatusCode::UNAUTHORIZED, "Nom ou mot de passe incorrect.");
    let Some(name) = valid_name(&c.username).filter(|_| c.password.len() <= 1024) else { return Err(wrong()) };
    let key = format!("{}|{name}", peer.ip());
    if st.auth.throttled(&key).await { return Err(err(StatusCode::TOO_MANY_REQUESTS, "Trop d'essais. Réessaie dans 15 minutes.")); }
    if !st.auth.verify(&name, &c.password).await {
        eprintln!("connexion refusée pour « {name} » depuis {}", peer.ip());
        st.auth.failed(key).await;
        return Err(wrong());
    }
    st.auth.failures.lock().await.remove(&key);
    let t = st.auth.open_session(&name).await?;
    Ok(with_cookie(ok(), set_cookie(COOKIE, &t, st.auth.session_secs, is_https(&headers))))
}

async fn logout(State(st): State<AppState>, headers: HeaderMap) -> ApiResult {
    if let Some(t) = cookie(&headers, COOKIE) { let k = digest(&t); st.auth.close_sessions(|x, _| x != k).await?; }
    Ok(with_cookie(ok(), set_cookie(COOKIE, "", 0, is_https(&headers))))
}

#[derive(Deserialize)]
struct PasswordChange { current: String, new: String }

async fn change_password(State(st): State<AppState>, headers: HeaderMap, Json(c): Json<PasswordChange>) -> ApiResult {
    let name = get_username(&headers);
    if st.auth.account_kind(&name).await != Some("local") { return Err(err(StatusCode::BAD_REQUEST, "Ce compte se gère dans ton service SSO.")); }
    check_password(&c.new)?;
    let key = format!("mdp|{name}");
    if st.auth.throttled(&key).await { return Err(err(StatusCode::TOO_MANY_REQUESTS, "Trop d'essais. Réessaie dans 15 minutes.")); }
    if c.current.len() > 1024 || !st.auth.verify(&name, &c.current).await { st.auth.failed(key).await; return Err(err(StatusCode::FORBIDDEN, "Mot de passe actuel incorrect.")); }
    let hash = hash_password(&c.new)?;
    {
        let mut g = st.auth.lock_users().await;
        let mut next = g.0.clone();
        next.get_mut(&name).ok_or_else(|| err(StatusCode::NOT_FOUND, "Compte introuvable."))?.hash = Some(hash);
        st.auth.save_users(&mut g, next)?;
    }
    // Les autres appareils sont déconnectés, celui-ci reste ouvert.
    let mine = cookie(&headers, COOKIE).map(|t| digest(&t)).unwrap_or_default();
    st.auth.close_sessions(|k, s| s.user != name || k == mine).await?;
    Ok(ok())
}

fn require_admin(headers: &HeaderMap) -> Result<(), ApiError> {
    if is_admin(headers) { Ok(()) } else { Err(err(StatusCode::FORBIDDEN, "Réservé à l'administrateur.")) }
}

async fn accounts(State(st): State<AppState>, headers: HeaderMap) -> ApiResult {
    require_admin(&headers)?;
    let g = st.auth.lock_users().await;
    let list: Vec<Value> = g.0.iter().map(|(n, u)| json!({ "name": n, "admin": u.admin, "sso": u.sso.is_some(), "created": u.created })).collect();
    Ok(Json(json!({ "accounts": list, "local": st.cfg.local_login, "adminBySso": st.cfg.oidc.as_ref().is_some_and(|o| !o.admin_group.is_empty()) })).into_response())
}

#[derive(Deserialize)]
struct NewAccount { username: String, password: String, #[serde(default)] admin: bool }

async fn create_account(State(st): State<AppState>, headers: HeaderMap, Json(c): Json<NewAccount>) -> ApiResult {
    require_admin(&headers)?;
    let name = st.auth.free_name(&c.username)?;
    check_password(&c.password)?;
    let hash = hash_password(&c.password)?;
    let mut g = st.auth.lock_users().await;
    if g.0.contains_key(&name) { return Err(err(StatusCode::CONFLICT, "Ce nom est déjà pris.")); }
    let mut next = g.0.clone();
    next.insert(name, User { hash: Some(hash), admin: c.admin, sso: None, created: now_secs() });
    st.auth.save_users(&mut g, next)?;
    Ok(ok())
}

#[derive(Deserialize)]
struct AccountChange { admin: Option<bool>, password: Option<String> }

fn last_admin(users: &Users, name: &str) -> bool {
    users.get(name).is_some_and(|u| u.admin) && users.values().filter(|u| u.admin).count() == 1
}

async fn update_account(State(st): State<AppState>, headers: HeaderMap, Path(name): Path<String>, Json(c): Json<AccountChange>) -> ApiResult {
    require_admin(&headers)?;
    let hash = match &c.password { Some(p) => { check_password(p)?; Some(hash_password(p)?) } None => None };
    {
        let mut g = st.auth.lock_users().await;
        let mut next = g.0.clone();
        let u = next.get_mut(&name).ok_or_else(|| err(StatusCode::NOT_FOUND, "Compte introuvable."))?;
        if hash.is_some() && u.sso.is_some() { return Err(err(StatusCode::BAD_REQUEST, "Ce compte se gère dans le service SSO.")); }
        if hash.is_some() { u.hash = hash.clone(); }
        if let Some(a) = c.admin {
            if !a && last_admin(&g.0, &name) { return Err(err(StatusCode::CONFLICT, "Il doit rester au moins un administrateur.")); }
            u.admin = a;
        }
        st.auth.save_users(&mut g, next)?;
    }
    if hash.is_some() { st.auth.close_sessions(|_, s| s.user != name).await?; }
    Ok(ok())
}

async fn delete_account(State(st): State<AppState>, headers: HeaderMap, Path(name): Path<String>) -> ApiResult {
    require_admin(&headers)?;
    {
        let g = st.auth.lock_users().await;
        if !g.0.contains_key(&name) { return Err(err(StatusCode::NOT_FOUND, "Compte introuvable.")); }
        if last_admin(&g.0, &name) { return Err(err(StatusCode::CONFLICT, "Il doit rester au moins un administrateur.")); }
    }
    // D'abord Navidrome : sinon un futur compte du même nom hériterait des playlists.
    let nav = st.nav_identity.as_ref().ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, "Navidrome ne répond pas."))?;
    nav.delete_user(&st.cfg.nav_service_user, &name).await.map_err(|c| err(c, "Navidrome n'a pas pu supprimer ce compte. Rien n'a été changé."))?;
    {
        let mut g = st.auth.lock_users().await;
        let mut next = g.0.clone();
        next.remove(&name);
        st.auth.save_users(&mut g, next)?;
    }
    st.auth.close_sessions(|_, s| s.user != name).await?;
    crate::forget_user(&st, &name).await.map_err(io_err)?;
    Ok(ok())
}

// ---------------------------------------------------------------------------
// OpenID Connect : code d'autorisation, PKCE, état et nonce.
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    #[serde(default)]
    userinfo_endpoint: Option<String>,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
}

async fn discover(http: &reqwest::Client, o: &Oidc) -> Result<Discovery, String> {
    let base = o.issuer.trim_end_matches('/');
    let d: Discovery = http.get(format!("{base}/.well-known/openid-configuration")).send().await.and_then(|r| r.error_for_status())
        .map_err(|e| format!("découverte : {e}"))?.json().await.map_err(|e| format!("découverte : {e}"))?;
    if d.issuer.trim_end_matches('/') != base { return Err(format!("l'émetteur annoncé ({}) n'est pas celui configuré", d.issuer)); }
    Ok(d)
}
fn callback_url(cfg: &Config) -> String {
    cfg.public_url.as_ref().and_then(|u| u.join("/api/auth/oidc/callback").ok()).map(String::from).unwrap_or_default()
}
fn login_error(code: &str) -> Response { Redirect::to(&format!("/login?erreur={code}")).into_response() }

async fn oidc_start(State(st): State<AppState>) -> Response {
    let Some(o) = &st.cfg.oidc else { return StatusCode::NOT_FOUND.into_response() };
    let d = match discover(&st.http, o).await { Ok(d) => d, Err(e) => { eprintln!("SSO : {}", i18n::both(&e)); return login_error("sso-injoignable"); } };
    let (state, nonce, verifier) = (token(), token(), token());
    let Ok(mut url) = reqwest::Url::parse(&d.authorization_endpoint) else { return login_error("sso-injoignable") };
    url.query_pairs_mut().append_pair("response_type", "code").append_pair("client_id", &o.client_id)
        .append_pair("redirect_uri", &callback_url(&st.cfg)).append_pair("scope", &o.scopes)
        .append_pair("state", &state).append_pair("nonce", &nonce)
        .append_pair("code_challenge", &URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))).append_pair("code_challenge_method", "S256");
    {
        let now = now_secs();
        let mut p = st.auth.pending.lock().await;
        p.retain(|_, x| now.saturating_sub(x.at) < OIDC_WAIT_SECS);
        if p.len() >= 5000 { return login_error("sso-injoignable"); }
        p.insert(state.clone(), Pending { verifier, nonce, at: now });
    }
    let secure = st.cfg.public_url.as_ref().is_some_and(|u| u.scheme() == "https");
    with_cookie(Redirect::to(url.as_str()).into_response(), set_cookie(OIDC_COOKIE, &state, OIDC_WAIT_SECS, secure))
}

#[derive(Deserialize)]
struct CallbackQuery { code: Option<String>, state: Option<String>, error: Option<String> }

async fn oidc_callback(State(st): State<AppState>, headers: HeaderMap, Query(q): Query<CallbackQuery>) -> Response {
    let Some(o) = &st.cfg.oidc else { return StatusCode::NOT_FOUND.into_response() };
    let secure = st.cfg.public_url.as_ref().is_some_and(|u| u.scheme() == "https");
    let done = |r: Response| with_cookie(r, set_cookie(OIDC_COOKIE, "", 0, secure));
    let state = q.state.unwrap_or_default();
    // L'état doit être connu, récent, et appartenir à ce navigateur.
    if state.is_empty() || cookie(&headers, OIDC_COOKIE).as_deref() != Some(state.as_str()) { return done(login_error("sso-expire")); }
    let Some(p) = st.auth.pending.lock().await.remove(&state).filter(|p| now_secs().saturating_sub(p.at) < OIDC_WAIT_SECS) else { return done(login_error("sso-expire")) };
    if let Some(e) = q.error { eprintln!("SSO : refus du fournisseur ({})", e.chars().filter(|c| !c.is_control()).take(80).collect::<String>()); return done(login_error("sso-refuse")); }
    let claims = match exchange(&st, o, &q.code.unwrap_or_default(), &p).await {
        Ok(c) => c,
        Err(e) => { eprintln!("SSO : {}", i18n::both(&e)); return done(login_error("sso-invalide")); }
    };
    let name = match st.auth.sso_account(o, &claims).await { Ok(n) => n, Err(code) => return done(login_error(code)) };
    match st.auth.open_session(&name).await {
        Ok(t) => done(with_cookie(Redirect::to("/").into_response(), set_cookie(COOKIE, &t, st.auth.session_secs, secure))),
        Err(_) => done(login_error("sso-invalide")),
    }
}

/// Échange le code contre un jeton signé, puis le vérifie entièrement.
async fn exchange(st: &AppState, o: &Oidc, code: &str, p: &Pending) -> Result<Value, String> {
    let d = discover(&st.http, o).await?;
    let redirect = callback_url(&st.cfg);
    let mut form = vec![("grant_type", "authorization_code"), ("code", code), ("redirect_uri", &redirect), ("code_verifier", &p.verifier)];
    let methods = &d.token_endpoint_auth_methods_supported;
    let basic = !o.client_secret.is_empty() && (methods.is_empty() || methods.iter().any(|m| m == "client_secret_basic"));
    if !basic {
        form.push(("client_id", &o.client_id));
        if !o.client_secret.is_empty() { form.push(("client_secret", &o.client_secret)); }
    }
    let mut req = st.http.post(&d.token_endpoint).header(header::ACCEPT, "application/json").form(&form);
    if basic { req = req.basic_auth(urlencoding::encode(&o.client_id), Some(urlencoding::encode(&o.client_secret))); }
    let r = req.send().await.map_err(|e| format!("échange du code : {e}"))?;
    if !r.status().is_success() { return Err(format!("échange du code refusé ({})", r.status())); }
    let tokens: Value = r.json().await.map_err(|e| format!("échange du code : {e}"))?;
    let id_token = tokens["id_token"].as_str().ok_or("aucun id_token reçu")?;
    let jwks: jsonwebtoken::jwk::JwkSet = {
        // Les clés d'un type inconnu sont ignorées au lieu de tout bloquer.
        let raw: Value = st.http.get(&d.jwks_uri).send().await.map_err(|e| format!("clés : {e}"))?.json().await.map_err(|e| format!("clés : {e}"))?;
        jsonwebtoken::jwk::JwkSet { keys: raw["keys"].as_array().cloned().unwrap_or_default().into_iter().filter_map(|k| serde_json::from_value(k).ok()).collect() }
    };
    let mut claims = verify_id_token(id_token, &jwks, o, &d.issuer, &p.nonce)?;
    // Certains fournisseurs ne mettent le nom et les groupes que dans userinfo.
    if claims.get(&o.groups_claim).is_none() || claims.get(&o.username_claim).is_none() {
        if let (Some(url), Some(at)) = (&d.userinfo_endpoint, tokens["access_token"].as_str()) {
            if let Ok(r) = st.http.get(url).bearer_auth(at).send().await {
                if let Ok(info) = r.json::<Value>().await {
                    if info["sub"] == claims["sub"] {
                        for k in [&o.groups_claim, &o.username_claim] {
                            if claims.get(k).is_none() { if let Some(v) = info.get(k) { claims[k.as_str()] = v.clone(); } }
                        }
                    }
                }
            }
        }
    }
    Ok(claims)
}

fn verify_id_token(jwt: &str, jwks: &jsonwebtoken::jwk::JwkSet, o: &Oidc, issuer: &str, nonce: &str) -> Result<Value, String> {
    use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
    let head = decode_header(jwt).map_err(|e| format!("jeton illisible : {e}"))?;
    let shared = matches!(head.alg, Algorithm::HS256 | Algorithm::HS384 | Algorithm::HS512);
    let keys: Vec<DecodingKey> = if shared {
        // Signature par secret partagé : seulement avec le secret du client, jamais avec une clé publique.
        if o.client_secret.is_empty() { return Err("jeton signé par secret, mais aucun secret configuré".into()); }
        vec![DecodingKey::from_secret(o.client_secret.as_bytes())]
    } else {
        jwks.keys.iter().filter(|k| head.kid.is_none() || k.common.key_id == head.kid).filter_map(|k| DecodingKey::from_jwk(k).ok()).collect()
    };
    let mut v = Validation::new(head.alg);
    v.set_audience(&[&o.client_id]);
    v.set_issuer(&[issuer]);
    v.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    let claims = keys.iter().find_map(|k| decode::<Value>(jwt, k, &v).ok()).ok_or("signature, émetteur, destinataire ou date invalide")?.claims;
    if claims["nonce"].as_str() != Some(nonce) { return Err("nonce invalide".into()); }
    if claims.get("azp").is_some_and(|a| a.as_str() != Some(&o.client_id)) { return Err("jeton destiné à une autre application".into()); }
    if claims["sub"].as_str().is_none_or(str::is_empty) { return Err("jeton sans sujet".into()); }
    Ok(claims)
}

fn has_group(claims: &Value, claim: &str, wanted: &str) -> bool {
    match &claims[claim] {
        Value::Array(a) => a.iter().any(|g| g.as_str() == Some(wanted)),
        Value::String(s) => s == wanted,
        _ => false,
    }
}

impl Auth {
    /// Retrouve ou crée le compte SSO. L'identité est `émetteur|sujet` : un nom identique
    /// à celui d'un compte local ne donne jamais accès à ce compte.
    async fn sso_account(&self, o: &Oidc, claims: &Value) -> Result<String, &'static str> {
        if !o.allowed_group.is_empty() && !has_group(claims, &o.groups_claim, &o.allowed_group) { return Err("sso-groupe"); }
        let id = format!("{}|{}", o.issuer.trim_end_matches('/'), claims["sub"].as_str().ok_or("sso-invalide")?);
        let by_group = (!o.admin_group.is_empty()).then(|| has_group(claims, &o.groups_claim, &o.admin_group));
        let mut g = self.lock_users().await;
        let mut next = g.0.clone();
        let existing = next.iter().find(|(_, u)| u.sso.as_deref() == Some(&id)).map(|(n, _)| n.clone());
        let name = match existing {
            Some(n) => n,
            None => {
                let raw = claims[&o.username_claim].as_str().or_else(|| claims["sub"].as_str()).unwrap_or("");
                let n = self.free_name(raw).map_err(|_| "sso-nom")?;
                if next.contains_key(&n) { return Err("sso-nom-pris"); }
                // Sans groupe configuré, la toute première personne connectée administre le serveur.
                let admin = next.is_empty() && by_group.is_none();
                next.insert(n.clone(), User { hash: None, admin, sso: Some(id), created: now_secs() });
                n
            }
        };
        if let (Some(a), Some(u)) = (by_group, next.get_mut(&name)) { u.admin = a; }
        self.save_users(&mut g, next).map_err(|_| "sso-invalide")?;
        Ok(name)
    }
}

/// Commandes d'entretien : `serveur reset-password <nom>`.
pub async fn cli(args: &[String]) -> Option<i32> {
    let first = args.first()?;
    if first != "reset-password" || args.len() != 2 {
        eprintln!("Usage : serveur reset-password <nom>");
        return Some(2);
    }
    let run = || -> Result<String, String> {
        let cfg = Config::from_env()?;
        let path = cfg.data_dir.join("users.json");
        let mut users: Users = read_file(&path).map_err(|e| e.to_string())?;
        let u = users.get_mut(&args[1].to_lowercase()).ok_or("compte introuvable")?;
        if u.sso.is_some() { return Err("ce compte se connecte par SSO".into()); }
        let pass = token()[..20].to_string();
        u.hash = Some(hash_password(&pass).map_err(|_| "calcul impossible")?);
        write_private_json(&path, &users).map_err(|_| "écriture impossible")?;
        Ok(pass)
    };
    Some(match run() {
        Ok(p) => { println!("Nouveau mot de passe provisoire / New temporary password : {p}\nChange-le dans Réglages après connexion. / Change it in Settings after signing in."); 0 }
        Err(e) => { eprintln!("Erreur / Error : {}", i18n::both(&e.to_string())); 1 }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jsonwebtoken::{encode, EncodingKey, Header};

    fn oidc() -> Oidc {
        Oidc { name: "SSO".into(), issuer: "https://id.example.org".into(), client_id: "musique".into(), client_secret: "secret-de-test".into(),
            scopes: "openid".into(), username_claim: "preferred_username".into(), groups_claim: "groups".into(), admin_group: String::new(), allowed_group: String::new() }
    }
    fn good_claims() -> Value {
        json!({ "iss": "https://id.example.org", "aud": "musique", "sub": "42", "nonce": "n", "exp": now_secs() + 60, "preferred_username": "Alice" })
    }
    fn sign(c: &Value, secret: &str) -> String { encode(&Header::default(), c, &EncodingKey::from_secret(secret.as_bytes())).unwrap() }
    fn verify(jwt: &str) -> Result<Value, String> {
        verify_id_token(jwt, &jsonwebtoken::jwk::JwkSet { keys: vec![] }, &oidc(), "https://id.example.org", "n")
    }

    #[test]
    fn setup_codes_are_random_and_tolerate_how_they_are_typed() {
        let (a, b) = (new_setup_code(), new_setup_code());
        assert!(a != b && a.len() == 14 && plain_code(&a).len() == 12);
        assert_eq!(plain_code(&format!(" {} ", a.to_lowercase().replace('-', " "))), plain_code(&a));
    }
    #[test]
    fn id_token_is_checked_on_every_field() {
        assert!(verify(&sign(&good_claims(), "secret-de-test")).is_ok());
        assert!(verify(&sign(&good_claims(), "autre")).is_err());
        for (k, v) in [("iss", json!("https://evil.example")), ("aud", json!("autre")), ("nonce", json!("x")), ("exp", json!(now_secs() - 3600)), ("azp", json!("autre")), ("sub", json!(""))] {
            let mut c = good_claims(); c[k] = v;
            assert!(verify(&sign(&c, "secret-de-test")).is_err(), "{k} aurait dû être refusé");
        }
        // alg=none
        let parts = [URL_SAFE_NO_PAD.encode(r#"{"alg":"none"}"#), URL_SAFE_NO_PAD.encode(good_claims().to_string()), String::new()].join(".");
        assert!(verify(&parts).is_err());
    }

    #[tokio::test]
    async fn sso_never_takes_over_a_local_account() {
        let a = Auth::for_tests();
        let local = User { hash: Some("x".into()), admin: true, sso: None, created: 0 };
        a.save_users(&mut *a.users.lock().await, BTreeMap::from([("alice".into(), local)])).unwrap();
        assert_eq!(a.sso_account(&oidc(), &good_claims()).await, Err("sso-nom-pris"));
        let mut c = good_claims(); c["preferred_username"] = json!("bob");
        assert_eq!(a.sso_account(&oidc(), &c).await.as_deref(), Ok("bob"));
        assert!(!a.lock_users().await.0["bob"].admin);
        // Même sujet, nom changé chez le fournisseur : même compte.
        c["preferred_username"] = json!("alice");
        assert_eq!(a.sso_account(&oidc(), &c).await.as_deref(), Ok("bob"));
        c["preferred_username"] = json!("app-service"); c["sub"] = json!("43");
        assert_eq!(a.sso_account(&oidc(), &c).await, Err("sso-nom"));
    }

    #[tokio::test]
    async fn sso_groups_control_access_and_admin() {
        let a = Auth::for_tests();
        let o = Oidc { allowed_group: "musique".into(), admin_group: "admins".into(), ..oidc() };
        let mut c = good_claims();
        assert_eq!(a.sso_account(&o, &c).await, Err("sso-groupe"));
        c["groups"] = json!(["musique", "admins"]);
        a.sso_account(&o, &c).await.unwrap();
        assert!(a.lock_users().await.0["alice"].admin);
        c["groups"] = json!(["musique", "admins-2"]);
        a.sso_account(&o, &c).await.unwrap();
        assert!(!a.lock_users().await.0["alice"].admin);
    }

    #[tokio::test]
    async fn sessions_store_no_token_and_die_with_the_account() {
        let a = Auth::for_tests();
        a.save_users(&mut *a.users.lock().await, BTreeMap::from([("alice".into(), User { hash: Some(hash_password("motdepasse").unwrap()), admin: false, sso: None, created: 0 })])).unwrap();
        assert!(a.verify("alice", "motdepasse").await);
        assert!(!a.verify("alice", "motdepassE").await && !a.verify("inconnu", "motdepasse").await);
        let t = a.open_session("alice").await.unwrap();
        assert!(!std::fs::read_to_string(&a.sessions_path).unwrap().contains(&t));
        let mut h = HeaderMap::new();
        h.insert("cookie", format!("autre=1; {COOKIE}={t}").parse().unwrap());
        assert_eq!(a.identify(&h).await, Some(("alice".into(), false)));
        a.save_users(&mut *a.users.lock().await, Users::new()).unwrap();
        assert_eq!(a.identify(&h).await, None);
    }

    #[test]
    fn mutations_must_come_from_the_same_site() {
        let mut cfg = Config::for_tests();
        let h = |pairs: &[(&'static str, &str)]| { let mut m = HeaderMap::new(); for (k, v) in pairs { m.insert(*k, v.parse().unwrap()); } m };
        assert!(same_origin(&h(&[("host", "192.0.2.5:4534"), ("origin", "http://192.0.2.5:4534")]), &cfg));
        assert!(same_origin(&h(&[("host", "musique.example.org"), ("origin", "https://musique.example.org")]), &cfg));
        assert!(!same_origin(&h(&[("host", "musique.example.org"), ("origin", "https://evil.example")]), &cfg));
        assert!(!same_origin(&h(&[("host", "a.example"), ("origin", "null")]), &cfg));
        assert!(!same_origin(&h(&[("host", "a.example"), ("sec-fetch-site", "cross-site")]), &cfg));
        cfg.public_url = Some("https://musique.example.org".parse().unwrap());
        assert!(same_origin(&h(&[("host", "musique:4534"), ("origin", "https://musique.example.org")]), &cfg));
    }

    #[test]
    fn names_are_normalised_and_restricted() {
        assert_eq!(valid_name(" Alice.B@example.org ").as_deref(), Some("alice.b@example.org"));
        for bad in ["", "-a", "a b", "a/b", "a..b", "é", "a\nb", &"x".repeat(65)] { assert!(valid_name(bad).is_none(), "{bad:?}"); }
    }
}
