//! Partage : playlists ouvertes à d'autres comptes, et liens avec date de fin.
//!
//! Navidrome garde chaque playlist privée. Pour une playlist partagée, le serveur agit au nom de
//! son propriétaire, après avoir vérifié ici le droit de la personne connectée.
use crate::{nav_identity::NavIdentityClient, personal_nav, upload_err, write_private_json, AppState};
use axum::{extract::{Path, State}, http::{header, HeaderMap, HeaderValue, StatusCode}, response::{IntoResponse, Redirect, Response}, Json};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, HashMap}, path::PathBuf, sync::Arc, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tokio::sync::Mutex;

const MAX_LINKS: usize = 200;
const MAX_SONGS: usize = 500;

#[derive(Clone, Serialize, Deserialize)]
struct Shared { owner: String, /** Compte, puis droit de modifier. */ members: BTreeMap<String, bool> }

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Target { Playlist { id: String }, Album { title: String, artist: String, songs: Vec<String> } }

#[derive(Clone, Serialize, Deserialize)]
struct Link { owner: String, target: Target, title: String, created: u64, expires: u64, /** Écoute possible sans compte. */ guest: bool }

#[derive(Clone, Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    playlists: BTreeMap<String, Shared>,
    #[serde(default)]
    links: BTreeMap<String, Link>,
    /// Réglage de l'administrateur, éteint au départ.
    #[serde(default)]
    guests: bool,
}

type Cached = (Instant, Arc<Vec<Value>>);
pub struct Store {
    path: PathBuf,
    data: Mutex<Data>,
    /// Une seule modification de playlist à la fois.
    pub edit: Mutex<()>,
    cache: Mutex<HashMap<String, Cached>>,
}

type Refusal = (StatusCode, Json<Value>);
fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
fn save_error(c: StatusCode) -> Refusal { upload_err(c, "Enregistrement impossible sur le serveur.") }
fn gone() -> Refusal { upload_err(StatusCode::NOT_FOUND, "Ce lien n'existe plus ou a expiré.") }

/// Droit d'une personne sur une playlist, et compte au nom duquel agir.
pub struct Access { pub nav: NavIdentityClient, pub actor: String, pub me: String, pub can_edit: bool }
impl Access {
    pub fn mine(&self) -> bool { self.actor == self.me }
}

impl Store {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let data = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("partages.json illisible : {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Data::default(),
            Err(e) => return Err(format!("partages.json : {e}")),
        };
        Ok(Store { path, data: Mutex::new(data), edit: Mutex::new(()), cache: Default::default() })
    }
    /// Applique un changement, l'écrit, puis seulement le rend visible.
    async fn change<T>(&self, f: impl FnOnce(&mut Data) -> Result<T, Refusal>) -> Result<T, Refusal> {
        let mut g = self.data.lock().await;
        let mut next = g.clone();
        let out = f(&mut next)?;
        next.links.retain(|_, l| l.expires > now());
        write_private_json(&self.path, &next).map_err(save_error)?;
        *g = next;
        self.cache.lock().await.clear();
        Ok(out)
    }
    async fn rights(&self, me: &str, id: &str) -> Option<(String, bool)> {
        self.data.lock().await.playlists.get(id).filter(|p| p.owner != me)
            .and_then(|p| p.members.get(me).map(|edit| (p.owner.clone(), *edit)))
    }
    pub async fn guests(&self) -> bool { self.data.lock().await.guests }
    /// Compte supprimé : ses playlists, ses liens et ses accès disparaissent.
    pub async fn forget(&self, user: &str) -> Result<(), StatusCode> {
        self.change(|d| {
            d.playlists.retain(|_, p| p.owner != user);
            for p in d.playlists.values_mut() { p.members.remove(user); }
            d.links.retain(|_, l| l.owner != user);
            Ok(())
        }).await.map_err(|e| e.0)
    }
    async fn drop_playlist(&self, id: &str) -> Result<(), Refusal> {
        self.change(|d| {
            d.playlists.remove(id);
            d.links.retain(|_, l| !matches!(&l.target, Target::Playlist { id: x } if x == id));
            Ok(())
        }).await
    }
    async fn link(&self, token: &str) -> Option<Link> {
        self.data.lock().await.links.get(token).filter(|l| l.expires > now()).cloned()
    }
    /// Un invité n'entre que si l'administrateur l'autorise encore et si ce lien le prévoit.
    async fn guest_link(&self, token: &str) -> Option<Link> {
        let d = self.data.lock().await;
        d.links.get(token).filter(|l| d.guests && l.guest && l.expires > now()).cloned()
    }
}

