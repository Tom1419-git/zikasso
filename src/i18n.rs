//! Français et anglais. L'interface existe dans les deux langues dès la fabrication (voir `build.rs`) ;
//! les messages du serveur sont traduits ici, juste avant l'envoi.
use crate::{get_username, share::save_error, write_private_json, AppState};
use axum::{body::{to_bytes, Body}, extract::State, http::{header, HeaderMap, HeaderValue}, response::{IntoResponse, Response}, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashMap, path::PathBuf, sync::OnceLock};
use tokio::sync::Mutex;

pub const COOKIE: &str = "app_lang";
/// Posé par le serveur seul, pour les pages : « en » ou « fr ».
pub const HEADER: &str = "x-app-lang";

/// Choix de chaque compte. Sans choix : cookie de l'appareil, puis langue du navigateur.
pub struct Store { path: PathBuf, users: Mutex<HashMap<String, String>> }
impl Store {
    pub fn open(path: PathBuf) -> Self {
        let users = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Store { path, users: Mutex::new(users) }
    }
    pub async fn choice(&self, user: &str) -> Option<String> { self.users.lock().await.get(user).cloned() }
    pub async fn english(&self, user: Option<&str>, h: &HeaderMap) -> bool {
        if let Some(u) = user { if let Some(l) = self.choice(u).await { return l == "en"; } }
        browser(h) == "en"
    }
    async fn set(&self, user: &str, lang: Option<&str>) -> Result<(), axum::http::StatusCode> {
        let mut g = self.users.lock().await;
        let mut next = g.clone();
        match lang { Some(l) => { next.insert(user.into(), l.into()); } None => { next.remove(user); } }
        write_private_json(&self.path, &next)?;
        *g = next;
        Ok(())
    }
    pub async fn forget(&self, user: &str) -> Result<(), axum::http::StatusCode> { self.set(user, None).await }
}

fn browser(h: &HeaderMap) -> &'static str {
    let text = |k| h.get(k).and_then(|v: &HeaderValue| v.to_str().ok()).unwrap_or("");
    for c in text(header::COOKIE).split(';') {
        match c.trim().strip_prefix(COOKIE).and_then(|c| c.strip_prefix('=')) { Some("en") => return "en", Some("fr") => return "fr", _ => {} }
    }
    let mut wanted: Vec<(f32, &str)> = text(header::ACCEPT_LANGUAGE).split(',').filter_map(|p| {
        let mut p = p.trim().split(';');
        let lang = p.next()?.split('-').next()?.trim();
        let q = p.find_map(|x| x.trim().strip_prefix("q=")).and_then(|q| q.parse().ok()).unwrap_or(1.0);
        (!lang.is_empty() && q > 0.0).then_some((q, lang))
    }).collect();
    wanted.sort_by(|a, b| b.0.total_cmp(&a.0));
    // Ni français ni anglais demandé : l'anglais est le plus partagé.
    for (_, l) in &wanted { if l.eq_ignore_ascii_case("fr") { return "fr"; } else if l.eq_ignore_ascii_case("en") { return "en"; } }
    if wanted.iter().any(|w| w.1 != "*") { "en" } else { "fr" }
}

#[derive(Deserialize)]
pub struct Choice { lang: String }
pub async fn choose(State(st): State<AppState>, headers: HeaderMap, Json(c): Json<Choice>) -> Response {
    let lang = match c.lang.as_str() { l @ ("fr" | "en") => Some(l), "auto" => None, _ => return axum::http::StatusCode::BAD_REQUEST.into_response() };
    if let Err(e) = st.langs.set(&get_username(&headers), lang).await { return save_error(e).into_response(); }
    let cookie = format!("{COOKIE}={}; Path=/; SameSite=Lax; Max-Age={}", lang.unwrap_or(""), if lang.is_some() { 31_536_000 } else { 0 });
    let mut r = Json(json!({ "ok": true })).into_response();
    r.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).expect("cookie valide"));
    r
}