pub async fn access(st: &AppState, headers: &HeaderMap, id: &str) -> Result<Access, StatusCode> {
    let (nav, me) = personal_nav(st, headers).await?;
    let (actor, can_edit) = st.shares.rights(&me, id).await.unwrap_or_else(|| (me.clone(), true));
    Ok(Access { nav, actor, me, can_edit })
}

/// Complète la liste personnelle avec les playlists reçues, et marque celles qui sont prêtées.
pub async fn extend(st: &AppState, nav: &NavIdentityClient, me: &str, pls: &mut Vec<Value>) {
    let shared = st.shares.data.lock().await.playlists.clone();
    for pl in pls.iter_mut() {
        if let Some(p) = pl["id"].as_str().and_then(|id| shared.get(id)) { pl["sharedWith"] = p.members.len().into(); }
    }
    for (id, p) in &shared {
        let Some(edit) = p.members.get(me) else { continue };
        let Ok(mut r) = nav.call(&p.owner, "getPlaylist.view", &[("id".into(), id.clone())]).await else { continue };
        let mut pl = r["playlist"].take();
        let full = pl.clone();
        crate::set_playable_count(&mut pl, &full);
        if let Some(o) = pl.as_object_mut() { o.remove("entry"); }
        pl["sharedBy"] = p.owner.clone().into();
        pl["canEdit"] = (*edit).into();
        pls.push(pl);
    }
}

/// Précise, sur une playlist ouverte, qui la prête et ce qu'on peut y faire.
pub async fn describe(st: &AppState, a: &Access, id: &str, pl: &mut Value) {
    if !a.mine() { pl["sharedBy"] = a.actor.clone().into(); pl["canEdit"] = a.can_edit.into(); return; }
    if let Some(p) = st.shares.data.lock().await.playlists.get(id) { pl["sharedWith"] = p.members.len().into(); }
}

/// Suppression par le propriétaire, ou simple départ d'une personne invitée.
pub async fn left(st: &AppState, a: &Access, id: &str) -> Result<(), StatusCode> {
    if a.mine() { return st.shares.drop_playlist(id).await.map_err(|e| e.0); }
    st.shares.change(|d| { if let Some(p) = d.playlists.get_mut(id) { p.members.remove(&a.me); } Ok(()) }).await.map_err(|e| e.0)
}

// --- Playlists partagées entre comptes ----------------------------------------------------------

/// Seule la personne à qui appartient la playlist règle son partage.
async fn owned(st: &AppState, headers: &HeaderMap, id: &str) -> Result<(NavIdentityClient, String, Value), Refusal> {
    let a = access(st, headers, id).await.map_err(|c| upload_err(c, "Playlist inaccessible."))?;
    let mut r = a.nav.call(&a.actor, "getPlaylist.view", &[("id".into(), id.into())]).await.map_err(|_| upload_err(StatusCode::NOT_FOUND, "Playlist introuvable."))?;
    let pl = r["playlist"].take();
    if !a.mine() || pl["owner"].as_str() != Some(&a.me) { return Err(upload_err(StatusCode::FORBIDDEN, "Seule la personne qui a créé la playlist peut la partager.")); }
    Ok((a.nav, a.me, pl))
}

pub async fn members(State(st): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> Result<Json<Value>, Refusal> {
    let (_, me, _) = owned(&st, &headers, &id).await?;
    let now = st.shares.data.lock().await.playlists.get(&id).map(|p| p.members.clone()).unwrap_or_default();
    let people: Vec<Value> = st.auth.names().await.into_iter().filter(|n| *n != me)
        .map(|n| { let access = match now.get(&n) { None => "none", Some(false) => "read", Some(true) => "write" }; json!({ "name": n, "access": access }) }).collect();
    Ok(Json(json!({ "people": people })))
}

#[derive(Deserialize)]
pub struct Grant { user: String, access: String }

pub async fn grant(State(st): State<AppState>, headers: HeaderMap, Path(id): Path<String>, Json(g): Json<Grant>) -> Result<Json<Value>, Refusal> {
    let (_, me, _) = owned(&st, &headers, &id).await?;
    if g.user == me || !st.auth.names().await.contains(&g.user) { return Err(upload_err(StatusCode::BAD_REQUEST, "Compte introuvable.")); }
    let edit = match g.access.as_str() { "none" => None, "read" => Some(false), "write" => Some(true), _ => return Err(upload_err(StatusCode::BAD_REQUEST, "Droit inconnu.")) };
    st.shares.change(|d| {
        let p = d.playlists.entry(id.clone()).or_insert_with(|| Shared { owner: me, members: BTreeMap::new() });
        match edit { Some(e) => { p.members.insert(g.user, e); } None => { p.members.remove(&g.user); } }
        if p.members.is_empty() { d.playlists.remove(&id); }
        Ok(())
    }).await?;
    Ok(Json(json!({ "ok": true })))
}

// --- Liens --------------------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct NewLink { #[serde(flatten)] target: Target, days: u64, #[serde(default)] guest: bool }

pub async fn create(State(st): State<AppState>, headers: HeaderMap, Json(l): Json<NewLink>) -> Result<Json<Value>, Refusal> {
    if !(1..=365).contains(&l.days) { return Err(upload_err(StatusCode::BAD_REQUEST, "Choisis une durée entre 1 et 365 jours.")); }
    if l.guest && !st.shares.guests().await { return Err(upload_err(StatusCode::FORBIDDEN, "L'écoute sans compte est éteinte sur ce serveur.")); }
    let (owner, title) = match &l.target {
        Target::Playlist { id } => { let (_, me, pl) = owned(&st, &headers, id).await?; (me, pl["name"].as_str().unwrap_or("").to_string()) }
        Target::Album { title, artist, songs } => {
            if title.trim().is_empty() || title.len() > 500 || artist.len() > 500 || songs.is_empty() || songs.len() > MAX_SONGS || songs.iter().any(|s| s.is_empty() || s.len() > 100) {
                return Err(upload_err(StatusCode::BAD_REQUEST, "Cet album ne peut pas être partagé."));
            }
            (crate::get_username(&headers), title.trim().to_string())
        }
    };
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 24]>());
    let expires = now() + l.days * 86_400;
    st.shares.change(|d| {
        if d.links.values().filter(|x| x.owner == owner).count() >= MAX_LINKS { return Err(upload_err(StatusCode::CONFLICT, "Trop de liens ouverts : ferme d'abord les anciens.")); }
        d.links.insert(token.clone(), Link { owner, target: l.target, title, created: now(), expires, guest: l.guest });
        Ok(())
    }).await?;
    Ok(Json(json!({ "token": token, "expires": expires })))
}

pub async fn mine(State(st): State<AppState>, headers: HeaderMap) -> Json<Value> {
    let me = crate::get_username(&headers);
    let d = st.shares.data.lock().await;
    let mut links: Vec<_> = d.links.iter().filter(|(_, l)| l.owner == me && l.expires > now()).collect();
    links.sort_by_key(|(_, l)| std::cmp::Reverse(l.created));
    Json(json!({ "links": links.into_iter().map(|(t, l)| json!({ "token": t, "title": l.title, "expires": l.expires, "guest": l.guest && d.guests,
        "kind": if matches!(l.target, Target::Album { .. }) { "album" } else { "playlist" },
        "playlist": if let Target::Playlist { id } = &l.target { Some(id) } else { None } })).collect::<Vec<_>>() }))
}