struct Words { exact: HashMap<String, String>, forms: Vec<(Vec<String>, Vec<String>)> }
fn words() -> &'static Words {
    static W: OnceLock<Words> = OnceLock::new();
    W.get_or_init(|| {
        let v: Value = serde_json::from_str(include_str!("../langues/en.json")).expect("langues/en.json");
        let all: HashMap<String, String> = serde_json::from_value(v["serveur"].clone()).expect("langues/en.json : serveur");
        let cut = |s: &str| s.split("{}").map(String::from).collect::<Vec<_>>();
        let (forms, exact): (Vec<_>, Vec<_>) = all.into_iter().partition(|(k, _)| k.contains("{}"));
        let mut forms: Vec<_> = forms.iter().map(|(k, v)| (cut(k), cut(v))).collect();
        // La forme la plus précise d'abord.
        forms.sort_by_key(|(k, _)| std::cmp::Reverse(k.iter().map(String::len).sum::<usize>()));
        Words { exact: exact.into_iter().collect(), forms }
    })
}
/// Traduit un message connu ; un texte inconnu (titre, nom de playlist) reste tel quel.
pub fn english(text: &str) -> String { translate(text, 0) }
/// Pour le journal du serveur : les deux langues, puisque personne n'y a de préférence.
pub fn both(text: &str) -> String { let e = english(text); if e == text { e } else { format!("{text} / {e}") } }
fn translate(text: &str, depth: u8) -> String {
    let w = words();
    if let Some(t) = w.exact.get(text) { return t.clone(); }
    if depth > 3 { return text.into(); }
    for (from, to) in &w.forms {
        let Some(mut rest) = text.strip_prefix(from[0].as_str()) else { continue };
        let mut parts = Vec::new();
        for (i, sep) in from[1..].iter().enumerate() {
            let at = if i + 2 == from.len() { if rest.ends_with(sep.as_str()) { Some(rest.len() - sep.len()) } else { None } } else { rest.find(sep.as_str()) };
            let Some(at) = at else { break };
            parts.push(translate(&rest[..at], depth + 1));
            rest = &rest[at + sep.len()..];
        }
        if parts.len() + 1 != from.len() || !rest.is_empty() { continue; }
        let mut out = to[0].clone();
        for (p, t) in parts.iter().zip(&to[1..]) { out += p; out += t; }
        return out;
    }
    text.into()
}

/// Champs qui portent un texte du serveur, jamais un texte écrit par une personne.
fn walk(v: &mut Value) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(walk),
        Value::Object(o) => {
            let favorites = o.get("favorites") == Some(&Value::Bool(true));
            for (k, x) in o.iter_mut() {
                match x {
                    Value::String(s) if matches!(k.as_str(), "error" | "message" | "detail" | "role" | "description") || (favorites && k == "name") => *s = english(s),
                    Value::Array(_) | Value::Object(_) => walk(x),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}
/// Réponses de l'API qui contiennent de tels textes, en plus des erreurs.
fn speaks(path: &str) -> bool {
    ["/api/queue", "/api/admin/sources/test", "/api/profile", "/api/playlist", "/api/home", "/api/sources/search"].iter().any(|p| path.starts_with(p))
}
pub async fn answer(path: &str, r: Response) -> Response {
    let json = r.headers().get(header::CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"application/json"));
    if !json || !(r.status().is_client_error() || r.status().is_server_error() || speaks(path)) { return r; }
    let (mut head, body) = r.into_parts();
    let Ok(bytes) = to_bytes(body, 64 << 20).await else { return axum::http::StatusCode::BAD_GATEWAY.into_response() };
    let Ok(mut v) = serde_json::from_slice::<Value>(&bytes) else { return Response::from_parts(head, Body::from(bytes)) };
    walk(&mut v);
    head.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(head, Body::from(v.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn headers(cookie: &str, accept: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        if !cookie.is_empty() { h.insert(header::COOKIE, cookie.parse().unwrap()); }
        if !accept.is_empty() { h.insert(header::ACCEPT_LANGUAGE, accept.parse().unwrap()); }
        h
    }
    #[test]
    fn language_comes_from_the_device_then_the_browser() {
        for (c, a, want) in [("", "", "fr"), ("", "fr-CH,fr;q=0.9,en;q=0.8", "fr"), ("", "en-US,en;q=0.9,fr;q=0.8", "en"), ("", "de-CH,de;q=0.9", "en"), ("", "de,fr;q=0.5,en;q=0.4", "fr"),
            ("", "en;q=0.2,fr;q=0.7", "fr"), ("a=b; app_lang=en", "fr", "en"), ("app_lang=fr", "en", "fr"), ("app_lang=", "en", "en"), ("", "*", "fr")] { assert_eq!(browser(&headers(c, a)), want, "{c} | {a}"); }
    }
    #[test]
    fn messages_are_translated_and_names_left_alone() {
        assert_eq!(english("Compte introuvable."), "Account not found.");
        assert_eq!(english("Soulseek : 42%..."), "Soulseek: 42%...");
        assert_eq!(english("slskd répond par une erreur (500)."), "slskd answers with an error (500).");
        assert_eq!(english("Connexion réussie. Attention : slskd n'est pas connecté au réseau Soulseek. Remplis tes identifiants Soulseek dans slskd."), "Connected. Warning: slskd is not connected to the Soulseek network. Fill in your Soulseek login in slskd.");
        assert_eq!(english("Rejeté (rien trouvé (3))"), "Rejected (nothing found (3))");
        assert_eq!(english("Ma soirée d'été"), "Ma soirée d'été");
        let mut v = json!({ "playlists": [{ "name": "Favoris", "favorites": true }, { "name": "Favoris" }], "entry": [{ "title": "Introuvable" }], "detail": "Introuvable" });
        walk(&mut v);
        assert_eq!(v, json!({ "playlists": [{ "name": "Favourites", "favorites": true }, { "name": "Favoris" }], "entry": [{ "title": "Introuvable" }], "detail": "Not found" }));
    }
}