pub async fn revoke(State(st): State<AppState>, headers: HeaderMap, Path(token): Path<String>) -> Result<Json<Value>, Refusal> {
    let (me, admin) = (crate::get_username(&headers), crate::is_admin(&headers));
    st.shares.change(|d| {
        if !d.links.get(&token).is_some_and(|l| l.owner == me || admin) { return Err(gone()); }
        d.links.remove(&token);
        Ok(())
    }).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Contenu actuel d'un lien, gardé une minute pour ne pas tout relire à chaque pochette.
async fn songs(st: &AppState, token: &str, l: &Link) -> Result<Arc<Vec<Value>>, Refusal> {
    if let Some((at, s)) = st.shares.cache.lock().await.get(token) { if at.elapsed() < Duration::from_secs(60) { return Ok(s.clone()); } }
    let nav = st.nav_identity.as_ref().ok_or_else(|| upload_err(StatusCode::SERVICE_UNAVAILABLE, "Navidrome ne répond pas."))?;
    let list = match &l.target {
        Target::Playlist { id } => {
            let mut r = nav.call(&l.owner, "getPlaylist.view", &[("id".into(), id.clone())]).await.map_err(|_| gone())?;
            match r["playlist"]["entry"].take() { Value::Array(a) => a, _ => Vec::new() }
        }
        Target::Album { songs, .. } => {
            let mut out = Vec::new();
            for id in songs { if let Ok(mut r) = nav.call(&l.owner, "getSong.view", &[("id".into(), id.clone())]).await { out.push(r["song"].take()); } }
            out
        }
    };
    let list = Arc::new(list);
    let mut c = st.shares.cache.lock().await;
    c.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(60));
    c.insert(token.into(), (Instant::now(), list.clone()));
    Ok(list)
}

/// Seules les informations utiles à l'écoute sortent : ni chemin de fichier, ni nom de compte.
fn card(l: &Link, songs: &[Value]) -> Value {
    let keep = |s: &Value| json!({ "id": s["id"], "title": s["title"], "artist": s["artist"], "album": s["album"], "duration": s["duration"] });
    json!({ "title": l.title, "expires": l.expires, "kind": if matches!(l.target, Target::Album { .. }) { "album" } else { "playlist" },
        "artist": if let Target::Album { artist, .. } = &l.target { Some(artist) } else { None }, "songs": songs.iter().map(keep).collect::<Vec<_>>() })
}

pub async fn open(State(st): State<AppState>, headers: HeaderMap, Path(token): Path<String>) -> Result<Json<Value>, Refusal> {
    let l = st.shares.link(&token).await.ok_or_else(gone)?;
    let mut c = card(&l, &songs(&st, &token, &l).await?);
    c["mine"] = (l.owner == crate::get_username(&headers)).into();
    c["by"] = l.owner.into();
    Ok(Json(c))
}

/// « Ajouter à mon profil » : une copie personnelle, indépendante de l'original.
pub async fn keep(State(st): State<AppState>, headers: HeaderMap, Path(token): Path<String>) -> Result<Json<Value>, Refusal> {
    let l = st.shares.link(&token).await.ok_or_else(gone)?;
    let list = songs(&st, &token, &l).await?;
    let failed = |c| upload_err(c, "La playlist n'a pas pu être ajoutée.");
    let (nav, me) = personal_nav(&st, &headers).await.map_err(failed)?;
    let mut params = vec![("name".to_string(), l.title.clone())];
    params.extend(list.iter().filter_map(|s| s["id"].as_str()).map(|id| ("songId".to_string(), id.to_string())));
    let r = nav.call(&me, "createPlaylist.view", &params).await.map_err(failed)?;
    Ok(Json(json!({ "id": r["playlist"]["id"], "name": l.title })))
}

// --- Invités sans compte ------------------------------------------------------------------------

/// Adresse donnée aux autres : application, page d'invité ou connexion selon la personne.
pub async fn landing(State(st): State<AppState>, headers: HeaderMap, Path(token): Path<String>) -> Response {
    if !token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') { return Redirect::to("/").into_response(); }
    if st.auth.identify(&headers).await.is_some() { return Redirect::to(&format!("/#partage/{token}")).into_response(); }
    if st.shares.guest_link(&token).await.is_none() { return Redirect::to(&format!("/login?suite={token}")).into_response(); }
    private(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], include_str!(concat!(env!("OUT_DIR"), "/invite.html"))).into_response())
}
fn private(mut r: Response) -> Response {
    r.headers_mut().insert("x-robots-tag", HeaderValue::from_static("noindex, nofollow"));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    r
}

pub async fn guest(State(st): State<AppState>, Path(token): Path<String>) -> Result<Response, Refusal> {
    let l = st.shares.guest_link(&token).await.ok_or_else(gone)?;
    Ok(private(Json(card(&l, &songs(&st, &token, &l).await?)).into_response()))
}
/// Un invité n'atteint que les titres du lien, jamais le reste de la bibliothèque.
async fn guest_song(st: &AppState, token: &str, id: &str) -> Result<(), StatusCode> {
    let l = st.shares.guest_link(token).await.ok_or(StatusCode::NOT_FOUND)?;
    let list = songs(st, token, &l).await.map_err(|e| e.0)?;
    if list.iter().any(|s| s["id"].as_str() == Some(id)) { Ok(()) } else { Err(StatusCode::NOT_FOUND) }
}
pub async fn guest_stream(State(st): State<AppState>, Path((token, id)): Path<(String, String)>, headers: HeaderMap) -> Result<Response, StatusCode> {
    guest_song(&st, &token, &id).await?;
    crate::api_stream(State(st), Path(id), headers).await.map(private)
}
pub async fn guest_art(State(st): State<AppState>, Path((token, id)): Path<(String, String)>) -> Result<Response, StatusCode> {
    guest_song(&st, &token, &id).await?;
    let mut r = crate::api_art(State(st), Path(id)).await.map(private)?;
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=600"));
    Ok(r)
}

#[derive(Deserialize)]
pub struct Guests { on: bool }
pub async fn set_guests(State(st): State<AppState>, headers: HeaderMap, Json(g): Json<Guests>) -> Result<Json<Value>, Refusal> {
    if !crate::is_admin(&headers) { return Err(upload_err(StatusCode::FORBIDDEN, "Réservé à l'administrateur.")); }
    st.shares.change(|d| { d.guests = g.on; Ok(()) }).await?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn link(owner: &str, expires: u64, guest: bool) -> Link {
        Link { owner: owner.into(), target: Target::Playlist { id: "p".into() }, title: "T".into(), created: 0, expires, guest }
    }
    fn store() -> Store {
        Store::open(std::env::temp_dir().join(format!("partages-{:x}.json", rand::random::<u64>()))).unwrap()
    }
    #[tokio::test]
    async fn links_expire_and_guests_need_both_permissions() {
        let s = store();
        s.change(|d| { d.links.insert("ouvert".into(), link("a", now() + 60, true)); d.links.insert("membres".into(), link("a", now() + 60, false)); Ok(()) }).await.unwrap();
        assert!(s.link("ouvert").await.is_some() && s.guest_link("ouvert").await.is_none(), "éteint au départ");
        s.change(|d| { d.guests = true; Ok(()) }).await.unwrap();
        assert!(s.guest_link("ouvert").await.is_some() && s.guest_link("membres").await.is_none());
        s.data.lock().await.links.get_mut("ouvert").unwrap().expires = now();
        assert!(s.link("ouvert").await.is_none() && s.guest_link("ouvert").await.is_none());
        let _ = std::fs::remove_file(&s.path);
    }
    #[tokio::test]
    async fn rights_follow_the_owner_and_vanish_with_accounts() {
        let s = store();
        s.change(|d| { d.playlists.insert("p".into(), Shared { owner: "a".into(), members: [("b".into(), true), ("c".into(), false)].into() }); d.links.insert("l".into(), link("a", now() + 60, false)); Ok(()) }).await.unwrap();
        assert_eq!(s.rights("b", "p").await, Some(("a".into(), true)));
        assert_eq!(s.rights("c", "p").await, Some(("a".into(), false)));
        assert_eq!((s.rights("a", "p").await, s.rights("d", "p").await), (None, None));
        s.forget("b").await.unwrap();
        assert!(s.rights("b", "p").await.is_none() && s.rights("c", "p").await.is_some());
        s.forget("a").await.unwrap();
        assert!(s.rights("c", "p").await.is_none() && s.link("l").await.is_none());
        assert!(Store::open(s.path.clone()).unwrap().data.lock().await.links.is_empty(), "relu depuis le disque");
        let _ = std::fs::remove_file(&s.path);
    }
    #[test]
    fn a_shared_card_hides_paths_and_accounts() {
        let c = card(&link("personne-privee", 1, true), &[json!({ "id": "1", "title": "T", "path": "/music/secret.flac", "username": "x" })]).to_string();
        assert!(!c.contains("secret") && !c.contains("personne-privee") && !c.contains("username"));
    }
}
