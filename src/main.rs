mod nav_identity;
mod i18n;
mod mix;
mod radio;
mod recap;
mod safe_fetch;
mod requests;
mod upload;
mod config;
mod favorites;
mod settings;
mod share;
mod torrents;
/// Présentation du serveur auprès des services publics (catalogue, paroles, pochettes).
pub const USER_AGENT: &str = concat!(env!("APP_SLUG"), "/", env!("CARGO_PKG_VERSION"));

mod auth;
mod sources;

use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    middleware,
    Json, Router,
};
use base64::Engine;
use futures_util::TryStreamExt;
use rand::Rng;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::Read,
    path::{Path as StdPath, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{Mutex, RwLock};

#[derive(Clone)]
struct AppState {
    http: reqwest::Client,
    cfg: Arc<config::Config>,
    sources: Arc<settings::Store>,
    auth: Arc<auth::Auth>,
    nav_identity: Option<nav_identity::NavIdentityClient>,
    abs_token: Arc<RwLock<Option<(String, u64)>>>,
    slskd_token: Arc<RwLock<Option<(String, u64)>>>,
    data_dir: PathBuf,
    music_dir: PathBuf,
    queue: Arc<Mutex<VecDeque<QueueItem>>>,
    current_item: Arc<RwLock<Option<QueueItem>>>,
    in_flight: Arc<Mutex<Vec<QueueItem>>>,
    history: Arc<RwLock<Vec<QueueItem>>>,
    devices: Arc<RwLock<HashMap<(String, String), DeviceEntry>>>,
    known_users: Arc<Mutex<HashSet<String>>>,
    request_journal: Option<Arc<requests::Journal>>,
    enqueue_guard: Arc<Mutex<()>>,
    playlist_meta_lock: Arc<Mutex<()>>,
    stats_lock: Arc<Mutex<()>>,
    uploads: Arc<upload::UploadGuard>,
    shares: Arc<share::Store>,
    langs: Arc<i18n::Store>,
}

#[derive(Clone, Serialize, Deserialize)]
struct RemoteCommand {
    action: String,
    song_id: Option<String>,
    queue_ids: Option<Vec<String>>,
    position: Option<f64>,
    volume: Option<f64>,
}

#[derive(Clone, Serialize, Deserialize)]
struct DeviceEntry {
    id: String,
    name: String,
    platform: String,
    current_title: String,
    current_artist: String,
    is_playing: bool,
    last_seen: u64,
    #[serde(skip)]
    pending: Vec<RemoteCommand>,
}

#[derive(Clone, Serialize, Deserialize)]
struct TrackMeta {
    album: String,
    cover_file: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct PlaylistMeta {
    navidrome_id: String,
    spotify_id: String,
    title: String,
    description: String,
    cover_file: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Default)]
struct PlayEntry {
    id: String,
    title: String,
    artist: String,
    duration: u64,
    ts: u64,
}

#[derive(Clone, Serialize, Deserialize, Default)]
struct UserStats {
    total_plays: u64,
    total_seconds: u64,
    recent: Vec<PlayEntry>,
    track_counts: HashMap<String, u64>,
    track_titles: HashMap<String, String>,
    #[serde(default)]
    years: std::collections::BTreeMap<String, recap::Year>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SlskCandidate {
    user: String,
    file: String,
    size: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct QueueItem {
    id: String,
    artist: String,
    title: String,
    playlist_id: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    requesters: Vec<String>,
    status: String,
    detail: String,
    slsk_user: Option<String>,
    slsk_file: Option<String>,
    slsk_size: Option<u64>,
    #[serde(default)]
    backups: Vec<SlskCandidate>,
    /// Étiquette posée sur le torrent dans qBittorrent, et empreinte du lien.
    #[serde(default)]
    torrent_tag: Option<String>,
    #[serde(default)]
    source_key: Option<String>,
    /// Nombre de relances automatiques déjà faites pour un titre introuvable.
    #[serde(default)]
    attempts: u32,
    /// Horodatage Unix (s) de la prochaine relance automatique ; 0 = à planifier.
    #[serde(default)]
    next_retry: u64,
    /// Début (Unix s) de l'attente d'indexation après téléchargement ; 0 = pas en attente.
    #[serde(default)]
    wait_since: u64,
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
}

#[derive(Deserialize)]
struct AlbumLookupQuery {
    artist: String,
    album: String,
}

#[derive(Deserialize)]
struct LyricsQuery {
    #[serde(default)]
    artist: String,
    #[serde(default)]
    title: String,
    duration: Option<f64>,
}

#[derive(Deserialize)]
struct FeedQuery {
    url: String,
}

#[derive(Deserialize)]
struct ImportUrlReq {
    url: String,
}

#[derive(Deserialize)]
struct CreatePlaylistReq {
    name: String,
    description: Option<String>,
    cover_data_url: Option<String>,
    song_ids: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct UpdatePlaylistReq {
    name: String,
    description: Option<String>,
    cover_data_url: Option<String>,
    song_ids: Vec<String>,
    /// Version affichée : évite d'effacer le changement d'une autre personne.
    #[serde(default)]
    seen: Option<String>,
}

#[derive(Deserialize)]
struct AddToPlaylistReq {
    song_id: Option<String>,
    song_ids: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct RemoveFromPlaylistReq {
    index: usize,
    /// Titre attendu à cette place, si la page l'indique.
    #[serde(default)]
    song_id: Option<String>,
}

#[derive(Deserialize)]
struct TextImportReq {
    name: String,
    text: String,
}

#[derive(Deserialize)]
struct QueueTrackInput {
    artist: String,
    title: String,
}

#[derive(Deserialize)]
struct QueueTracksReq {
    tracks: Vec<QueueTrackInput>,
}

#[derive(Deserialize)]
struct PodcastDownloadReq {
    podcast_title: String,
    episode_title: String,
    mp3_url: String,
    cover_url: Option<String>,
}

#[derive(Deserialize)]
struct PlayEventReq {
    id: String,
    title: String,
    artist: String,
    duration: Option<u64>,
}

#[derive(Deserialize)]
struct SlskSearchReq {
    query: String,
}

#[derive(Deserialize)]
struct SlskDownloadReq {
    username: String,
    filename: String,
    size: u64,
    artist: Option<String>,
    title: Option<String>,
}



#[derive(Deserialize)]
struct ResolveQuery {
    artist: Option<String>,
    title: Option<String>,
}

#[derive(Deserialize)]
struct DeviceHeartbeatReq {
    id: String,
    name: String,
    platform: String,
    current_title: Option<String>,
    current_artist: Option<String>,
    is_playing: Option<bool>,
}

#[derive(Deserialize)]
struct DeviceCommandReq {
    target_id: String,
    action: String,
    song_id: Option<String>,
    queue_ids: Option<Vec<String>>,
    position: Option<f64>,
    volume: Option<f64>,
}

#[derive(Serialize, Clone)]
struct ImportedTrack {
    title: String,
    artist: String,
    duration_ms: u64,
    spotify_uri: Option<String>,
}

#[derive(Serialize)]
struct ImportedPlaylistInfo {
    source: String,
    source_id: String,
    title: String,
    description: String,
    cover_url: String,
    tracks: Vec<ImportedTrack>,
}

fn norm(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    for c in lower.chars() {
        let mapped = match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'ø' | 'õ' => 'o',
            'ñ' => 'n',
            'ý' | 'ÿ' => 'y',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            _ if c.is_ascii_alphanumeric() || c == ' ' => c,
            _ => ' ',
        };
        out.push(mapped);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

// Compilées une seule fois : cette fonction est appelée des milliers de fois par page.
fn clean_title(t: &str) -> String {
    static RE1: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[].*?(remaster|anniversary|deluxe|explicit|feat\.|ft\.|version|mono|stereo|5\.1|hi-res|eac|flac|16b|24b|uden|immersion|cd\s*\d+|disc\s*\d+|disk\s*\d+|edition|ultradisc|\d{4}).*?[\)\]]").unwrap());
    let s1 = RE1.replace_all(t, "");
    static RE2: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"(?i)(?:\s*-\s*(?:remaster|20\d\d|19\d\d|cd\s*\d+|disc\s*\d+|disk\s*\d+).*|\s+(?:cd|disc|disk)\s*\d+.*)$").unwrap());
    RE2.replace_all(&s1, "").trim().to_string()
}

fn dedup_albums(raw: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    let mut order: Vec<(String, String)> = Vec::new();
    let mut groups: HashMap<(String, String), serde_json::Value> = HashMap::new();

    for a in raw {
        let artist_raw = a["artist"].as_str().unwrap_or("").trim();
        let name_raw = a["name"].as_str().unwrap_or("").trim();
        if name_raw.is_empty() {
            continue;
        }
        let primary_art = artist_raw.split(" with ").next().unwrap_or(artist_raw).trim();
        let cleaned_name = if norm(name_raw).split_whitespace().any(|w| w == "live") { name_raw.to_string() } else { clean_title(name_raw) };
        let display_cand = if cleaned_name.len() >= 2 { cleaned_name.as_str() } else { name_raw };
        let key = (norm(primary_art), norm(display_cand));

        let sc = a["songCount"].as_u64().unwrap_or(0);
        let has_cov = a.get("coverArt").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).is_some();

        if let Some(existing) = groups.get_mut(&key) {
            let prev_sc = existing["songCount"].as_u64().unwrap_or(0);
            existing["songCount"] = serde_json::json!(prev_sc + sc);

            let prev_has_cov = existing
                .get("coverArt")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .is_some();
            if !prev_has_cov && has_cov {
                existing["coverArt"] = a["coverArt"].clone();
            }

            let prev_name = existing["name"].as_str().unwrap_or("");
            if display_cand.len() < prev_name.len() && display_cand.len() >= 2 {
                existing["name"] = serde_json::json!(display_cand);
            }
        } else {
            let mut obj = a.clone();
            if display_cand.len() < name_raw.len() && display_cand.len() >= 2 {
                obj["name"] = serde_json::json!(display_cand);
            }
            order.push(key.clone());
            groups.insert(key, obj);
        }
    }

    order.into_iter().filter_map(|k| groups.remove(&k)).collect()
}

fn safe_filename(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
        .collect::<String>()
        .trim()
        .to_string()
}

fn hd_artwork(url: &str) -> String {
    url.replace("100x100bb", "600x600bb")
        .replace("60x60bb", "600x600bb")
}

fn get_username(headers: &HeaderMap) -> String {
    headers
        .get("remote-user")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
}

// Ces en-têtes sont posés par `auth::guard` à partir de la session. Ceux que le
// navigateur envoie sont supprimés avant : ils n'ont aucune valeur.
fn is_admin(headers: &HeaderMap) -> bool {
    !get_username(headers).is_empty()
        && headers.get_all("remote-groups").iter().filter_map(|v| v.to_str().ok()).any(|g| g == auth::ADMIN_GROUP)
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    #[test]
    fn missing_identity_or_group_never_grants_admin() {
        let mut h = HeaderMap::new();
        h.insert("remote-groups", auth::ADMIN_GROUP.parse().unwrap());
        assert!(!is_admin(&h));
        h.insert("remote-user", "alice".parse().unwrap());
        assert!(is_admin(&h));
        h.insert("remote-groups", format!("{}-extra", auth::ADMIN_GROUP).parse().unwrap());
        assert!(!is_admin(&h));
        h.remove("remote-groups");
        assert!(!is_admin(&h));
    }
    #[tokio::test]
    #[ignore = "requires public internet and a supplied public Spotify playlist"]
    async fn spotify_import_reads_existing_playlist() {
        let id = std::env::var("APP_SPOTIFY_TEST_ID").expect("test playlist required");
        assert!(id.chars().all(|c| c.is_ascii_alphanumeric()));
        let url = format!("https://open.spotify.com/playlist/{id}");
        let playlist = fetch_any_playlist(&reqwest::Client::new(), &url).await.unwrap();
        assert!(!playlist.tracks.is_empty());
    }
    #[test]
    fn playlist_import_rejects_untrusted_destinations() {
        assert!(playlist_service("https://open.spotify.com/playlist/abc").is_ok());
        assert!(playlist_service("https://music.apple.com/ch/playlist/test/pl.abc").is_ok());
        for s in ["http://open.spotify.com/playlist/abc", "https://open.spotify.com.example.org/playlist/abc", "https://music.apple.com@example.org/playlist/abc", "https://example.org/?music.apple.com/playlist/x"] {
            assert!(playlist_service(s).is_err());
        }
    }
}

fn load_track_meta(data_dir: &StdPath) -> HashMap<String, TrackMeta> {
    let p = data_dir.join("track_meta.json");
    if let Ok(txt) = fs::read_to_string(p) {
        if let Ok(map) = serde_json::from_str(&txt) {
            return map;
        }
    }
    HashMap::new()
}

fn read_json_map<T: serde::de::DeserializeOwned + Default>(path: &StdPath) -> Result<T, StatusCode> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(_) => Err(StatusCode::INTERNAL_SERVER_ERROR),
    }
}
fn write_private_json<T: Serialize>(path: &StdPath, value: &T) -> Result<(), StatusCode> {
    use std::io::Write;
    let data = serde_json::to_vec(value).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let dir = path.parent().ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    let tmp = dir.join(format!(".app-{:016x}.tmp", rand::random::<u64>()));
    let result = (|| -> std::io::Result<()> {
        let mut options = fs::OpenOptions::new(); options.write(true).create_new(true);
        #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
        let mut file = options.open(&tmp)?; file.write_all(&data)?; file.sync_all()?;
        fs::rename(&tmp, path)?; fs::File::open(dir)?.sync_all()?; Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(tmp); }
    result.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}
fn load_playlists_meta(data_dir: &StdPath) -> Result<HashMap<String, PlaylistMeta>, StatusCode> {
    read_json_map(&data_dir.join("playlists.json"))
}
fn save_playlists_meta(data_dir: &StdPath, map: &HashMap<String, PlaylistMeta>) -> Result<(), StatusCode> {
    write_private_json(&data_dir.join("playlists.json"), map)
}
fn load_all_stats(data_dir: &StdPath) -> Result<HashMap<String, UserStats>, StatusCode> {
    read_json_map(&data_dir.join("stats.json"))
}
fn save_all_stats(data_dir: &StdPath, map: &HashMap<String, UserStats>) -> Result<(), StatusCode> {
    write_private_json(&data_dir.join("stats.json"), map)
}

fn load_queue_disk(data_dir: &StdPath) -> Result<VecDeque<QueueItem>, StatusCode> {
    read_json_map(&data_dir.join("queue.json"))
}
fn save_queue_disk(data_dir: &StdPath, q: &VecDeque<QueueItem>) {
    if write_private_json(&data_dir.join("queue.json"), q).is_err() { eprintln!("Échec de sauvegarde de la file"); }
}
fn load_inflight_disk(data_dir: &StdPath) -> Result<Vec<QueueItem>, StatusCode> {
    read_json_map(&data_dir.join("inflight.json"))
}
fn save_inflight_disk(data_dir: &StdPath, v: &Vec<QueueItem>) {
    if write_private_json(&data_dir.join("inflight.json"), v).is_err() { eprintln!("Échec de sauvegarde des transferts"); }
}
fn load_history_disk(data_dir: &StdPath) -> Result<Vec<QueueItem>, StatusCode> {
    read_json_map(&data_dir.join("history.json"))
}
fn save_history_disk(data_dir: &StdPath, h: &[QueueItem]) {
    let slice = if h.len() > 200 { &h[h.len() - 200..] } else { h };
    if write_private_json(&data_dir.join("history.json"), &slice).is_err() { eprintln!("Échec de sauvegarde de l'historique"); }
}

fn sanitize_text_line(raw: &str) -> String {
    let no_ctrl: String = raw.chars().filter(|c| !c.is_control()).collect();
    let re_num = Regex::new(r"^\s*\d+[\.\)\-:]\s*").unwrap();
    let s1 = re_num.replace(&no_ctrl, "");
    let re_html = Regex::new(r"<[^>]*>").unwrap();
    re_html.replace_all(&s1, "").trim().to_string()
}

fn parse_text_tracks(text: &str) -> Vec<ImportedTrack> {
    let mut out = Vec::new();
    for line in text.lines().take(500) {
        let clean = sanitize_text_line(line);
        if clean.len() < 3 {
            continue;
        }
        let (artist, title) = if let Some((a, t)) = clean.split_once(" - ") {
            (a.trim().to_string(), t.trim().to_string())
        } else if let Some((a, t)) = clean.split_once(" — ") {
            (a.trim().to_string(), t.trim().to_string())
        } else if let Some((a, t)) = clean.split_once(" – ") {
            (a.trim().to_string(), t.trim().to_string())
        } else {
            ("".to_string(), clean)
        };
        if !title.is_empty() {
            out.push(ImportedTrack {
                title,
                artist,
                duration_ms: 0,
                spotify_uri: None,
            });
        }
    }
    out
}

fn save_data_url_cover(data_dir: &StdPath, prefix: &str, data_url: &str) -> Option<String> {
    let b64 = data_url.split_once(";base64,").map(|x| x.1)?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    if bytes.len() < 100 || bytes.len() > 5_000_000 {
        return None;
    }
    let _ = fs::create_dir_all(data_dir.join("covers"));
    let fname = format!("{}-{}.jpg", prefix, rand::thread_rng().gen::<u32>());
    fs::write(data_dir.join("covers").join(&fname), &bytes).ok()?;
    Some(fname)
}

const TOKEN_TTL_SECS: u64 = 3600;

async fn get_abs_token(state: &AppState) -> Option<String> {
    let src = state.sources.get();
    let c = &src.audiobookshelf;
    if !c.enabled() { return None; }
    if !c.api_key.is_empty() { return Some(c.api_key.clone()); }
    if let Some((t, at)) = state.abs_token.read().await.clone() {
        if now_secs().saturating_sub(at) < TOKEN_TTL_SECS { return Some(t); }
    }
    let resp = state.http.post(format!("{}/login", c.url))
        .json(&serde_json::json!({"username": c.user, "password": c.pass}))
        .send().await.ok()?;
    let json: serde_json::Value = resp.json().await.ok()?;
    let tok = json["user"]["accessToken"].as_str().or_else(|| json["user"]["token"].as_str())?.to_string();
    *state.abs_token.write().await = Some((tok.clone(), now_secs()));
    Some(tok)
}

/// Jeton slskd, ou clé d'API préfixée par `key:` (voir `SlskAuth`).
async fn get_slskd_token(state: &AppState) -> Option<String> {
    let src = state.sources.get();
    let c = &src.slskd;
    if !c.enabled() { return None; }
    if !c.api_key.is_empty() { return Some(format!("key:{}", c.api_key)); }
    if let Some((t, at)) = state.slskd_token.read().await.clone() {
        if now_secs().saturating_sub(at) < TOKEN_TTL_SECS { return Some(t); }
    }
    let resp = state.http.post(format!("{}/api/v0/session", c.url))
        .json(&serde_json::json!({"username": c.user, "password": c.pass}))
        .send().await.ok()?;
    let json: serde_json::Value = resp.json().await.ok()?;
    let tok = json["token"].as_str()?.to_string();
    *state.slskd_token.write().await = Some((tok.clone(), now_secs()));
    Some(tok)
}

trait SlskAuth { fn slsk_auth(self, tok: &str) -> Self; }
impl SlskAuth for reqwest::RequestBuilder {
    fn slsk_auth(self, tok: &str) -> Self {
        match tok.strip_prefix("key:") { Some(k) => self.header("X-API-Key", k), None => self.bearer_auth(tok) }
    }
}

/// Lecture de la bibliothèque commune, avec le compte de service.
async fn subsonic_get(state: &AppState, endpoint: &str, extra: &[(&str, &str)]) -> Result<serde_json::Value, StatusCode> {
    let nav = state.nav_identity.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let params: Vec<(String, String)> = extra.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect();
    nav.call(&state.cfg.nav_service_user, endpoint, &params).await
}

// Exhaustive paging prevents a large library from appearing to lack an
// existing song merely because it fell beyond a fixed first page.
async fn all_library_songs(state: &AppState) -> Result<Vec<serde_json::Value>, StatusCode> {
    let mut songs = Vec::new();
    for page in 0..100usize {
        let offset = (page * 500).to_string();
        let res = subsonic_get(state, "search3.view", &[("query", ""), ("artistCount", "0"), ("albumCount", "0"), ("songCount", "500"), ("songOffset", &offset)]).await?;
        if res["status"] != "ok" { return Err(StatusCode::BAD_GATEWAY); }
        let entries = res["searchResult3"]["song"].as_array().cloned().unwrap_or_default();
        let len = entries.len(); songs.extend(entries);
        if len < 500 { return Ok(songs); }
    }
    Err(StatusCode::PAYLOAD_TOO_LARGE)
}
fn match_local_exact(songs: &[serde_json::Value], artist: &str, title: &str) -> Option<String> {
    if artist.trim().is_empty() || title.trim().is_empty() { return None; }
    let key = requests::key(artist, title);
    songs.iter().find(|s| requests::key(s["artist"].as_str().unwrap_or(""), s["title"].as_str().unwrap_or("")) == key)
        .and_then(|s| s["id"].as_str()).map(str::to_owned)
}

const STOP_WORDS: &[&str] = &["the", "and", "of", "a", "an", "le", "la", "les", "de", "des", "du", "feat", "ft"];

/// Premier artiste crédité, normalisé (« The Score • Fitz », « A, B & C » -> premier).
fn primary_artist(artist: &str) -> String {
    let low = artist.to_lowercase();
    let mut cut = low.len();
    for sep in [",", "&", "•", " feat", " ft.", " x ", " with ", " vs", "/", ";"] {
        if let Some(p) = low.find(sep) { if p > 0 && p < cut { cut = p; } }
    }
    norm(&low[..cut]).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn significant_words(s: &str) -> Vec<String> {
    s.split_whitespace().filter(|w| w.len() >= 2 && !STOP_WORDS.contains(w)).map(str::to_owned).collect()
}

/// Correspondance tolérante : même titre une fois les mentions entre parenthèses
/// courantes retirées (feat., remaster...), et premier artiste présent dans l'artiste
/// de la bibliothèque. Ne confond pas un remix ou un live avec l'original.
fn match_local_loose(songs: &[serde_json::Value], artist: &str, title: &str) -> Option<String> {
    let t = norm(&clean_title(title)).split_whitespace().collect::<Vec<_>>().join(" ");
    let pa = primary_artist(artist);
    if t.is_empty() || pa.is_empty() { return None; }
    let strip = |x: &str| x.split_whitespace().filter(|w| !VARIANT_WORDS.contains(w) && *w != "version").collect::<Vec<_>>().join(" ");
    let t = strip(&t);
    songs.iter().find(|s| {
        let st = strip(&norm(&clean_title(s["title"].as_str().unwrap_or(""))));
        let sa = format!(" {} ", norm(s["artist"].as_str().unwrap_or("")).split_whitespace().collect::<Vec<_>>().join(" "));
        let lib_title = norm(s["title"].as_str().unwrap_or(""));
        st == t && sa.contains(&format!(" {} ", pa))
            && requested_variants(title).iter().all(|v| lib_title.split_whitespace().any(|w| w == v))
            && requested_variants(s["title"].as_str().unwrap_or("")).iter().all(|v| norm(title).split_whitespace().any(|w| w == v))
    }).and_then(|s| s["id"].as_str()).map(str::to_owned)
}

fn match_local_ready(songs: &[serde_json::Value], artist: &str, title: &str) -> Option<String> {
    match_local_exact(songs, artist, title).or_else(|| match_local_loose(songs, artist, title))
}

const VARIANT_WORDS: &[&str] = &["cover", "covers", "remix", "live", "karaoke", "instrumental", "slowed", "sped", "nightcore", "acoustic", "reverb", "8d", "edit", "bootleg", "mashup", "tribute"];

/// Mots de variante présents dans le titre demandé (« WASTE (Slowed Version) » -> slowed).
fn requested_variants(title: &str) -> Vec<String> {
    norm(title).split_whitespace().filter(|w| VARIANT_WORDS.contains(w)).map(str::to_owned).collect()
}

/// Filtre d'un fichier Soulseek : titre complet dans le nom du fichier, artiste dans
/// le chemin, pas de variante (reprise, remix, live...) non demandée.
fn slsk_file_matches(path: &str, artist: &str, title: &str) -> bool {
    let base = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let base = base.rsplit_once('.').map(|(b, _)| b).unwrap_or(base);
    let base_tokens: Vec<String> = norm(base).split_whitespace().map(str::to_owned).collect();
    let path_tokens: Vec<String> = norm(path).split_whitespace().map(str::to_owned).collect();
    let title_n = norm(&clean_title(title));
    let t_words: Vec<String> = title_n.split_whitespace().map(str::to_owned).collect();
    let a_words = significant_words(&primary_artist(artist));
    if t_words.is_empty() { return false; }
    if !t_words.iter().all(|w| base_tokens.contains(w)) { return false; }
    if !a_words.iter().all(|w| path_tokens.contains(w)) { return false; }
    let full_title = norm(title);
    if base_tokens.iter().chain(path_tokens.iter()).any(|w| VARIANT_WORDS.contains(&w.as_str()) && !full_title.split_whitespace().any(|x| x == w)) {
        return false;
    }
    // Variante demandée (slowed, remix...) : elle doit figurer dans le fichier.
    if !requested_variants(title).iter().all(|v| path_tokens.contains(v)) {
        return false;
    }
    let artist_all: Vec<String> = norm(artist).split_whitespace().map(str::to_owned).collect();
    let extra = base_tokens.iter().filter(|w| {
        !t_words.contains(w) && !artist_all.contains(w) && !w.chars().all(|c| c.is_ascii_digit())
            && !["flac", "mp3", "m4a", "web", "cd", "disc"].contains(&w.as_str())
    }).count();
    extra <= 4
}

/// Correspondance entre une fiche du catalogue et un titre de la bibliothèque.
/// Volontairement stricte : même titre complet et même artiste, jamais un mot commun
/// dans le chemin du fichier (« Time » ne doit pas ouvrir « Sometimes »).
fn match_local_song(songs: &[serde_json::Value], artist: &str, title: &str) -> Option<String> {
    match_local_ready(songs, artist, title)
}

fn same_artist(a: &str, b: &str) -> bool {
    let (a, b) = (norm(a), norm(b));
    if a.is_empty() || b.is_empty() { return false; }
    a == b || format!(" {} ", b).contains(&format!(" {} ", primary_artist(&a)))
        || format!(" {} ", a).contains(&format!(" {} ", primary_artist(&b)))
}

fn album_key(name: &str) -> String {
    let words = norm(name);
    let live = words.split_whitespace().any(|w| w == "live");
    let cleaned = norm(&clean_title(name));
    match (live, cleaned.is_empty()) {
        (true, _) | (_, true) => words,
        _ => cleaned,
    }
}

/// Un même morceau présent en plusieurs fichiers n'apparaît qu'une fois dans les listes :
/// on garde la version stéréo de meilleure définition.
fn dedup_songs(songs: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    let quality = |s: &serde_json::Value| {
        let n = |k: &str| s[k].as_u64().unwrap_or(0);
        (n("duration") > 1, n("channelCount") <= 2, n("bitDepth"), n("samplingRate"))
    };
    let mut place: HashMap<(String, String, String), usize> = HashMap::new();
    let mut out: Vec<serde_json::Value> = Vec::new();
    for s in songs {
        let key = (norm(s["artist"].as_str().unwrap_or("")), norm(s["title"].as_str().unwrap_or("")), album_key(s["album"].as_str().unwrap_or("")));
        match place.get(&key) {
            Some(&i) => if quality(&s) > quality(&out[i]) { out[i] = s; },
            None => { place.insert(key, out.len()); out.push(s); }
        }
    }
    out
}

/// Remplace le nombre de fichiers par le nombre de morceaux distincts de l'album.
fn fix_song_counts(albums: &mut [serde_json::Value], songs: &[serde_json::Value]) {
    for a in albums {
        let key = album_key(a["name"].as_str().unwrap_or(""));
        let artist = a["artist"].as_str().unwrap_or("").to_string();
        let n = songs.iter().filter(|s| album_key(s["album"].as_str().unwrap_or("")) == key
            && (same_artist(s["albumArtist"].as_str().or(s["displayAlbumArtist"].as_str()).unwrap_or(""), &artist) || same_artist(s["artist"].as_str().unwrap_or(""), &artist))).count();
        if n > 0 { a["songCount"] = serde_json::json!(n); }
    }
}

/// Page dans la langue choisie par `auth::guard`.
macro_rules! page {
    ($headers:expr, $file:literal) => {
        if $headers.get($crate::i18n::HEADER).is_some_and(|l| l == "en") { include_str!(concat!(env!("OUT_DIR"), "/en", $file)) } else { include_str!(concat!(env!("OUT_DIR"), $file)) }
    };
}
pub(crate) use page;

async fn index_html(headers: HeaderMap) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate"),
        ],
        page!(headers, "/index.html"),
    )
}

async fn logo_png() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "public, max-age=86400")],
        include_bytes!("../marque/logo.png").as_slice(),
    )
}

async fn logo_small_png() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "public, max-age=86400")],
        include_bytes!("../marque/logo-petit.png").as_slice(),
    )
}

async fn logo_mask_png() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "public, max-age=86400")],
        include_bytes!("../marque/logo-masque.png").as_slice(),
    )
}

async fn manifest_json(headers: HeaderMap) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "application/manifest+json"),
            (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate"),
        ],
        page!(headers, "/manifest.json"),
    )
}

async fn offline_js(headers: HeaderMap) -> impl IntoResponse {
    ([ (header::CONTENT_TYPE, "application/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate") ], page!(headers, "/offline.js"))
}

async fn ui_css() -> impl IntoResponse {
    ([ (header::CONTENT_TYPE, "text/css; charset=utf-8"), (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate") ], include_str!(concat!(env!("OUT_DIR"), "/ui.css")))
}

async fn favorites_cover() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "image/svg+xml"), (header::CACHE_CONTROL, "private, max-age=86400")], include_str!(concat!(env!("OUT_DIR"), "/favoris.svg")))
}

async fn ui_js(headers: HeaderMap) -> impl IntoResponse {
    ([ (header::CONTENT_TYPE, "application/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate") ], page!(headers, "/ui.js"))
}

async fn sw_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "application/javascript"),
            (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate"),
        ],
        include_str!(concat!(env!("OUT_DIR"), "/sw.js")),
    )
}

async fn personal_nav(state: &AppState, headers: &HeaderMap) -> Result<(nav_identity::NavIdentityClient, String), StatusCode> {
    let owner = get_username(headers);
    if owner.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let client = state.nav_identity.clone().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    client.provision(&owner).await?;
    Ok((client, owner))
}

// Journal registration and queue insertion share a lock, so simultaneous
// requests cannot schedule the same search twice.
async fn enqueue_personal(state: &AppState, items: Vec<QueueItem>) -> Result<usize, StatusCode> {
    let journal = state.request_journal.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let _guard = state.enqueue_guard.lock().await;
    let mut q = state.queue.lock().await;
    let mut added = 0;
    for item in items {
        let owner = item.owner.clone().ok_or(StatusCode::UNAUTHORIZED)?;
        let dest = requests::Destination { owner, playlist_id: item.playlist_id.clone() };
        let key = requests::key(&item.artist, &item.title);
        let reactivating = journal.snapshot().await.active.get(&key).map(|j| j.destinations.is_empty()).unwrap_or(false);
        let created = journal.insert(&item.artist, &item.title, dest).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if created {
            let already_running = if reactivating {
                q.iter().any(|x| requests::key(&x.artist,&x.title)==key)
                    || state.in_flight.lock().await.iter().any(|x| requests::key(&x.artist,&x.title)==key)
                    || state.current_item.read().await.as_ref().map(|x| requests::key(&x.artist,&x.title)==key).unwrap_or(false)
            } else { false };
            if !already_running { q.push_back(item); added += 1; }
        }
    }
    save_queue_disk(&state.data_dir, &q);
    Ok(added)
}

fn load_known_users(data_dir: &StdPath) -> HashSet<String> {
    let mut users: HashSet<String> = fs::read(data_dir.join("known_users.json"))
        .ok().and_then(|v| serde_json::from_slice(&v).ok()).unwrap_or_default();
    users.extend(load_all_stats(data_dir).unwrap_or_default().into_keys());
    users
}
async fn remember_user(state: &AppState, user: &str) -> Result<(), StatusCode> {
    let mut users = state.known_users.lock().await;
    if users.contains(user) { return Ok(()); }
    let mut next = users.clone();
    next.insert(user.to_owned());
    let data = serde_json::to_vec(&next).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let tmp = state.data_dir.join("known_users.json.tmp");
    fs::write(&tmp, data).and_then(|_| fs::rename(&tmp, state.data_dir.join("known_users.json")))
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    *users = next;
    Ok(())
}

/// Efface les traces d'un compte supprimé (statistiques, liste des membres).
async fn forget_user(state: &AppState, user: &str) -> Result<(), StatusCode> {
    {
        let _guard = state.stats_lock.lock().await;
        let mut all = load_all_stats(&state.data_dir)?;
        if all.remove(user).is_some() { save_all_stats(&state.data_dir, &all)?; }
    }
    state.shares.forget(user).await?;
    state.langs.forget(user).await?;
    let mut users = state.known_users.lock().await;
    let mut next = users.clone();
    if next.remove(user) { write_private_json(&state.data_dir.join("known_users.json"), &next)?; *users = next; }
    Ok(())
}

async fn api_me(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
    let u = get_username(&headers);
    if u.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    remember_user(&state, &u).await?;
    let mut features = state.sources.features();
    features["guests"] = state.shares.guests().await.into();
    Ok(Json(serde_json::json!({ "username": u, "isAdmin": is_admin(&headers), "language": state.langs.choice(&u).await, "features": features, "account": state.auth.account_kind(&u).await })))
}

/// Navidrome compte aussi les titres dont le fichier n'existe plus. On affiche ce qui est
/// vraiment écoutable, comme sur la page de la playlist, sans modifier la playlist.
async fn count_playable(nav: &nav_identity::NavIdentityClient, owner: &str, pls: &mut [serde_json::Value]) {
    for pl in pls {
        let Some(id) = pl["id"].as_str().map(str::to_owned) else { continue };
        let Ok(full) = nav.call(owner, "getPlaylist.view", &[("id".into(), id)]).await else { continue };
        set_playable_count(pl, &full["playlist"]);
    }
}

fn set_playable_count(pl: &mut serde_json::Value, full: &serde_json::Value) {
    if !full.is_object() { return; }
    let entries = full["entry"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    pl["songCount"] = serde_json::json!(entries.len());
    pl["duration"] = serde_json::json!(entries.iter().filter_map(|e| e["duration"].as_u64()).sum::<u64>());
}

async fn api_home(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
    let (nav, owner) = personal_nav(&state, &headers).await?;
    let pls_res = nav.call(&owner, "getPlaylists.view", &[]).await?;
    let meta = load_playlists_meta(&state.data_dir)?;
    let mut pls = pls_res["playlists"]["playlist"].as_array().cloned().unwrap_or_default();
    count_playable(&nav, &owner, &mut pls).await;
    share::extend(&state, &nav, &owner, &mut pls).await;
    for pl in &mut pls {
        if let Some(id) = pl["id"].as_str().map(|s| s.to_string()) {
            if let Some(m) = meta.get(&id) {
                pl["description"] = serde_json::json!(m.description);
                if m.cover_file.is_some() {
                    pl["customCover"] = serde_json::json!(format!("/api/playlist/{}/cover", urlencoding::encode(&id)));
                }
            }
        }
    }

    let albums_res = subsonic_get(&state, "getAlbumList2.view", &[("type", "alphabeticalByName"), ("size", "120")]).await.ok();
    let albums = dedup_albums(
        albums_res
            .as_ref()
            .and_then(|v| v["albumList2"]["album"].as_array())
            .cloned()
            .unwrap_or_default(),
    );

    let mut songs = dedup_songs(all_library_songs(&state).await.unwrap_or_default());
    songs.sort_by(|a, b| b["created"].as_str().unwrap_or("").cmp(a["created"].as_str().unwrap_or("")));
    let suggested = suggested_albums(&state, &songs).await;
    songs.truncate(30);
    let tmeta = load_track_meta(&state.data_dir);
    for s in &mut songs {
        if let Some(sid) = s["id"].as_str().map(|x| x.to_string()) {
            if let Some(tm) = tmeta.get(&sid) {
                s["album"] = serde_json::json!(tm.album);
                s["coverArt"] = serde_json::json!(sid);
            }
        }
    }

    let fav = favorites::songs(&nav, &owner).await?;
    pls.insert(0, favorites::card(&fav));
    Ok(Json(serde_json::json!({
        "favorites": favorites::ids(&fav),
        "playlists": pls,
        "albums": albums,
        "suggested": suggested,
        "songs": songs
    })))
}

/// « À découvrir » : d'autres albums d'un artiste tiré au hasard dans la bibliothèque.
async fn suggested_albums(state: &AppState, songs: &[serde_json::Value]) -> Vec<serde_json::Value> {
    if !state.cfg.external_metadata || songs.is_empty() { return Vec::new(); }
    let pick = rand::thread_rng().gen_range(0..songs.len());
    let artist = primary_display(songs[pick]["artist"].as_str().unwrap_or(""));
    if norm(&artist).is_empty() || norm(&artist).contains("unknown") { return Vec::new(); }
    let owned: HashSet<String> = songs.iter().map(|s| album_key(s["album"].as_str().unwrap_or(""))).collect();
    let url = format!("https://itunes.apple.com/search?term={}&entity=album&limit=20", urlencoding::encode(&artist));
    let Ok(Ok(r)) = tokio::time::timeout(Duration::from_secs(4), state.http.get(url).send()).await else { return Vec::new() };
    let Ok(v) = r.json::<serde_json::Value>().await else { return Vec::new() };
    v["results"].as_array().cloned().unwrap_or_default().iter()
        .filter(|a| same_artist(a["artistName"].as_str().unwrap_or(""), &artist)
            && !owned.contains(&album_key(a["collectionName"].as_str().unwrap_or(""))))
        .take(8)
        .map(|a| serde_json::json!({
            "id": a["collectionId"], "title": a["collectionName"], "artist": a["artistName"],
            "cover": hd_artwork(a["artworkUrl100"].as_str().unwrap_or("")),
            "year": a["releaseDate"].as_str().unwrap_or("").get(0..4).unwrap_or("")
        })).collect()
}

async fn api_personal_mix(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
    let user = get_username(&headers);
    if user.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let stats = load_all_stats(&state.data_dir)?.remove(&user).unwrap_or_default();
    let library = api_library_songs(State(state)).await?.0;
    let songs = library["songs"].as_array().cloned().unwrap_or_default();
    let recent: Vec<String> = stats.recent.iter().take(10).map(|p| p.id.clone()).collect();
    Ok(Json(serde_json::json!({ "songs": mix::select(&songs, &stats.track_counts, &recent, 50) })))
}

async fn api_albums(State(state): State<AppState>) -> Result<Json<serde_json::Value>, StatusCode> {
    let albums_res = subsonic_get(&state, "getAlbumList2.view", &[("type", "alphabeticalByName"), ("size", "500")]).await?;
    let mut albums = dedup_albums(albums_res["albumList2"]["album"].as_array().cloned().unwrap_or_default());
    if let Ok(songs) = all_library_songs(&state).await { fix_song_counts(&mut albums, &dedup_songs(songs)); }
    Ok(Json(serde_json::json!({ "albums": albums })))
}

async fn api_library_songs(State(state): State<AppState>) -> Result<Json<serde_json::Value>, StatusCode> {
    let mut songs = dedup_songs(all_library_songs(&state).await?);
    let tmeta = load_track_meta(&state.data_dir);
    for s in &mut songs {
        if let Some(sid) = s["id"].as_str().map(|x| x.to_string()) {
            if let Some(tm) = tmeta.get(&sid) {
                s["album"] = serde_json::json!(tm.album);
                s["coverArt"] = serde_json::json!(sid);
            }
        }
    }
    songs.sort_by(|a, b| {
        let ka = format!("{} {}", a["artist"].as_str().unwrap_or(""), a["title"].as_str().unwrap_or("")).to_lowercase();
        let kb = format!("{} {}", b["artist"].as_str().unwrap_or(""), b["title"].as_str().unwrap_or("")).to_lowercase();
        ka.cmp(&kb)
    });
    Ok(Json(serde_json::json!({ "songs": songs })))
}

async fn api_playlists_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreatePlaylistReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let name = sanitize_text_line(&req.name);
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let (nav, owner) = personal_nav(&state, &headers).await?;
    let mut params = vec![("name".into(), name.clone())];
    for sid in req.song_ids.unwrap_or_default() { params.push(("songId".into(), sid)); }
    let pl = nav.call(&owner, "createPlaylist.view", &params).await?["playlist"].clone();
    if let Some(nav_id) = pl["id"].as_str().map(|s| s.to_string()) {
        let cover_file = req
            .cover_data_url
            .as_deref()
            .and_then(|d| save_data_url_cover(&state.data_dir, &format!("pl-{}", nav_id), d));
        let desc = req.description.map(|d| sanitize_text_line(&d)).unwrap_or_default();
        if !desc.is_empty() || cover_file.is_some() {
            let _meta_guard = state.playlist_meta_lock.lock().await;
            let mut meta = load_playlists_meta(&state.data_dir)?;
            meta.insert(
                nav_id.clone(),
                PlaylistMeta {
                    navidrome_id: nav_id,
                    spotify_id: String::new(),
                    title: name,
                    description: desc,
                    cover_file,
                },
            );
            save_playlists_meta(&state.data_dir, &meta)?;
        }
    }
    Ok(Json(pl))
}

async fn api_playlist_update(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdatePlaylistReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let name = sanitize_text_line(&req.name);
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }

    let share::Access { nav, actor: owner, can_edit, .. } = share::access(&state, &headers, &id).await?;
    if !can_edit { return Err(StatusCode::FORBIDDEN); }
    let _edit = state.shares.edit.lock().await;
    let existing_playlist = nav.call(&owner, "getPlaylist.view", &[("id".into(), id.clone())]).await?;
    if req.seen.as_deref().is_some_and(|v| existing_playlist["playlist"]["changed"].as_str() != Some(v)) { return Err(StatusCode::CONFLICT); }
    // Ownership is enforced by Navidrome on every write, not inferred from visibility.
    if !req.song_ids.is_empty() {
        let mut params = vec![("playlistId".into(), id.clone()), ("name".into(), name.clone())];
        for sid in &req.song_ids { params.push(("songId".into(), sid.clone())); }
        nav.call(&owner, "createPlaylist.view", &params).await?;
        nav.call(&owner, "updatePlaylist.view", &[("playlistId".into(), id.clone()), ("name".into(), name.clone())]).await?;
    } else {
        let count = existing_playlist["playlist"]["entry"].as_array().map(|a| a.len()).unwrap_or(0);
        let mut params = vec![("playlistId".into(), id.clone()), ("name".into(), name.clone())];
        for idx in 0..count { params.push(("songIndexToRemove".into(), idx.to_string())); }
        nav.call(&owner, "updatePlaylist.view", &params).await?;
    }

    let _meta_guard = state.playlist_meta_lock.lock().await;
    let mut meta = load_playlists_meta(&state.data_dir)?;
    let existing = meta.get(&id).cloned();
    let new_cover = req
        .cover_data_url
        .as_deref()
        .and_then(|d| save_data_url_cover(&state.data_dir, &format!("pl-{}", id), d))
        .or_else(|| existing.as_ref().and_then(|e| e.cover_file.clone()));
    let desc = req
        .description
        .map(|d| sanitize_text_line(&d))
        .or_else(|| existing.as_ref().map(|e| e.description.clone()))
        .unwrap_or_default();

    meta.insert(
        id.clone(),
        PlaylistMeta {
            navidrome_id: id.clone(),
            spotify_id: existing.map(|e| e.spotify_id).unwrap_or_default(),
            title: name,
            description: desc,
            cover_file: new_cover,
        },
    );
    save_playlists_meta(&state.data_dir, &meta)?;
    let after = nav.call(&owner, "getPlaylist.view", &[("id".into(), id.clone())]).await?;

    Ok(Json(serde_json::json!({ "ok": true, "id": id, "changed": after["playlist"]["changed"] })))
}

async fn api_playlist_add(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<AddToPlaylistReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let share::Access { nav, actor: owner, can_edit, .. } = share::access(&state, &headers, &id).await?;
    if !can_edit { return Err(StatusCode::FORBIDDEN); }
    let _edit = state.shares.edit.lock().await;
    let mut ids = req.song_ids.unwrap_or_default();
    if let Some(s) = req.song_id {
        ids.push(s);
    }
    if ids.is_empty() {
        return Ok(Json(serde_json::json!({ "ok": true })));
    }
    if id == favorites::ID { return favorites::set(&nav, &owner, ids, true).await.map(Json); }
    let mut params = vec![("playlistId".into(), id)];
    for id in ids { params.push(("songIdToAdd".into(), id)); }
    Ok(Json(nav.call(&owner, "updatePlaylist.view", &params).await?))
}

async fn api_playlist_remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RemoveFromPlaylistReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let share::Access { nav, actor: owner, can_edit, .. } = share::access(&state, &headers, &id).await?;
    if !can_edit { return Err(StatusCode::FORBIDDEN); }
    let _edit = state.shares.edit.lock().await;
    if let Some(song) = &req.song_id {
        let now = nav.call(&owner, "getPlaylist.view", &[("id".into(), id.clone())]).await?;
        if now["playlist"]["entry"][req.index]["id"].as_str() != Some(song) { return Err(StatusCode::CONFLICT); }
    }
    let res = nav.call(&owner, "updatePlaylist.view", &[("playlistId".into(), id), ("songIndexToRemove".into(), req.index.to_string())]).await?;
    Ok(Json(res))
}

async fn api_playlist_delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let access = share::access(&state, &headers, &id).await?;
    if !access.mine() {
        share::left(&state, &access, &id).await?;
        return Ok(Json(serde_json::json!({ "ok": true })));
    }
    let res = access.nav.call(&access.actor, "deletePlaylist.view", &[("id".into(), id.clone())]).await?;
    share::left(&state, &access, &id).await?;
    let _meta_guard = state.playlist_meta_lock.lock().await;
    let mut meta = load_playlists_meta(&state.data_dir)?;
    meta.remove(&id);
    save_playlists_meta(&state.data_dir, &meta)?;
    Ok(Json(res))
}

async fn api_import_text_preview(Json(req): Json<TextImportReq>) -> Result<Json<serde_json::Value>, StatusCode> {
    if req.text.len() > 120_000 {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let tracks = parse_text_tracks(&req.text);
    Ok(Json(serde_json::json!({
        "source": "txt",
        "title": sanitize_text_line(&req.name),
        "description": format!("Liste importée ({} titres)", tracks.len()),
        "cover_url": "/logo.png",
        "tracks": tracks
    })))
}

async fn api_import_text_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<TextImportReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let (nav, owner) = personal_nav(&state, &headers).await?;

    if req.text.len() > 120_000 {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let title = sanitize_text_line(&req.name);
    let title = if title.is_empty() { "Nouvelle Playlist".to_string() } else { title };
    let tracks = parse_text_tracks(&req.text);
    if tracks.iter().any(|t| t.artist.trim().is_empty() || t.title.trim().is_empty()) { return Err(StatusCode::BAD_REQUEST); }

    let songs = all_library_songs(&state).await?;

    let mut matched_ids = Vec::new();
    let mut to_queue = Vec::new();
    for (idx, t) in tracks.iter().enumerate() {
        if let Some(id) = match_local_exact(&songs, &t.artist, &t.title) {
            matched_ids.push(id);
        } else {
            to_queue.push(QueueItem {
                id: format!("txt-{}-{}", rand::thread_rng().gen::<u32>(), idx + 1),
                artist: t.artist.clone(),
                title: t.title.clone(),
                playlist_id: None,
                owner: None,
                requesters: Vec::new(),
                status: "queued".into(),
                detail: "En attente (TXT)".into(),
                slsk_user: None,
                slsk_file: None,
                slsk_size: None,
                backups: Vec::new(), torrent_tag: None, source_key: None, attempts: 0, next_retry: 0, wait_since: 0,
            });
        }
    }

    let mut params = Vec::new();
    params.push(("name".into(), title.clone()));
    for sid in &matched_ids {
        params.push(("songId".into(), sid.clone()));
    }
    let cr_json = nav.call(&owner, "createPlaylist.view", &params).await?;
    let nav_id = cr_json["playlist"]["id"].as_str().unwrap_or("").to_string();

    for item in &mut to_queue {
        item.playlist_id = if nav_id.is_empty() { None } else { Some(nav_id.clone()) };
        item.owner = Some(owner.clone());
        item.requesters = vec![owner.clone()];
    }
    let missing = to_queue.len();
    let queued_count = if state.sources.downloads() { enqueue_personal(&state, to_queue).await? } else { 0 };

    Ok(Json(serde_json::json!({
        "navidrome_id": nav_id,
        "title": title,
        "total": tracks.len(),
        "matched": matched_ids.len(),
        "missing": missing,
        "queued": queued_count
    })))
}

async fn api_catalog_search(
    State(state): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let term = q.q.unwrap_or_default();
    if term.trim().is_empty() {
        return Ok(Json(serde_json::json!({ "artists": [], "albums": [], "tracks": [], "podcasts": [] })));
    }
    if !state.cfg.external_metadata { return local_search(&state, term.trim()).await; }
    let enc = urlencoding::encode(term.trim()).to_string();

    let (r_art, r_alb, r_trk, r_pod, songs_res) = tokio::join!(
        state.http.get(format!("https://itunes.apple.com/search?term={}&entity=musicArtist&limit=6", enc)).send(),
        state.http.get(format!("https://itunes.apple.com/search?term={}&entity=album&limit=10", enc)).send(),
        state.http.get(format!("https://itunes.apple.com/search?term={}&entity=song&limit=15", enc)).send(),
        state.http.get(format!("https://itunes.apple.com/search?term={}&entity=podcast&limit=8", enc)).send(),
        subsonic_get(&state, "search3.view", &[("query", ""), ("artistCount", "0"), ("albumCount", "0"), ("songCount", "1500")])
    );

    let local_songs = songs_res
        .ok()
        .and_then(|v| v["searchResult3"]["song"].as_array().cloned())
        .unwrap_or_default();

    let mut artists = Vec::new();
    if let Ok(resp) = r_art {
        if let Ok(v) = resp.json::<serde_json::Value>().await {
            for a in v["results"].as_array().cloned().unwrap_or_default() {
                artists.push(serde_json::json!({
                    "id": a["artistId"],
                    "name": a["artistName"],
                    "genre": a["primaryGenreName"]
                }));
            }
        }
    }

    let mut albums = Vec::new();
    if let Ok(resp) = r_alb {
        if let Ok(v) = resp.json::<serde_json::Value>().await {
            for a in v["results"].as_array().cloned().unwrap_or_default() {
                albums.push(serde_json::json!({
                    "id": a["collectionId"],
                    "title": a["collectionName"],
                    "artist": a["artistName"],
                    "cover": hd_artwork(a["artworkUrl100"].as_str().unwrap_or("")),
                    "year": a["releaseDate"].as_str().unwrap_or("").get(0..4).unwrap_or(""),
                    "trackCount": a["trackCount"]
                }));
            }
        }
    }

    let mut tracks = Vec::new();
    if let Ok(resp) = r_trk {
        if let Ok(v) = resp.json::<serde_json::Value>().await {
            for t in v["results"].as_array().cloned().unwrap_or_default() {
                let artist = t["artistName"].as_str().unwrap_or("");
                let title = t["trackName"].as_str().unwrap_or("");
                let local_id = match_local_song(&local_songs, artist, title);
                tracks.push(serde_json::json!({
                    "artist": artist,
                    "title": title,
                    "album": t["collectionName"],
                    "albumId": t["collectionId"],
                    "artistId": t["artistId"],
                    "duration": t["trackTimeMillis"].as_u64().unwrap_or(0) / 1000,
                    "cover": hd_artwork(t["artworkUrl100"].as_str().unwrap_or("")),
                    "localId": local_id
                }));
            }
        }
    }

    let mut podcasts = Vec::new();
    if let Ok(resp) = r_pod {
        if let Ok(v) = resp.json::<serde_json::Value>().await {
            for p in v["results"].as_array().cloned().unwrap_or_default() {
                podcasts.push(serde_json::json!({
                    "id": p["collectionId"],
                    "title": p["collectionName"],
                    "author": p["artistName"],
                    "cover": hd_artwork(p["artworkUrl600"].as_str().or(p["artworkUrl100"].as_str()).unwrap_or("")),
                    "feedUrl": p["feedUrl"],
                    "trackCount": p["trackCount"]
                }));
            }
        }
    }

    Ok(Json(serde_json::json!({
        "artists": artists,
        "albums": albums,
        "tracks": tracks,
        "podcasts": podcasts
    })))
}

/// Recherche dans la seule bibliothèque, quand les services externes sont coupés.
async fn local_search(state: &AppState, term: &str) -> Result<Json<serde_json::Value>, StatusCode> {
    let res = subsonic_get(state, "search3.view", &[("query", term), ("artistCount", "0"), ("albumCount", "0"), ("songCount", "40")]).await?;
    let songs = dedup_songs(res["searchResult3"]["song"].as_array().cloned().unwrap_or_default());
    let tracks: Vec<_> = songs.iter().enumerate().map(|(i, s)| local_track_json(s, i + 1)).collect();
    Ok(Json(serde_json::json!({ "artists": [], "albums": [], "tracks": tracks, "podcasts": [] })))
}

async fn api_catalog_artist(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if !state.cfg.external_metadata || id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) { return Err(StatusCode::NOT_FOUND); }
    let (r_alb, r_trk, songs_res) = tokio::join!(
        state.http.get(format!("https://itunes.apple.com/lookup?id={}&entity=album&limit=20", id)).send(),
        state.http.get(format!("https://itunes.apple.com/lookup?id={}&entity=song&limit=15", id)).send(),
        subsonic_get(&state, "search3.view", &[("query", ""), ("artistCount", "0"), ("albumCount", "0"), ("songCount", "1500")])
    );
    let local_songs = songs_res
        .ok()
        .and_then(|v| v["searchResult3"]["song"].as_array().cloned())
        .unwrap_or_default();

    let mut artist_info = serde_json::json!({});
    let mut albums = Vec::new();
    if let Ok(resp) = r_alb {
        if let Ok(v) = resp.json::<serde_json::Value>().await {
            for item in v["results"].as_array().cloned().unwrap_or_default() {
                if item["wrapperType"].as_str() == Some("artist") {
                    artist_info = item;
                } else if item["wrapperType"].as_str() == Some("collection") {
                    albums.push(serde_json::json!({
                        "id": item["collectionId"],
                        "title": item["collectionName"],
                        "artist": item["artistName"],
                        "cover": hd_artwork(item["artworkUrl100"].as_str().unwrap_or("")),
                        "year": item["releaseDate"].as_str().unwrap_or("").get(0..4).unwrap_or(""),
                        "trackCount": item["trackCount"]
                    }));
                }
            }
        }
    }

    let mut tracks = Vec::new();
    if let Ok(resp) = r_trk {
        if let Ok(v) = resp.json::<serde_json::Value>().await {
            for item in v["results"].as_array().cloned().unwrap_or_default() {
                if item["wrapperType"].as_str() == Some("track") {
                    let artist = item["artistName"].as_str().unwrap_or("");
                    let title = item["trackName"].as_str().unwrap_or("");
                    let local_id = match_local_song(&local_songs, artist, title);
                    tracks.push(serde_json::json!({
                        "artist": artist,
                        "title": title,
                        "album": item["collectionName"],
                        "albumId": item["collectionId"],
                        "duration": item["trackTimeMillis"].as_u64().unwrap_or(0) / 1000,
                        "cover": hd_artwork(item["artworkUrl100"].as_str().unwrap_or("")),
                        "localId": local_id
                    }));
                }
            }
        }
    }

    Ok(Json(serde_json::json!({
        "artist": {
            "id": artist_info["artistId"],
            "name": artist_info["artistName"],
            "genre": artist_info["primaryGenreName"]
        },
        "albums": albums,
        "tracks": tracks
    })))
}

async fn api_catalog_album(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if !state.cfg.external_metadata || id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) { return Err(StatusCode::NOT_FOUND); }
    let (r_alb, songs_res) = tokio::join!(
        state.http.get(format!("https://itunes.apple.com/lookup?id={}&entity=song", id)).send(),
        subsonic_get(&state, "search3.view", &[("query", ""), ("artistCount", "0"), ("albumCount", "0"), ("songCount", "1500")])
    );
    let local_songs = songs_res
        .ok()
        .and_then(|v| v["searchResult3"]["song"].as_array().cloned())
        .unwrap_or_default();

    let mut album_info = serde_json::json!({});
    let mut tracks = Vec::new();
    if let Ok(resp) = r_alb {
        if let Ok(v) = resp.json::<serde_json::Value>().await {
            for item in v["results"].as_array().cloned().unwrap_or_default() {
                if item["wrapperType"].as_str() == Some("collection") {
                    album_info = serde_json::json!({
                        "id": item["collectionId"],
                        "title": item["collectionName"],
                        "artist": item["artistName"],
                        "artistId": item["artistId"],
                        "cover": hd_artwork(item["artworkUrl100"].as_str().unwrap_or("")),
                        "year": item["releaseDate"].as_str().unwrap_or("").get(0..4).unwrap_or(""),
                        "genre": item["primaryGenreName"]
                    });
                } else if item["wrapperType"].as_str() == Some("track") {
                    let artist = item["artistName"].as_str().unwrap_or("");
                    let title = item["trackName"].as_str().unwrap_or("");
                    tracks.push(serde_json::json!({
                        "trackNumber": item["trackNumber"],
                        "artist": artist,
                        "title": title,
                        "duration": item["trackTimeMillis"].as_u64().unwrap_or(0) / 1000,
                        "cover": hd_artwork(item["artworkUrl100"].as_str().unwrap_or("")),
                        "localId": null
                    }));
                }
            }
        }
    }

    link_album_tracks(&mut tracks, &local_songs);
    Ok(Json(serde_json::json!({ "album": album_info, "tracks": tracks })))
}

/// Album du catalogue portant ce nom ET cet artiste. Sans correspondance sûre : None,
/// et la page affiche les titres locaux plutôt qu'un autre album.
fn pick_best_album(results: &[serde_json::Value], target_album: &str, target_artist: &str) -> Option<u64> {
    let wanted = album_key(target_album);
    let mut best: Option<(i32, u64)> = None;
    for r in results {
        let Some(cid) = r["collectionId"].as_u64() else { continue };
        if !same_artist(r["artistName"].as_str().unwrap_or(""), target_artist) { continue; }
        let raw = r["collectionName"].as_str().unwrap_or("");
        let name = raw.trim_end_matches(" - Single").trim_end_matches(" - EP");
        let mut sc = if norm(name) == norm(target_album) { 1000 } else if album_key(name) == wanted { 800 }
            else if format!("{} ", norm(name)).starts_with(&format!("{} ", wanted)) && wanted.len() >= 4 && !norm(name).contains(" live") { 400 } else { continue };
        let low = name.to_lowercase();
        for bad in ["live", "remaster", "anniversary", "deluxe", "edition"] {
            if low.contains(bad) && !target_album.to_lowercase().contains(bad) { sc -= 20; }
        }
        if raw.ends_with(" - Single") { sc -= 100; }
        if best.map(|b| sc > b.0).unwrap_or(true) { best = Some((sc, cid)); }
    }
    best.map(|b| b.1)
}

async fn local_album_tracks(state: &AppState, album: &str, artist: &str) -> Vec<serde_json::Value> {
    let wanted = album_key(album);
    let mut songs: Vec<_> = dedup_songs(all_library_songs(state).await.unwrap_or_default()).into_iter()
        .filter(|s| !wanted.is_empty() && album_key(s["album"].as_str().unwrap_or("")) == wanted)
        .collect();
    let by_artist: Vec<_> = songs.iter().filter(|s| same_artist(s["artist"].as_str().unwrap_or(""), artist)
        || same_artist(s["displayAlbumArtist"].as_str().unwrap_or(""), artist)).cloned().collect();
    if !by_artist.is_empty() { songs = by_artist; }
    songs.sort_by_key(|s| (s["discNumber"].as_u64().unwrap_or(1), s["track"].as_u64().unwrap_or(999)));
    songs
}

fn local_track_json(s: &serde_json::Value, position: usize) -> serde_json::Value {
    let sid = s["id"].as_str().unwrap_or("");
    serde_json::json!({
        "trackNumber": s["track"].as_u64().unwrap_or(position as u64), "discNumber": s["discNumber"].as_u64().unwrap_or(1),
        "artist": s["artist"], "title": s["title"], "album": s["album"], "duration": s["duration"].as_u64().unwrap_or(0),
        "cover": format!("/api/art/{}?v=7", sid), "localId": sid
    })
}

/// Relie chaque piste du catalogue à un fichier de l'album : une seule fois par fichier, et
/// à durée proche (« In the Flesh? » et « In the Flesh » sont deux morceaux différents).
fn link_album_tracks(tracks: &mut [serde_json::Value], local: &[serde_json::Value]) {
    let mut free: Vec<serde_json::Value> = local.to_vec();
    // Un lien déjà posé vers un de ces fichiers est refait : il ne peut pas servir deux fois.
    for t in tracks.iter_mut() {
        if local.iter().any(|s| s["id"] == t["localId"]) { t["localId"] = serde_json::Value::Null; }
    }
    for t in tracks.iter_mut() {
        let wanted = t["duration"].as_u64().unwrap_or(0);
        let close: Vec<serde_json::Value> = free.iter().filter(|s| {
            let d = s["duration"].as_u64().unwrap_or(0);
            wanted == 0 || d == 0 || d.abs_diff(wanted) <= 30
        }).cloned().collect();
        let Some(id) = match_local_ready(&close, t["artist"].as_str().unwrap_or(""), t["title"].as_str().unwrap_or("")) else { continue };
        free.retain(|s| s["id"].as_str() != Some(id.as_str()));
        t["localId"] = serde_json::json!(id);
    }
}

/// Fiche du catalogue complétée par la bibliothèque : le nom de l'album reste celui que
/// l'on a ouvert, et aucun titre possédé ne disparaît de la page.
async fn catalog_album_with_library(state: AppState, cid: u64, album: &str, local: &[serde_json::Value]) -> Option<Json<serde_json::Value>> {
    let mut page = api_catalog_album(State(state), Path(cid.to_string())).await.ok()?.0;
    if page["tracks"].as_array().is_none_or(|t| t.is_empty()) { return None; }
    page["album"]["title"] = serde_json::json!(album);
    if let Some(y) = local.iter().find_map(|s| s["year"].as_u64()) { page["album"]["year"] = serde_json::json!(y.to_string()); }
    let tracks = page["tracks"].as_array_mut()?;
    link_album_tracks(tracks, local);
    for (i, s) in local.iter().enumerate() {
        if !tracks.iter().any(|t| t["localId"] == s["id"]) { tracks.push(local_track_json(s, i + 1)); }
    }
    Some(Json(page))
}

async fn api_catalog_album_by_name(
    State(state): State<AppState>,
    Query(q): Query<AlbumLookupQuery>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let local = local_album_tracks(&state, &q.album, &q.artist).await;
    let lead = q.artist.split(" with ").next().unwrap_or(&q.artist).to_string();
    let get = |url: String| { let http = state.http.clone(); async move {
        match http.get(url).send().await { Ok(r) => r.json::<serde_json::Value>().await.unwrap_or_default(), Err(_) => serde_json::Value::Null }
    } };
    let term = urlencoding::encode(&format!("{} {}", lead, clean_title(&q.album))).to_string();
    let external = state.cfg.external_metadata;
    let mut found = if external { get(format!("https://itunes.apple.com/search?term={}&entity=album&limit=50", term)).await["results"].as_array()
        .and_then(|a| pick_best_album(a, &q.album, &lead)) } else { None };
    if external && found.is_none() {
        let artists = get(format!("https://itunes.apple.com/search?term={}&entity=musicArtist&limit=5", urlencoding::encode(&lead))).await;
        let id = artists["results"].as_array().and_then(|a| a.iter().find(|x| norm(x["artistName"].as_str().unwrap_or("")) == norm(&lead))).and_then(|x| x["artistId"].as_u64());
        if let Some(id) = id {
            found = get(format!("https://itunes.apple.com/lookup?id={}&entity=album&limit=200", id)).await["results"].as_array()
                .and_then(|a| pick_best_album(a, &q.album, &lead));
        }
    }
    if let Some(cid) = found {
        if let Some(page) = catalog_album_with_library(state.clone(), cid, &q.album, &local).await { return Ok(page); }
    }
    let Some(first) = local.first() else { return Err(StatusCode::NOT_FOUND) };
    let first_id = first["id"].as_str().unwrap_or("");
    Ok(Json(serde_json::json!({
        "album": {
            "id": first_id, "title": q.album, "artist": q.artist, "artistId": null,
            "cover": format!("/api/art/{}?v=7", first_id),
            "year": first["year"].as_u64().map(|y| y.to_string()).unwrap_or_default(), "genre": ""
        },
        "tracks": local.iter().enumerate().map(|(i, s)| local_track_json(s, i + 1)).collect::<Vec<_>>()
    })))
}

/// Paroles (LRCLIB), synchronisées si possible, gardées sur le disque.
async fn api_lyrics(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<LyricsQuery>) -> Result<Json<serde_json::Value>, StatusCode> {
    if get_username(&headers).is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let (artist, title) = (q.artist.trim(), q.title.trim());
    if artist.is_empty() || title.is_empty() || artist.len() > 300 || title.len() > 300 { return Err(StatusCode::BAD_REQUEST); }
    let dir = state.data_dir.join("lyrics");
    let file = dir.join(format!("{:x}.json", md5::compute(requests::key(artist, title))));
    if let Some(v) = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()) { return Ok(Json(v)); }
    if !state.cfg.external_metadata { return Ok(Json(pick_lyrics(&[], artist, title, 0.0))); }
    let resp = state.http.get("https://lrclib.net/api/search").header(header::USER_AGENT, crate::USER_AGENT)
        .query(&[("artist_name", primary_display(artist)), ("track_name", clean_title(title))])
        .send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    if !resp.status().is_success() { return Err(StatusCode::BAD_GATEWAY); }
    let list: Vec<serde_json::Value> = resp.json().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    let out = pick_lyrics(&list, artist, title, q.duration.unwrap_or(0.0));
    let _ = fs::create_dir_all(&dir);
    let _ = fs::write(&file, out.to_string());
    Ok(Json(out))
}

fn primary_display(artist: &str) -> String {
    artist.split([',', '&', ';', '•']).next().unwrap_or(artist).trim().to_string()
}

fn pick_lyrics(list: &[serde_json::Value], artist: &str, title: &str, duration: f64) -> serde_json::Value {
    let text = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    let best = list.iter().filter(|v| same_artist(&text(v, "artistName"), artist)
            && norm(&clean_title(&text(v, "trackName"))) == norm(&clean_title(title))
            && requested_variants(&text(v, "trackName")) == requested_variants(title))
        .filter(|v| duration <= 0.0 || (v["duration"].as_f64().unwrap_or(duration) - duration).abs() <= 12.0)
        .min_by_key(|v| {
            let gap = (v["duration"].as_f64().unwrap_or(duration) - duration).abs();
            // Un décalage de plus de 3 s rend la synchronisation fausse.
            (text(v, "syncedLyrics").is_empty() || (duration > 0.0 && gap > 3.0), (gap * 10.0) as u64)
        });
    match best {
        Some(v) => {
            let gap = (v["duration"].as_f64().unwrap_or(duration) - duration).abs();
            let synced = if duration <= 0.0 || gap <= 3.0 { text(v, "syncedLyrics") } else { String::new() };
            serde_json::json!({ "found": true, "synced": synced, "plain": text(v, "plainLyrics"), "instrumental": v["instrumental"].as_bool().unwrap_or(false) })
        }
        None => serde_json::json!({ "found": false, "synced": "", "plain": "", "instrumental": false }),
    }
}

async fn api_catalog_queue_tracks(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<QueueTracksReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let request_owner = get_username(&headers);
    if request_owner.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let mut pending = Vec::new();
    for t in req.tracks {
        pending.push(QueueItem {
            id: format!("cat-{}", rand::thread_rng().gen::<u32>()),
            artist: t.artist,
            title: t.title,
            playlist_id: None,
            owner: Some(request_owner.clone()),
            requesters: vec![request_owner.clone()],
            status: "queued".into(),
            detail: "En attente de recherche".into(),
            slsk_user: None,
            slsk_file: None,
            slsk_size: None,
            backups: Vec::new(), torrent_tag: None, source_key: None, attempts: 0, next_retry: 0, wait_since: 0,
        });
    }
    let count = enqueue_personal(&state, pending).await?;
    Ok(Json(serde_json::json!({ "queued": count })))
}

async fn api_podcast_feed(
    State(state): State<AppState>,
    Query(q): Query<FeedQuery>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let xml = String::from_utf8_lossy(&safe_fetch::bytes(&q.url, 2 * 1024 * 1024).await?).into_owned();

    let re_item = Regex::new(r"(?s)<item>(.*?)</item>").unwrap();
    let re_title = Regex::new(r"(?s)<title>(?:<!\[CDATA\[)?(.*?)(?:\]\]>)?</title>").unwrap();
    let re_date = Regex::new(r"(?s)<pubDate>(.*?)</pubDate>").unwrap();
    let re_dur = Regex::new(r"(?s)<itunes:duration>(.*?)</itunes:duration>").unwrap();
    let re_enc = Regex::new(r#"<enclosure[^>]+url="([^"]+)""#).unwrap();

    let mut abs_eps: Vec<(String, String, String)> = Vec::new();
    if let Some(tok) = get_abs_token(&state).await {
        if let Ok(libs) = state.http.get(format!("{}/api/libraries", state.sources.get().audiobookshelf.url)).bearer_auth(&tok).send().await {
            if let Ok(lv) = libs.json::<serde_json::Value>().await {
                for lib in lv["libraries"].as_array().cloned().unwrap_or_default() {
                    if let Some(lid) = lib["id"].as_str() {
                        if let Ok(items) = state.http.get(format!("{}/api/libraries/{}/items", state.sources.get().audiobookshelf.url, lid)).bearer_auth(&tok).send().await {
                            if let Ok(iv) = items.json::<serde_json::Value>().await {
                                for it in iv["results"].as_array().cloned().unwrap_or_default() {
                                    if let Some(iid) = it["id"].as_str() {
                                        if let Ok(fr) = state.http.get(format!("{}/api/items/{}?expanded=1", state.sources.get().audiobookshelf.url, iid)).bearer_auth(&tok).send().await {
                                            if let Ok(fv) = fr.json::<serde_json::Value>().await {
                                                for ep in fv["media"]["episodes"].as_array().cloned().unwrap_or_default() {
                                                    if let (Some(et), Some(ino)) = (ep["title"].as_str(), ep["audioFile"]["ino"].as_str()) {
                                                        abs_eps.push((norm(et), iid.to_string(), ino.to_string()));
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut episodes = Vec::new();
    for cap in re_item.captures_iter(&xml).take(60) {
        let block = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let title = re_title
            .captures(block)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string())
            .unwrap_or_default();
        let pub_date = re_date
            .captures(block)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string())
            .unwrap_or_default();
        let duration = re_dur
            .captures(block)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string())
            .unwrap_or_default();
        let mp3_url = re_enc
            .captures(block)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().replace("&amp;", "&"))
            .unwrap_or_default();
        if title.is_empty() || mp3_url.is_empty() {
            continue;
        }
        let tn = norm(&title);
        let dl = abs_eps.iter().find(|(et, _, _)| et == &tn || et.contains(&tn) || tn.contains(et));
        episodes.push(serde_json::json!({
            "title": title,
            "pubDate": pub_date,
            "duration": duration,
            "mp3Url": mp3_url,
            "downloaded": dl.is_some(),
            "absItemId": dl.map(|x| x.1.clone()),
            "absIno": dl.map(|x| x.2.clone())
        }));
    }

    Ok(Json(serde_json::json!({ "episodes": episodes })))
}

async fn api_podcast_download(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<PodcastDownloadReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let request_owner = get_username(&headers);
    if request_owner.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let st_clone = state.clone();
    let dir_name = safe_filename(&req.podcast_title);
    let file_name = format!("{}.mp3", safe_filename(&req.episode_title));
    let file_name_resp = file_name.clone();
    let mp3_url = req.mp3_url.clone();
    let cover_url = req.cover_url.clone();
    let ep_title_q = req.episode_title.clone();
    let pod_title_q = req.podcast_title.clone();

    let dl_id = format!("pod-{}", rand::thread_rng().gen::<u32>());
    {
        let mut inf = state.in_flight.lock().await;
        inf.push(QueueItem {
            id: dl_id.clone(),
            artist: pod_title_q.clone(),
            title: ep_title_q.clone(),
            playlist_id: None,
            owner: Some(request_owner.clone()),
            requesters: vec![request_owner.clone()],
            status: "downloading".into(),
            detail: "Téléchargement podcast MP3...".into(),
            slsk_user: None,
            slsk_file: None,
            slsk_size: None,
            backups: Vec::new(), torrent_tag: None, source_key: None, attempts: 0, next_retry: 0, wait_since: 0,
        });
        save_inflight_disk(&state.data_dir, &inf);
    }

    tokio::spawn(async move {
        let target_dir = st_clone.cfg.podcasts_dir.join(&dir_name);
        let mut ok_dl = false;
        if fs::create_dir_all(&target_dir).is_ok() {
            let target_file = target_dir.join(&file_name);
            if safe_fetch::file(&mp3_url, &target_file, 512 * 1024 * 1024).await.is_ok() {
                ok_dl = true;
                if let Some(cov) = cover_url {
                    let cov_path = target_dir.join("cover.jpg");
                    if !cov_path.exists() && !cov.is_empty() {
                        if let Ok(cb) = safe_fetch::bytes(&cov, 5 * 1024 * 1024).await {
                            use std::io::Write as _;
                            if let Ok(mut f) = fs::OpenOptions::new().write(true).create_new(true).open(cov_path) { let _ = f.write_all(&cb); }
                        }
                    }
                }
                            if let Some(tok) = get_abs_token(&st_clone).await {
                                if let Ok(libs) = st_clone.http.get(format!("{}/api/libraries", st_clone.sources.get().audiobookshelf.url)).bearer_auth(&tok).send().await {
                                    if let Ok(lv) = libs.json::<serde_json::Value>().await {
                                        for lib in lv["libraries"].as_array().cloned().unwrap_or_default() {
                                            if let Some(lid) = lib["id"].as_str() {
                                                let _ = st_clone.http.post(format!("{}/api/libraries/{}/scan", st_clone.sources.get().audiobookshelf.url, lid)).bearer_auth(&tok).send().await;
                                            }
                                        }
                                    }
                                }
                            }
            }
        }

        let mut inf = st_clone.in_flight.lock().await;
        if let Some(pos) = inf.iter().position(|x| x.id == dl_id) {
            let mut finished = inf.remove(pos);
            save_inflight_disk(&st_clone.data_dir, &inf);
            finished.status = if ok_dl { "done".into() } else { "failed".into() };
            finished.detail = if ok_dl { "Podcast téléchargé ✓".into() } else { "Échec téléchargement flux".into() };
            let mut h = st_clone.history.write().await;
            h.push(finished);
            save_history_disk(&st_clone.data_dir, &h);
        }
    });

    Ok(Json(serde_json::json!({ "ok": true, "file": file_name_resp })))
}

async fn api_profile(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
    let u = get_username(&headers);
    if u.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let all = load_all_stats(&state.data_dir)?;
    let st = all.get(&u).cloned().unwrap_or_default();
    let mut top: Vec<(String, u64)> = st
        .track_counts
        .iter()
        .map(|(k, v)| {
            let label = st.track_titles.get(k).cloned().unwrap_or_else(|| k.clone());
            (label, *v)
        })
        .collect();
    top.sort_by_key(|x| std::cmp::Reverse(x.1));
    top.truncate(8);

    Ok(Json(serde_json::json!({
        "username": u,
        "isAdmin": is_admin(&headers),
        "role": if is_admin(&headers) { "Administrateur" } else { "Membre" },
        "total_plays": st.total_plays,
        "total_seconds": st.total_seconds,
        "recent": st.recent,
        "top_tracks": top.into_iter().map(|(label, count)| serde_json::json!({"label": label, "count": count})).collect::<Vec<_>>()
    })))
}

async fn api_play_event(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<PlayEventReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let u = get_username(&headers);
    if u.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let _stats_guard = state.stats_lock.lock().await;
    let mut all = load_all_stats(&state.data_dir)?;
    let st = all.entry(u).or_default();
    st.total_plays += 1;
    let dur = req.duration.unwrap_or(0).min(86_400);
    st.total_seconds += dur;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    st.recent.insert(
        0,
        PlayEntry {
            id: req.id.clone(),
            title: req.title.clone(),
            artist: req.artist.clone(),
            duration: dur,
            ts,
        },
    );
    if st.recent.len() > 25 {
        st.recent.truncate(25);
    }
    *st.track_counts.entry(req.id.clone()).or_insert(0) += 1;
    st.track_titles
        .insert(req.id, format!("{} — {}", req.artist, req.title));
    save_all_stats(&state.data_dir, &all)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn api_admin_overview(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if !is_admin(&headers) {
        return Err(StatusCode::FORBIDDEN);
    }

    let pls = subsonic_get(&state, "getPlaylists.view", &[]).await.ok();
    let pl_count = pls
        .as_ref()
        .and_then(|v| v["playlists"]["playlist"].as_array())
        .map(|a| a.len())
        .unwrap_or(0);

    let songs_res = subsonic_get(
        &state,
        "search3.view",
        &[("query", ""), ("artistCount", "0"), ("albumCount", "0"), ("songCount", "2000")],
    )
    .await
    .ok();
    let song_count = songs_res
        .as_ref()
        .and_then(|v| v["searchResult3"]["song"].as_array())
        .map(|a| a.len())
        .unwrap_or(0);

    let slsk_ok = if let Some(tok) = get_slskd_token(&state).await {
        state
            .http
            .get(format!("{}/api/v0/server", state.sources.get().slskd.url))
            .slsk_auth(&tok)
            .send()
            .await
            .ok()
            .and_then(|r| if r.status().is_success() { Some(true) } else { None })
            .unwrap_or(false)
    } else {
        false
    };

    let src = state.sources.get();
    let torrents_ok = if !src.torrents() { None } else {
        let (p, q) = tokio::join!(torrents::test_prowlarr(&src.prowlarr), torrents::test_qbit(&src.qbittorrent, &state.cfg.torrents_dir));
        Some(p.is_ok() && q.is_ok())
    };
    let abs_ok = get_abs_token(&state).await.is_some();
    let stats = load_all_stats(&state.data_dir)?;
    let q_len = state.queue.lock().await.len() + state.in_flight.lock().await.len();

    Ok(Json(serde_json::json!({
        "library": {
            "songs": song_count,
            "playlists": pl_count,
            "queue_active": q_len
        },
        "services": {
            "navidrome": songs_res.is_some(),
            "audiobookshelf": if state.sources.get().audiobookshelf.enabled() { Some(abs_ok) } else { None },
            "slskd": if state.sources.get().slskd.enabled() { Some(slsk_ok) } else { None },
            "torrents": torrents_ok,
            "extra": state.cfg.source_command.is_some()
        },
        // Les totaux seulement : le détail des écoutes n'appartient qu'à chaque personne.
        "users": stats.iter().map(|(u, s)| (u.clone(), serde_json::json!({ "total_plays": s.total_plays, "total_seconds": s.total_seconds }))).collect::<serde_json::Map<_, _>>()
    })))
}

async fn api_admin_users(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
    if !is_admin(&headers) { return Err(StatusCode::FORBIDDEN); }
    let mut users: Vec<String> = state.known_users.lock().await.iter().cloned().collect();
    users.sort();
    Ok(Json(serde_json::json!({ "users": users })))
}
async fn api_admin_user_playlists(State(state): State<AppState>, headers: HeaderMap, Path(user): Path<String>) -> Result<Json<serde_json::Value>, StatusCode> {
    if !is_admin(&headers) { return Err(StatusCode::FORBIDDEN); }
    if !state.known_users.lock().await.contains(&user) { return Err(StatusCode::NOT_FOUND); }
    let nav = state.nav_identity.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    nav.provision(&user).await?;
    let result = nav.call(&user, "getPlaylists.view", &[]).await?;
    Ok(Json(serde_json::json!({ "playlists": result["playlists"]["playlist"].as_array().cloned().unwrap_or_default() })))
}
async fn api_admin_user_playlist(State(state): State<AppState>, headers: HeaderMap, Path((user, id)): Path<(String, String)>) -> Result<Json<serde_json::Value>, StatusCode> {
    if !is_admin(&headers) { return Err(StatusCode::FORBIDDEN); }
    if !state.known_users.lock().await.contains(&user) { return Err(StatusCode::NOT_FOUND); }
    let nav = state.nav_identity.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    nav.provision(&user).await?;
    let result = nav.call(&user, "getPlaylist.view", &[("id".into(), id)]).await?;
    Ok(Json(result["playlist"].clone()))
}

async fn api_admin_scan(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if !is_admin(&headers) {
        return Err(StatusCode::FORBIDDEN);
    }
    let res = subsonic_get(&state, "startScan.view", &[("fullScan", "true")]).await?;
    Ok(Json(res))
}

// ---------------------------------------------------------------------------
// Import de fichiers audio par les membres
// ---------------------------------------------------------------------------

fn upload_err(status: StatusCode, msg: &str) -> (StatusCode, Json<serde_json::Value>) {
    (status, Json(serde_json::json!({ "error": msg })))
}

fn today_index() -> u64 {
    now_secs() / 86400
}

async fn api_upload_quota(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
    let user = get_username(&headers);
    if user.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let (bytes, files) = state.uploads.remaining(&user, today_index());
    Ok(Json(serde_json::json!({
        "max_file_bytes": state.uploads.limits.max_file,
        "remaining_bytes": bytes,
        "remaining_files": files,
        "formats": ["mp3", "flac", "m4a"],
    })))
}

async fn trigger_scan_throttled(state: &AppState) {
    match state.uploads.scan_decision() {
        upload::ScanDecision::Now => {
            let _ = subsonic_get(state, "startScan.view", &[]).await;
        }
        upload::ScanDecision::After(wait) => {
            let st = state.clone();
            tokio::spawn(async move {
                tokio::time::sleep(wait + Duration::from_millis(500)).await;
                let _ = subsonic_get(&st, "startScan.view", &[]).await;
                st.uploads.scan_done();
            });
        }
        upload::ScanDecision::AlreadyPending => {}
    }
}

#[cfg(unix)]
fn set_mode(path: &StdPath, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}
#[cfg(not(unix))]
fn set_mode(_path: &StdPath, _mode: u32) {}

/// Corps brut = fichier ; nom client dans `X-Filename` (encodé en pourcentage).
/// Le type MIME et le nom ne sont jamais crus : extension en liste blanche ET octets magiques concordants.
async fn api_upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let user = get_username(&headers);
    if user.is_empty() { return Err(upload_err(StatusCode::UNAUTHORIZED, "Connexion requise.")); }
    // En-tête personnalisé : impossible à forger depuis un autre site sans préalable CORS.
    if headers.get("x-app-upload").and_then(|v| v.to_str().ok()) != Some("1") {
        return Err(upload_err(StatusCode::FORBIDDEN, "Requête refusée."));
    }
    let declared: u64 = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok())
        .ok_or_else(|| upload_err(StatusCode::LENGTH_REQUIRED, "Taille du fichier inconnue."))?;
    if declared < upload::MIN_FILE_BYTES {
        return Err(upload_err(StatusCode::BAD_REQUEST, "Fichier vide ou trop petit pour être de l'audio."));
    }
    let raw_name = headers.get("x-filename").and_then(|v| v.to_str().ok())
        .and_then(|v| urlencoding::decode(v).ok().map(|c| c.into_owned()))
        .ok_or_else(|| upload_err(StatusCode::BAD_REQUEST, "Nom de fichier manquant."))?;
    let (stem, ext) = upload::sanitize_filename(&raw_name).map_err(|e| upload_err(StatusCode::BAD_REQUEST, e.message()))?;
    let want = upload::Kind::from_ext(&ext).ok_or_else(|| upload_err(StatusCode::BAD_REQUEST, upload::NameError::BadExtension.message()))?;

    if let Err(e) = state.uploads.begin(&user, declared, today_index()) {
        let status = match e { upload::QuotaError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE, _ => StatusCode::TOO_MANY_REQUESTS };
        return Err(upload_err(status, e.message()));
    }
    let result = store_upload(&state, &user, &stem, &ext, want, declared, body).await;
    match result {
        Ok((rel, actual)) => {
            state.uploads.finish(&user, declared, actual, true);
            trigger_scan_throttled(&state).await;
            let (rb, rf) = state.uploads.remaining(&user, today_index());
            Ok(Json(serde_json::json!({ "ok": true, "path": rel, "bytes": actual, "remaining_bytes": rb, "remaining_files": rf })))
        }
        Err((status, msg)) => {
            state.uploads.finish(&user, declared, 0, false);
            Err(upload_err(status, msg))
        }
    }
}

async fn store_upload(
    state: &AppState,
    user: &str,
    stem: &str,
    ext: &str,
    want: upload::Kind,
    declared: u64,
    body: Body,
) -> Result<(String, u64), (StatusCode, &'static str)> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    const IO: (StatusCode, &str) = (StatusCode::INTERNAL_SERVER_ERROR, "Écriture impossible sur le serveur.");
    let udir_name = upload::user_dir_name(user);
    let root = state.music_dir.join("Uploads");
    let udir = root.join(&udir_name);
    // Défense en profondeur : le dossier final doit rester sous Uploads/.
    if udir.parent() != Some(root.as_path()) || udir_name.contains("..") { return Err(IO); }
    fs::create_dir_all(&udir).map_err(|_| IO)?;
    set_mode(&root, 0o755);
    set_mode(&udir, 0o755);
    if let Ok(rd) = fs::read_dir(&udir) {
        for e in rd.flatten() {
            if upload::is_stale_part(&e.path(), Duration::from_secs(3600)) { let _ = fs::remove_file(e.path()); }
        }
    }
    let part = udir.join(format!(".{:016x}.part", rand::thread_rng().gen::<u64>()));
    let res: Result<u64, (StatusCode, &'static str)> = async {
        let mut file: Option<tokio::fs::File> = None;
        let mut head: Vec<u8> = Vec::with_capacity(upload::SNIFF_LEN);
        let mut total: u64 = 0;
        let mut stream = body.into_data_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| (StatusCode::BAD_REQUEST, "Envoi interrompu."))?;
            total += chunk.len() as u64;
            if total > declared || total > state.uploads.limits.max_file {
                return Err((StatusCode::PAYLOAD_TOO_LARGE, "Fichier plus gros que annoncé ou trop volumineux."));
            }
            let mut data: &[u8] = &chunk;
            if file.is_none() {
                let need = upload::SNIFF_LEN - head.len();
                let take = need.min(data.len());
                head.extend_from_slice(&data[..take]);
                data = &data[take..];
                if head.len() < upload::SNIFF_LEN { continue; }
                if upload::sniff(&head) != Some(want) {
                    return Err((StatusCode::UNSUPPORTED_MEDIA_TYPE, "Le contenu ne correspond pas à un fichier audio MP3, FLAC ou M4A valide."));
                }
                let mut oo = tokio::fs::OpenOptions::new();
                oo.write(true).create_new(true);
                #[cfg(unix)]
                oo.mode(0o644);
                let mut f = oo.open(&part).await.map_err(|_| IO)?;
                f.write_all(&head).await.map_err(|_| IO)?;
                file = Some(f);
            }
            if !data.is_empty() {
                file.as_mut().unwrap().write_all(data).await.map_err(|_| IO)?;
            }
        }
        let mut f = file.ok_or((StatusCode::UNSUPPORTED_MEDIA_TYPE, "Fichier trop court pour être de l'audio valide."))?;
        if total != declared { return Err((StatusCode::BAD_REQUEST, "Envoi incomplet.")); }
        f.flush().await.map_err(|_| IO)?;
        f.sync_all().await.map_err(|_| IO)?;
        Ok(total)
    }.await;
    let total = match res {
        Ok(t) => t,
        Err(e) => { let _ = fs::remove_file(&part); return Err(e); }
    };
    // Publication atomique sans écraser : hard_link échoue si la cible existe.
    let mut placed: Option<String> = None;
    for n in 1..=999u32 {
        let name = upload::candidate_name(stem, ext, n);
        match fs::hard_link(&part, udir.join(&name)) {
            Ok(()) => { placed = Some(name); break; }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => break,
        }
    }
    let _ = fs::remove_file(&part);
    let name = placed.ok_or(IO)?;
    let final_path = udir.join(&name);
    set_mode(&final_path, 0o644);
    #[cfg(unix)]
    {
        // Même propriétaire que la bibliothèque (échec toléré).
        if let Ok(md) = fs::metadata(&state.music_dir) {
            use std::os::unix::fs::MetadataExt;
            let _ = std::os::unix::fs::chown(&udir, Some(md.uid()), Some(md.gid()));
            let _ = std::os::unix::fs::chown(&final_path, Some(md.uid()), Some(md.gid()));
        }
    }
    Ok((format!("Uploads/{}/{}", udir_name, name), total))
}

async fn api_playlists(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
    let (nav, owner) = personal_nav(&state, &headers).await?;
    let res = nav.call(&owner, "getPlaylists.view", &[]).await?;
    let meta = load_playlists_meta(&state.data_dir)?;
    let mut pls = res["playlists"]["playlist"].as_array().cloned().unwrap_or_default();
    count_playable(&nav, &owner, &mut pls).await;
    share::extend(&state, &nav, &owner, &mut pls).await;
    for pl in &mut pls {
        if let Some(id) = pl["id"].as_str().map(|s| s.to_string()) {
            if let Some(m) = meta.get(&id) {
                pl["description"] = serde_json::json!(m.description);
                if m.cover_file.is_some() {
                    pl["customCover"] = serde_json::json!(format!("/api/playlist/{}/cover", urlencoding::encode(&id)));
                }
            }
        }
    }
    let fav = favorites::songs(&nav, &owner).await?;
    pls.insert(0, favorites::card(&fav));
    Ok(Json(serde_json::json!({ "favorites": favorites::ids(&fav), "playlists": pls })))
}

async fn api_playlist(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let access = share::access(&state, &headers, &id).await?;
    let (nav, owner) = (&access.nav, &access.actor);
    let mut pl = if id == favorites::ID {
        let songs = favorites::songs(nav, owner).await?;
        let mut card = favorites::card(&songs);
        card["entry"] = songs.into();
        card
    } else {
        nav.call(owner, "getPlaylist.view", &[("id".into(), id.clone())]).await?["playlist"].clone()
    };
    share::describe(&state, &access, &id, &mut pl).await;
    let meta = load_playlists_meta(&state.data_dir)?;
    if let Some(m) = meta.get(&id) {
        pl["description"] = serde_json::json!(m.description);
        if m.cover_file.is_some() {
            pl["customCover"] = serde_json::json!(format!("/api/playlist/{}/cover", urlencoding::encode(&id)));
        }
    }
    let tmeta = load_track_meta(&state.data_dir);
    if let Some(entries) = pl["entry"].as_array_mut() {
        for e in entries {
            if let Some(eid) = e["id"].as_str().map(|s| s.to_string()) {
                if let Some(tm) = tmeta.get(&eid) {
                    e["album"] = serde_json::json!(tm.album);
                    e["coverArt"] = serde_json::json!(eid);
                }
            }
        }
    }
    Ok(Json(pl))
}

async fn api_songs(
    State(state): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let query = q.q.unwrap_or_default();
    let res = subsonic_get(
        &state,
        "search3.view",
        &[("query", &query), ("artistCount", "15"), ("albumCount", "15"), ("songCount", "250")],
    )
    .await?;
    let mut sr = res["searchResult3"].clone();
    if let Some(found) = sr["song"].as_array().cloned() { sr["song"] = serde_json::json!(dedup_songs(found)); }
    let tmeta = load_track_meta(&state.data_dir);
    if let Some(songs) = sr["song"].as_array_mut() {
        for s in songs {
            if let Some(sid) = s["id"].as_str().map(|x| x.to_string()) {
                if let Some(tm) = tmeta.get(&sid) {
                    s["album"] = serde_json::json!(tm.album);
                    s["coverArt"] = serde_json::json!(sid);
                }
            }
        }
    }
    Ok(Json(sr))
}

async fn api_stream(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let nav = state.nav_identity.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let resp = nav.raw(&state.cfg.nav_service_user, "stream.view", &[("id".into(), id), ("format".into(), "raw".into())], headers.get(header::RANGE)).await?;
    // Navidrome répond 200 avec un document JSON ou XML quand le titre n'existe pas.
    let kind = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    if kind.starts_with("application/json") || kind.contains("xml") { return Err(StatusCode::NOT_FOUND); }
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    let mut builder = Response::builder().status(status);
    for h in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
    ] {
        if let Some(v) = resp.headers().get(&h) {
            builder = builder.header(h, v);
        }
    }
    let stream = resp.bytes_stream().map_err(std::io::Error::other);
    builder.body(Body::from_stream(stream)).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

fn artist_matches_loosely(target: &str, candidate: &str) -> bool {
    let t = norm(target);
    let c = norm(candidate);
    if t.is_empty() || c.is_empty() || t.contains("various") || c.contains("various") {
        return true;
    }
    if t == c || t.contains(&c) || c.contains(&t) {
        return true;
    }
    let tw: Vec<&str> = t.split_whitespace().filter(|w| w.len() >= 3 && *w != "the" && *w != "and").collect();
    tw.is_empty() || tw.iter().any(|w| c.contains(w))
}

async fn fetch_external_cover_bytes(http: &reqwest::Client, artist: &str, album: &str, title: &str) -> Option<Bytes> {
    let base_art = artist
        .split(',')
        .next()
        .unwrap_or(artist)
        .split(" with ")
        .next()
        .unwrap_or(artist);
    let c_art = clean_title(base_art);
    let c_alb = clean_title(album);
    let c_tit = clean_title(title);

    // 1. iTunes Album Search (verified artist or album match)
    if !c_alb.is_empty() {
        let q = urlencoding::encode(&format!("{} {}", c_art, c_alb)).to_string();
        if let Ok(r) = http.get(format!("https://itunes.apple.com/search?term={}&entity=album&limit=5", q)).send().await {
            if let Ok(v) = r.json::<serde_json::Value>().await {
                for item in v["results"].as_array().cloned().unwrap_or_default() {
                    let r_art = item["artistName"].as_str().unwrap_or("");
                    if !artist_matches_loosely(&c_art, r_art) {
                        continue;
                    }
                    if album_key(item["collectionName"].as_str().unwrap_or("").trim_end_matches(" - Single").trim_end_matches(" - EP")) != album_key(album) {
                        continue;
                    }
                    if let Some(u) = item["artworkUrl100"].as_str() {
                        if let Ok(ir) = http.get(hd_artwork(u)).send().await {
                            if let Ok(b) = ir.bytes().await {
                                if b.len() > 2000 { return Some(b); }
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Deezer Search (album or track, no auth)
    for dq in [
        if !c_alb.is_empty() { format!("{} {}", c_art, c_alb) } else { String::new() },
        if !c_tit.is_empty() { format!("{} {}", c_art, c_tit) } else { String::new() },
    ] {
        if dq.trim().is_empty() {
            continue;
        }
        let enc = urlencoding::encode(dq.trim()).to_string();
        if let Ok(r) = http.get(format!("https://api.deezer.com/search?q={}&limit=5", enc)).send().await {
            if let Ok(v) = r.json::<serde_json::Value>().await {
                for item in v["data"].as_array().cloned().unwrap_or_default() {
                    let r_art = item["artist"]["name"].as_str().unwrap_or("");
                    if !artist_matches_loosely(&c_art, r_art) {
                        continue;
                    }
                    let same_album = !c_alb.is_empty() && album_key(item["album"]["title"].as_str().unwrap_or("")) == album_key(album);
                    let same_title = norm(&clean_title(item["title"].as_str().unwrap_or(""))) == norm(&c_tit);
                    if !same_album && !(same_title && !c_tit.is_empty()) {
                        continue;
                    }
                    let u = item["album"]["cover_xl"]
                        .as_str()
                        .or_else(|| item["album"]["cover_big"].as_str())
                        .or_else(|| item["artist"]["picture_xl"].as_str());
                    if let Some(img_url) = u {
                        if let Ok(ir) = http.get(img_url).send().await {
                            if let Ok(b) = ir.bytes().await {
                                if b.len() > 2000 { return Some(b); }
                            }
                        }
                    }
                }
            }
        }
    }

    // 3. iTunes Song Search
    if !c_tit.is_empty() {
        let q = urlencoding::encode(&format!("{} {}", c_art, c_tit)).to_string();
        if let Ok(r) = http.get(format!("https://itunes.apple.com/search?term={}&entity=song&limit=5", q)).send().await {
            if let Ok(v) = r.json::<serde_json::Value>().await {
                for item in v["results"].as_array().cloned().unwrap_or_default() {
                    let r_art = item["artistName"].as_str().unwrap_or("");
                    if !artist_matches_loosely(&c_art, r_art) || norm(&clean_title(item["trackName"].as_str().unwrap_or(""))) != norm(&c_tit) {
                        continue;
                    }
                    if let Some(u) = item["artworkUrl100"].as_str() {
                        if let Ok(ir) = http.get(hd_artwork(u)).send().await {
                            if let Ok(b) = ir.bytes().await {
                                if b.len() > 2000 { return Some(b); }
                            }
                        }
                    }
                }
            }
        }
    }

    // 4. Deezer Artist Picture fallback
    if !c_art.trim().is_empty() {
        let enc = urlencoding::encode(c_art.trim()).to_string();
        if let Ok(r) = http.get(format!("https://api.deezer.com/search/artist?q={}&limit=1", enc)).send().await {
            if let Ok(v) = r.json::<serde_json::Value>().await {
                let same = norm(v["data"][0]["name"].as_str().unwrap_or("")) == norm(&c_art);
                if let Some(img_url) = v["data"][0]["picture_xl"].as_str().or_else(|| v["data"][0]["picture_big"].as_str()).filter(|_| same) {
                    if let Ok(ir) = http.get(img_url).send().await {
                        if let Ok(b) = ir.bytes().await {
                            if b.len() > 2000 { return Some(b); }
                        }
                    }
                }
            }
        }
    }

    None
}

async fn api_art(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, StatusCode> {
    let clean = id.replace("..", "").replace('/', "");
    let local_track_cover = state.data_dir.join("covers").join("tracks").join(format!("{}.jpg", clean));
    if let Ok(bytes) = fs::read(&local_track_cover) {
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/jpeg")
            .header(header::CACHE_CONTROL, "public, max-age=86400")
            .body(Body::from(bytes))
            .unwrap());
    }
    let raw_id = clean
        .strip_prefix("al-")
        .or_else(|| clean.strip_prefix("mf-"))
        .unwrap_or(&clean);
    let lookup_id = raw_id.split('_').next().unwrap_or(raw_id).to_string();
    let local_alb_cover = state.data_dir.join("covers").join("tracks").join(format!("al-{}.jpg", lookup_id));
    if let Ok(bytes) = fs::read(&local_alb_cover) {
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/jpeg")
            .header(header::CACHE_CONTROL, "public, max-age=86400")
            .body(Body::from(bytes))
            .unwrap());
    }
    let local_lookup_cover = state.data_dir.join("covers").join("tracks").join(format!("{}.jpg", lookup_id));
    if let Ok(bytes) = fs::read(&local_lookup_cover) {
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/jpeg")
            .header(header::CACHE_CONTROL, "public, max-age=86400")
            .body(Body::from(bytes))
            .unwrap());
    }

    let nav = state.nav_identity.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let mut ct = "image/jpeg".to_string();
    let mut bytes = Bytes::new();
    let mut is_placeholder = true;

    if let Ok(resp) = nav.raw(&state.cfg.nav_service_user, "getCoverArt.view", &[("id".into(), id.clone()), ("size".into(), "400".into())], None).await {
        if resp.status().is_success() {
            ct = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("image/jpeg")
                .to_string();
            if let Ok(b) = resp.bytes().await {
                is_placeholder = ct.contains("webp") || b.len() == 69228 || b.len() < 800;
                bytes = b;
            }
        }
    }
    if is_placeholder {
        let mut artist = String::new();
        let mut album = String::new();
        let mut title = String::new();

        if let Ok(alb) = subsonic_get(&state, "getAlbum.view", &[("id", &lookup_id)]).await {
            artist = alb["album"]["artist"].as_str().unwrap_or("").to_string();
            album = alb["album"]["name"].as_str().unwrap_or("").to_string();
            if let Some(s0) = alb["album"]["song"].as_array().and_then(|a| a.first()) {
                title = s0["title"].as_str().unwrap_or("").to_string();
            }
        }
        if artist.is_empty() && album.is_empty() {
            if let Ok(sg) = subsonic_get(&state, "getSong.view", &[("id", &lookup_id)]).await {
                artist = sg["song"]["artist"].as_str().unwrap_or("").to_string();
                album = sg["song"]["album"].as_str().unwrap_or("").to_string();
                title = sg["song"]["title"].as_str().unwrap_or("").to_string();
            }
        }

        let external = if state.cfg.external_metadata { fetch_external_cover_bytes(&state.http, &artist, &album, &title).await } else { None };
        if let Some(img_b) = external {
            let _ = fs::write(&local_track_cover, &img_b);
            return Ok(Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "image/jpeg")
                .header(header::CACHE_CONTROL, "public, max-age=86400")
                .body(Body::from(img_b))
                .unwrap());
        }

        // Guaranteed zero blue Navidrome disc: serve our own logo with no-store
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/png")
            .header(header::CACHE_CONTROL, "no-store")
            .body(Body::from(include_bytes!("../marque/logo.png").as_slice()))
            .unwrap());
    }

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, ct)
        .header(header::CACHE_CONTROL, "public, max-age=86400")
        .body(Body::from(bytes))
        .unwrap())
}

async fn api_playlist_cover(
    State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>,
) -> Result<Response, StatusCode> {
    let access = share::access(&state, &headers, &id).await?;
    access.nav.call(&access.actor, "getPlaylist.view", &[("id".into(), id.clone())]).await?;
    let metadata = load_playlists_meta(&state.data_dir)?;
    let file = metadata.get(&id).and_then(|m| m.cover_file.as_deref()).ok_or(StatusCode::NOT_FOUND)?;
    if file.is_empty() || file.contains('/') || file.contains('\\') || file.contains("..") { return Err(StatusCode::BAD_REQUEST); }
    let bytes = fs::read(state.data_dir.join("covers").join(file)).map_err(|_| StatusCode::NOT_FOUND)?;
    let mime = if bytes.starts_with(&[0xff,0xd8,0xff]) { "image/jpeg" }
        else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") { "image/png" }
        else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") { "image/gif" }
        else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" { "image/webp" }
        else { return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE); };
    Ok(Response::builder().status(StatusCode::OK).header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "private, no-store")
        .header("x-content-type-options", "nosniff").body(Body::from(bytes)).unwrap())
}

async fn api_podcasts(State(state): State<AppState>) -> Result<Json<serde_json::Value>, StatusCode> {
    let tok = get_abs_token(&state).await.ok_or(StatusCode::BAD_GATEWAY)?;
    let libs: serde_json::Value = state
        .http
        .get(format!("{}/api/libraries", state.sources.get().audiobookshelf.url))
        .bearer_auth(&tok)
        .send()
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?
        .json()
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;

    let mut podcasts = Vec::new();
    if let Some(arr) = libs["libraries"].as_array() {
        for lib in arr {
            if let Some(lid) = lib["id"].as_str() {
                let items: serde_json::Value = state
                    .http
                    .get(format!("{}/api/libraries/{}/items", state.sources.get().audiobookshelf.url, lid))
                    .bearer_auth(&tok)
                    .send()
                    .await
                    .map_err(|_| StatusCode::BAD_GATEWAY)?
                    .json()
                    .await
                    .map_err(|_| StatusCode::BAD_GATEWAY)?;
                if let Some(results) = items["results"].as_array() {
                    for it in results {
                        if let Some(iid) = it["id"].as_str() {
                            if let Ok(r) = state
                                .http
                                .get(format!("{}/api/items/{}?expanded=1", state.sources.get().audiobookshelf.url, iid))
                                .bearer_auth(&tok)
                                .send()
                                .await
                            {
                                if let Ok(full) = r.json::<serde_json::Value>().await {
                                    podcasts.push(full);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(Json(serde_json::json!({ "podcasts": podcasts })))
}

async fn api_podcast_cover(
    State(state): State<AppState>,
    Path(item_id): Path<String>,
) -> Result<Response, StatusCode> {
    let tok = get_abs_token(&state).await.ok_or(StatusCode::BAD_GATEWAY)?;
    let resp = state
        .http
        .get(format!("{}/api/items/{}/cover", state.sources.get().audiobookshelf.url, item_id))
        .bearer_auth(&tok)
        .send()
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/jpeg")
        .to_string();
    let bytes = resp.bytes().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, ct)
        .header(header::CACHE_CONTROL, "public, max-age=86400")
        .body(Body::from(bytes))
        .unwrap())
}

async fn api_podcast_stream(
    State(state): State<AppState>,
    Path((item_id, ino)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let tok = get_abs_token(&state).await.ok_or(StatusCode::BAD_GATEWAY)?;
    let mut req = state
        .http
        .get(format!("{}/api/items/{}/file/{}", state.sources.get().audiobookshelf.url, item_id, ino))
        .bearer_auth(&tok);
    if let Some(range) = headers.get(header::RANGE) {
        req = req.header(header::RANGE, range);
    }
    let resp = req.send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    let mut builder = Response::builder().status(status);
    for h in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
    ] {
        if let Some(v) = resp.headers().get(&h) {
            builder = builder.header(h, v);
        }
    }
    let stream = resp.bytes_stream().map_err(std::io::Error::other);
    Ok(builder.body(Body::from_stream(stream)).unwrap())
}

fn walk_apple_tracks(val: &serde_json::Value, out: &mut Vec<ImportedTrack>) {
    match val {
        serde_json::Value::Object(map) => {
            if let (Some(t), Some(a)) = (map.get("title").and_then(|v| v.as_str()), map.get("artistName").and_then(|v| v.as_str())) {
                out.push(ImportedTrack {
                    title: t.to_string(),
                    artist: a.to_string(),
                    duration_ms: map.get("duration").and_then(|v| v.as_u64()).unwrap_or(0),
                    spotify_uri: None,
                });
                return;
            }
            for v in map.values() {
                walk_apple_tracks(v, out);
            }
        }
        serde_json::Value::Array(arr) => {
            for v in arr {
                walk_apple_tracks(v, out);
            }
        }
        _ => {}
    }
}

async fn fetch_apple_playlist(_http: &reqwest::Client, url: &str) -> Result<ImportedPlaylistInfo, StatusCode> {
    let re_id = Regex::new(r"playlist/[^/]+/(pl\.[a-zA-Z0-9]+)").unwrap();
    let pid = re_id
        .captures(url)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| format!("apple-{}", rand::thread_rng().gen::<u32>()));

    let html = String::from_utf8_lossy(&safe_fetch::bytes(url, 4 * 1024 * 1024).await?).into_owned();

    let mut title = "Playlist Apple Music".to_string();
    let mut description = String::new();
    let mut cover_url = String::new();

    let re_title = Regex::new(r#"<meta property="og:title" content="([^"]+)""#).unwrap();
    if let Some(c) = re_title.captures(&html).and_then(|x| x.get(1)) {
        title = c.as_str().replace(" on Apple Music", "").replace(" sur Apple Music", "").trim().to_string();
    }
    let re_img = Regex::new(r#"<meta property="og:image" content="([^"]+)""#).unwrap();
    if let Some(c) = re_img.captures(&html).and_then(|x| x.get(1)) {
        cover_url = c.as_str().to_string();
    }
    let re_ld = Regex::new(r#"(?s)<script[^>]*type="application/ld\+json"[^>]*>(.*?)</script>"#).unwrap();
    for cap in re_ld.captures_iter(&html) {
        if let Some(m) = cap.get(1) {
            if let Ok(ld) = serde_json::from_str::<serde_json::Value>(m.as_str()) {
                if ld["@type"].as_str() == Some("MusicPlaylist") {
                    if let Some(n) = ld["name"].as_str() { title = n.to_string(); }
                    if let Some(d) = ld["description"].as_str() { description = d.to_string(); }
                }
            }
        }
    }

    let mut tracks = Vec::new();
    let re_data = Regex::new(r#"(?s)<script type="application/json" id="serialized-server-data">(.*?)</script>"#).unwrap();
    if let Some(json_str) = re_data.captures(&html).and_then(|c| c.get(1)).map(|m| m.as_str()) {
        if let Ok(data) = serde_json::from_str::<serde_json::Value>(json_str) {
            walk_apple_tracks(&data, &mut tracks);
        }
    }

    Ok(ImportedPlaylistInfo {
        source: "apple".into(),
        source_id: pid,
        title,
        description,
        cover_url,
        tracks,
    })
}

async fn fetch_spotify_playlist(_http: &reqwest::Client, url: &str) -> Result<ImportedPlaylistInfo, StatusCode> {
    let re_id = Regex::new(r"playlist/([a-zA-Z0-9]+)").unwrap();
    let sid = re_id
        .captures(url)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .ok_or(StatusCode::BAD_REQUEST)?;

    let embed_url = format!("https://open.spotify.com/embed/playlist/{}", sid);
    let html = String::from_utf8_lossy(&safe_fetch::bytes(&embed_url, 4 * 1024 * 1024).await?).into_owned();

    let re = Regex::new(r#"<script id="__NEXT_DATA__" type="application/json">(.*?)</script>"#).unwrap();
    let json_str = re
        .captures(&html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
        .ok_or(StatusCode::BAD_GATEWAY)?;
    let data: serde_json::Value = serde_json::from_str(json_str).map_err(|_| StatusCode::BAD_GATEWAY)?;
    let ent = &data["props"]["pageProps"]["state"]["data"]["entity"];

    let title = ent["name"].as_str().unwrap_or("Playlist Spotify").to_string();
    let mut description = ent["subtitle"].as_str().unwrap_or("").to_string();
    let cover_url = ent["coverArt"]["sources"][0]["url"]
        .as_str()
        .unwrap_or("")
        .to_string();

    if let Ok(bytes) = safe_fetch::bytes(&format!("https://open.spotify.com/playlist/{}", sid), 4 * 1024 * 1024).await {
        let page_html = String::from_utf8_lossy(&bytes);
        let dre = Regex::new(r#"<meta property="og:description" content="([^"]+)""#).unwrap();
        if let Some(d) = dre.captures(&page_html).and_then(|c| c.get(1)) {
            description = d.as_str().replace("&amp;", "&").replace("&#x27;", "'");
        }
    }

    let mut tracks = Vec::new();
    if let Some(arr) = ent["trackList"].as_array() {
        for t in arr {
            tracks.push(ImportedTrack {
                title: t["title"].as_str().unwrap_or("").to_string(),
                artist: t["subtitle"].as_str().unwrap_or("").to_string(),
                duration_ms: t["duration"].as_u64().unwrap_or(0),
                spotify_uri: t["uri"].as_str().map(|s| s.to_string()),
            });
        }
    }

    Ok(ImportedPlaylistInfo {
        source: "spotify".into(),
        source_id: sid,
        title,
        description,
        cover_url,
        tracks,
    })
}

fn playlist_service(raw: &str) -> Result<&'static str, StatusCode> {
    let url = reqwest::Url::parse(raw).map_err(|_| StatusCode::BAD_REQUEST)?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() || url.port_or_known_default() != Some(443) {
        return Err(StatusCode::BAD_REQUEST);
    }
    match url.host_str() {
        Some("music.apple.com") if url.path().contains("/playlist/") => Ok("apple"),
        Some("open.spotify.com") if url.path().starts_with("/playlist/") => Ok("spotify"),
        _ => Err(StatusCode::BAD_REQUEST),
    }
}
async fn fetch_any_playlist(http: &reqwest::Client, url: &str) -> Result<ImportedPlaylistInfo, StatusCode> {
    match playlist_service(url)? {
        "apple" => fetch_apple_playlist(http, url).await,
        "spotify" => fetch_spotify_playlist(http, url).await,
        _ => Err(StatusCode::BAD_REQUEST),
    }
}

async fn api_import_preview(
    State(state): State<AppState>,
    Json(req): Json<ImportUrlReq>,
) -> Result<Json<ImportedPlaylistInfo>, StatusCode> {
    let info = fetch_any_playlist(&state.http, &req.url).await?;
    Ok(Json(info))
}

async fn api_import_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ImportUrlReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let (nav, owner) = personal_nav(&state, &headers).await?;

    let info = fetch_any_playlist(&state.http, &req.url).await?;
    if info.tracks.iter().any(|t| t.artist.trim().is_empty() || t.title.trim().is_empty()) { return Err(StatusCode::BAD_REQUEST); }

    let mut cover_file = None;
    if !info.cover_url.is_empty() {
        if let Ok(bytes) = safe_fetch::bytes(&info.cover_url, 5 * 1024 * 1024).await {
            {
                let fname = format!("{}.jpg", info.source_id);
                let _ = fs::create_dir_all(state.data_dir.join("covers"));
                if fs::write(state.data_dir.join("covers").join(&fname), &bytes).is_ok() {
                    cover_file = Some(fname);
                }
            }
        }
    }

    let songs = all_library_songs(&state).await?;

    let mut matched_ids = Vec::new();
    let mut to_queue = Vec::new();

    for (idx, t) in info.tracks.iter().enumerate() {
        if let Some(id) = match_local_exact(&songs, &t.artist, &t.title) {
            matched_ids.push(id);
        } else {
            to_queue.push(QueueItem {
                id: format!("{}-{}", info.source_id, idx + 1),
                artist: t.artist.clone(),
                title: t.title.clone(),
                playlist_id: None,
                owner: None,
                requesters: Vec::new(),
                status: "queued".into(),
                detail: "En attente".into(),
                slsk_user: None,
                slsk_file: None,
                slsk_size: None,
                backups: Vec::new(), torrent_tag: None, source_key: None, attempts: 0, next_retry: 0, wait_since: 0,
            });
        }
    }

    let mut params = Vec::new();
    params.push(("name".into(), info.title.clone()));
    for sid in &matched_ids {
        params.push(("songId".into(), sid.clone()));
    }
    let cr_json = nav.call(&owner, "createPlaylist.view", &params).await?;
    let nav_id = cr_json["playlist"]["id"]
        .as_str()
        .unwrap_or("")
        .to_string();

    if !nav_id.is_empty() {
        let _meta_guard = state.playlist_meta_lock.lock().await;
    let mut meta = load_playlists_meta(&state.data_dir)?;
        meta.insert(
            nav_id.clone(),
            PlaylistMeta {
                navidrome_id: nav_id.clone(),
                spotify_id: info.source_id.clone(),
                title: info.title.clone(),
                description: info.description.clone(),
                cover_file,
            },
        );
        save_playlists_meta(&state.data_dir, &meta)?;
    }

    for item in &mut to_queue {
        item.playlist_id = if nav_id.is_empty() { None } else { Some(nav_id.clone()) };
        item.owner = Some(owner.clone());
        item.requesters = vec![owner.clone()];
    }
    let missing = to_queue.len();
    let queued_count = if state.sources.downloads() { enqueue_personal(&state, to_queue).await? } else { 0 };

    Ok(Json(serde_json::json!({
        "navidrome_id": nav_id,
        "title": info.title,
        "source": info.source,
        "total": info.tracks.len(),
        "matched": matched_ids.len(),
        "missing": missing,
        "queued": queued_count
    })))
}

/// Écrit les tags officiels (titre, album, année, pochette) dans un fichier reçu.
/// Un échec laisse le fichier intact : il reste écoutable avec ses tags d'origine.
async fn tag_file(cfg: &config::Config, path: &StdPath, artist: &str, title: &str) {
    if !cfg.external_metadata || !cfg.tagger.is_file() { return; }
    let mut cmd = tokio::process::Command::new("python3");
    cmd.arg(&cfg.tagger).arg("tag").arg(path).env("APP_TAG_DATA", &cfg.data_dir).kill_on_drop(true);
    if !artist.is_empty() && !title.is_empty() { cmd.arg(artist).arg(title); }
    match tokio::time::timeout(Duration::from_secs(120), cmd.output()).await {
        Ok(Ok(o)) if o.status.success() => {}
        Ok(Ok(o)) if o.status.code() == Some(2) => eprintln!("tags : aucune fiche sûre pour {}", path.display()),
        _ => eprintln!("tags : échec pour {}", path.display()),
    }
}

fn queue_access(item: &QueueItem, user: &str, admin: bool) -> bool {
    !user.is_empty() && (admin || item.owner.as_deref() == Some(user) || item.requesters.iter().any(|u| u == user))
}

async fn api_queue_retry_failed(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
    let user = get_username(&headers);
    if user.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let admin = is_admin(&headers);
    let mut retried = 0usize;
    let mut items = Vec::new();
    {
        let mut h = state.history.write().await;
        let mut kept = Vec::new();
        for mut it in h.drain(..) {
            if it.status == "failed" && queue_access(&it, &user, admin) {
                it.status = "queued".into();
                it.detail = "Relancé".into();
                it.slsk_user = None;
                it.slsk_file = None;
                it.backups.clear();
                it.torrent_tag = None;
                items.push(it);
                retried += 1;
            } else {
                kept.push(it);
            }
        }
        *h = kept;
        save_history_disk(&state.data_dir, &h);
    }
    if !items.is_empty() {
        let mut q = state.queue.lock().await;
        for it in items {
            q.push_back(it);
        }
        save_queue_disk(&state.data_dir, &q);
    }
    Ok(Json(serde_json::json!({ "retried": retried })))
}

async fn api_queue_retry_one(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let user = get_username(&headers);
    if user.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let admin = is_admin(&headers);
    let mut found = None;
    {
        let mut h = state.history.write().await;
        if let Some(pos) = h.iter().position(|x| x.id == id && queue_access(x, &user, admin)) {
            found = Some(h.remove(pos));
            save_history_disk(&state.data_dir, &h);
        }
    }
    if let Some(mut it) = found {
        it.status = "queued".into();
        it.detail = "Relancé".into();
        it.slsk_user = None;
        it.slsk_file = None;
        it.backups.clear();
        it.torrent_tag = None;
        let mut q = state.queue.lock().await;
        q.push_front(it);
        save_queue_disk(&state.data_dir, &q);
        return Ok(Json(serde_json::json!({ "ok": true })));
    }
    Ok(Json(serde_json::json!({ "ok": false })))
}

async fn api_queue_cancel(
    State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let user = get_username(&headers);
    if user.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let admin = is_admin(&headers);
    let _guard = state.enqueue_guard.lock().await;
    let candidate = { let q=state.queue.lock().await; q.iter().find(|x| x.id==id).cloned() };
    let candidate = match candidate { Some(x)=>Some(x), None=>state.in_flight.lock().await.iter().find(|x| x.id==id).cloned() };
    let candidate = match candidate { Some(x)=>Some(x), None=>state.current_item.read().await.as_ref().filter(|x| x.id==id).cloned() };
    let Some(item) = candidate else { return Ok(Json(serde_json::json!({"ok":false}))) };
    if let Some(journal)=state.request_journal.as_ref().filter(|_| !item.id.starts_with("dl-") && !item.id.starts_with("tor-")) {
        let key=requests::key(&item.artist,&item.title);
        if journal.snapshot().await.active.contains_key(&key) {
            return match journal.detach_shared(&item.artist,&item.title,&user).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
                Some(true) => {
                    let empty=journal.snapshot().await.active.get(&key).map(|j| j.destinations.is_empty()).unwrap_or(false);
                    if empty {
                        let mut q=state.queue.lock().await;
                        q.retain(|x| x.id != id);
                        write_private_json(&state.data_dir.join("queue.json"), &*q)?;
                    }
                    let transfer_continues = state.in_flight.lock().await.iter().any(|x| x.id==id)
                        || state.current_item.read().await.as_ref().map(|x|x.id==id).unwrap_or(false);
                    Ok(Json(serde_json::json!({"ok":true,"detached":true,"transfer_continues":transfer_continues})))
                },
                Some(false) => Ok(Json(serde_json::json!({"ok":false}))),
                None => Err(StatusCode::CONFLICT),
            };
        }
    }
    if !queue_access(&item,&user,admin) { return Ok(Json(serde_json::json!({"ok":false}))); }
    {
        let mut q=state.queue.lock().await;
        if let Some(pos)=q.iter().position(|x| x.id==id) {
            let entry=&mut q[pos];
            if entry.requesters.iter().any(|u| u==&user) && entry.requesters.iter().any(|u| u!=&user) {
                entry.requesters.retain(|u| u!=&user);
                if entry.owner.as_deref()==Some(&user) { entry.owner=entry.requesters.first().cloned(); }
            } else { q.remove(pos); }
            save_queue_disk(&state.data_dir,&q);
            return Ok(Json(serde_json::json!({"ok":true})));
        }
    }
    {
        let mut inf=state.in_flight.lock().await;
        if let Some(entry)=inf.iter_mut().find(|x| x.id==id) {
            if entry.requesters.iter().any(|u| u==&user) && entry.requesters.iter().any(|u| u!=&user) {
                entry.requesters.retain(|u| u!=&user);
                if entry.owner.as_deref()==Some(&user) { entry.owner=entry.requesters.first().cloned(); }
                write_private_json(&state.data_dir.join("inflight.json"), &*inf)?;
                return Ok(Json(serde_json::json!({"ok":true,"detached":true,"transfer_continues":true})));
            }
            if entry.requesters.iter().any(|u| u==&user) || entry.owner.as_deref()==Some(&user) {
                entry.requesters.retain(|u| u!=&user);
                if entry.owner.as_deref()==Some(&user) { entry.owner=entry.requesters.first().cloned(); }
                write_private_json(&state.data_dir.join("inflight.json"), &*inf)?;
                return Ok(Json(serde_json::json!({"ok":true,"detached":true,"transfer_continues":true})));
            }
            return Err(StatusCode::CONFLICT);
        }
    }
    Err(StatusCode::CONFLICT)
}

async fn api_queue_clear_history(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
    let user = get_username(&headers);
    if user.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let admin = is_admin(&headers);
    let mut h = state.history.write().await;
    h.retain(|item| !queue_access(item, &user, admin));
    save_history_disk(&state.data_dir, &h);
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn api_library_resolve(
    State(state): State<AppState>,
    Query(q): Query<ResolveQuery>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let artist = q.artist.unwrap_or_default();
    let title = q.title.unwrap_or_default();
    let res = subsonic_get(
        &state,
        "search3.view",
        &[("query", ""), ("artistCount", "0"), ("albumCount", "0"), ("songCount", "2000")],
    )
    .await?;
    let songs = res["searchResult3"]["song"].as_array().cloned().unwrap_or_default();
    if let Some(sid) = match_local_song(&songs, &artist, &title) {
        if let Some(song) = songs.into_iter().find(|s| s["id"].as_str() == Some(&sid)) {
            return Ok(Json(serde_json::json!({ "found": true, "song": song })));
        }
    }
    Ok(Json(serde_json::json!({ "found": false })))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

async fn api_devices_heartbeat(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<DeviceHeartbeatReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let owner = get_username(&headers);
    if owner.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let ts = now_secs();
    let mut map = state.devices.write().await;
    let entry = map.entry((owner, req.id.clone())).or_insert_with(|| DeviceEntry {
        id: req.id.clone(),
        name: req.name.clone(),
        platform: req.platform.clone(),
        current_title: String::new(),
        current_artist: String::new(),
        is_playing: false,
        last_seen: ts,
        pending: Vec::new(),
    });
    entry.name = req.name;
    entry.platform = req.platform;
    entry.current_title = req.current_title.unwrap_or_default();
    entry.current_artist = req.current_artist.unwrap_or_default();
    entry.is_playing = req.is_playing.unwrap_or(false);
    entry.last_seen = ts;
    let cmds = std::mem::take(&mut entry.pending);
    map.retain(|_, v| ts.saturating_sub(v.last_seen) < 45);
    Ok(Json(serde_json::json!({ "commands": cmds })))
}

async fn api_devices_list(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
    let owner = get_username(&headers);
    if owner.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let ts = now_secs();
    let map = state.devices.read().await;
    let list: Vec<DeviceEntry> = map
        .iter()
        .filter(|((user, _), d)| user == &owner && ts.saturating_sub(d.last_seen) < 30)
        .map(|(_, d)| d.clone())
        .collect();
    Ok(Json(serde_json::json!({ "devices": list })))
}

async fn api_devices_command(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<DeviceCommandReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let owner = get_username(&headers);
    if owner.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let mut map = state.devices.write().await;
    if let Some(dev) = map.get_mut(&(owner, req.target_id)) {
        dev.pending.push(RemoteCommand {
            action: req.action,
            song_id: req.song_id,
            queue_ids: req.queue_ids,
            position: req.position,
            volume: req.volume,
        });
        return Ok(Json(serde_json::json!({ "ok": true })));
    }
    Ok(Json(serde_json::json!({ "ok": false })))
}

async fn api_slskd_search(
    State(state): State<AppState>,
    Json(req): Json<SlskSearchReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let tok = get_slskd_token(&state).await.ok_or(StatusCode::BAD_GATEWAY)?;
    let sres: serde_json::Value = state
        .http
        .post(format!("{}/api/v0/searches", state.sources.get().slskd.url))
        .slsk_auth(&tok)
        .json(&serde_json::json!({"searchText": req.query}))
        .send()
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?
        .json()
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;

    let sid = sres["id"].as_str().ok_or(StatusCode::BAD_GATEWAY)?;
    tokio::time::sleep(Duration::from_secs(6)).await;

    let resps: Vec<serde_json::Value> = state
        .http
        .get(format!("{}/api/v0/searches/{}/responses", state.sources.get().slskd.url, sid))
        .slsk_auth(&tok)
        .send()
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?
        .json()
        .await
        .unwrap_or_default();

    let _ = state
        .http
        .delete(format!("{}/api/v0/searches/{}", state.sources.get().slskd.url, sid))
        .slsk_auth(&tok)
        .send()
        .await;

    let mut items = Vec::new();
    for r in resps {
        let uname = r["username"].as_str().unwrap_or("").to_string();
        let free = r["hasFreeUploadSlot"].as_bool().unwrap_or(false);
        if let Some(files) = r["files"].as_array() {
            for f in files {
                if f["isLocked"].as_bool().unwrap_or(false) {
                    continue;
                }
                let fname = f["filename"].as_str().unwrap_or("");
                let low = fname.to_lowercase();
                if !(low.ends_with(".flac") || low.ends_with(".mp3") || low.ends_with(".m4a")) {
                    continue;
                }
                let size = f["size"].as_u64().unwrap_or(0);
                if size < 1_000_000 {
                    continue;
                }
                let score = (if low.ends_with(".flac") { 1000 } else { 300 }) + (if free { 200 } else { 0 });
                items.push((
                    score,
                    serde_json::json!({
                        "username": uname,
                        "filename": fname,
                        "basename": fname.split(&['\\', '/'][..]).next_back().unwrap_or(fname),
                        "size": size,
                        "bitDepth": f["bitDepth"],
                        "sampleRate": f["sampleRate"],
                        "freeSlot": free,
                        "ext": if low.ends_with(".flac") { "FLAC" } else { "MP3" }
                    }),
                ));
            }
        }
    }
    items.sort_by_key(|x| std::cmp::Reverse(x.0));
    let top: Vec<serde_json::Value> = items.into_iter().take(20).map(|x| x.1).collect();
    Ok(Json(serde_json::json!({ "results": top })))
}

async fn api_slskd_download(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SlskDownloadReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let request_owner = get_username(&headers);
    if request_owner.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    // Serialize duplicate source requests with the transfer watcher. A match
    // is exact (peer, path, size), never a fuzzy title match.
    let mut inf = state.in_flight.lock().await;
    if let Some(existing) = inf.iter_mut().find(|x| x.slsk_user.as_deref() == Some(req.username.as_str()) && x.slsk_file.as_deref() == Some(req.filename.as_str()) && x.slsk_size == Some(req.size)) {
        if !existing.requesters.contains(&request_owner) { existing.requesters.push(request_owner.clone()); }
        write_private_json(&state.data_dir.join("inflight.json"), &*inf)?;
        return Ok(Json(serde_json::json!({ "ok": true, "shared": true })));
    }
    let tok = get_slskd_token(&state).await.ok_or(StatusCode::BAD_GATEWAY)?;
    let url = format!(
        "{}/api/v0/transfers/downloads/{}",
        state.sources.get().slskd.url,
        urlencoding::encode(&req.username)
    );
    state
        .http
        .post(&url)
        .slsk_auth(&tok)
        .json(&serde_json::json!([{"filename": req.filename, "size": req.size}]))
        .send()
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?
        .error_for_status().map_err(|_| StatusCode::BAD_GATEWAY)?;

    let item = QueueItem {
        id: format!("dl-{}", rand::thread_rng().gen::<u32>()),
        artist: req.artist.unwrap_or_else(|| "Soulseek".into()),
        title: req
            .title
            .unwrap_or_else(|| req.filename.split(&['\\', '/'][..]).next_back().unwrap_or(&req.filename).to_string()),
        playlist_id: None,
        owner: Some(request_owner.clone()),
        requesters: vec![request_owner.clone()],
        status: "downloading".into(),
        detail: "Téléchargement lancé...".into(),
        slsk_user: Some(req.username),
        slsk_file: Some(req.filename),
        slsk_size: Some(req.size),
        backups: Vec::new(), torrent_tag: None, source_key: None, attempts: 0, next_retry: 0, wait_since: 0,
    };
    inf.push(item);
    write_private_json(&state.data_dir.join("inflight.json"), &*inf)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn api_queue(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
    let user = get_username(&headers);
    if user.is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let admin = is_admin(&headers);
    let pending = match &state.request_journal { Some(j) => j.snapshot().await, None => requests::Requests::default() };
    let decorate = |item: &QueueItem| -> Option<serde_json::Value> {
        let job = pending.active.get(&requests::key(&item.artist, &item.title));
        let own_pending = job.map(|j| j.destinations.iter().any(|d| d.owner == user)).unwrap_or(false);
        if job.is_some() { if !admin && !own_pending { return None; } }
        else if !queue_access(item, &user, admin) { return None; }
        let mut out = serde_json::to_value(item).ok()?;
        if admin {
            let mut owners = if job.is_some() { Vec::new() } else { item.requesters.clone() };
            if let Some(j) = job { for d in &j.destinations { if !owners.contains(&d.owner) { owners.push(d.owner.clone()); } } }
            out["requesters"] = serde_json::json!(owners);
        } else {
            out["owner"] = serde_json::json!(user);
            out["requesters"] = serde_json::json!([user]);
            // A shared transfer may have been created for another user's private
            // playlist. Neither its id nor peer details belong in this response.
            if let Some(obj) = out.as_object_mut() {
                for key in ["playlist_id", "slsk_user", "slsk_file", "slsk_size", "source_key", "backups"] { obj.remove(key); }
            }
        }
        Some(out)
    };
    let mut active = Vec::new();
    if let Some(cur) = state.current_item.read().await.as_ref() { if let Some(v) = decorate(cur) { active.push(v); } }
    for x in state.in_flight.lock().await.iter() { if let Some(v) = decorate(x) { active.push(v); } }
    for x in state.queue.lock().await.iter() { if let Some(v) = decorate(x) { active.push(v); } }
    let history = state.history.read().await;
    let recent: Vec<_> = history.iter().rev().filter_map(decorate).take(40).collect();
    Ok(Json(serde_json::json!({ "active": active, "recent": recent })))
}

async fn slskd_query_candidates(state: &AppState, tok: &str, query: &str, target_artist: &str, target_title: &str) -> Vec<SlskCandidate> {
    let Ok(sr) = state
        .http
        .post(format!("{}/api/v0/searches", state.sources.get().slskd.url))
        .slsk_auth(tok)
        .json(&serde_json::json!({"searchText": query}))
        .send()
        .await
    else {
        return Vec::new();
    };
    let Ok(sjson) = sr.json::<serde_json::Value>().await else {
        return Vec::new();
    };
    let Some(sid) = sjson["id"].as_str() else {
        return Vec::new();
    };
    tokio::time::sleep(Duration::from_secs(7)).await;
    let resps: Vec<serde_json::Value> = match state
        .http
        .get(format!("{}/api/v0/searches/{}/responses", state.sources.get().slskd.url, sid))
        .slsk_auth(tok)
        .send()
        .await
    {
        Ok(r) => r.json().await.unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let _ = state
        .http
        .delete(format!("{}/api/v0/searches/{}", state.sources.get().slskd.url, sid))
        .slsk_auth(tok)
        .send()
        .await;

    let t_norm = norm(&clean_title(target_title));
    let t_words: Vec<&str> = t_norm.split_whitespace().filter(|w| w.len() >= 2).collect();

    let mut cands: Vec<(i32, SlskCandidate)> = Vec::new();
    let mut seen_users = HashSet::new();
    for r in resps {
        let u = r["username"].as_str().unwrap_or("").to_string();
        if u.is_empty() || seen_users.contains(&u) {
            continue;
        }
        let free = r["hasFreeUploadSlot"].as_bool().unwrap_or(false);
        let qlen = r["queueLength"].as_i64().unwrap_or(0) as i32;
        let mut best: Option<(i32, SlskCandidate)> = None;
        for f in r["files"].as_array().cloned().unwrap_or_default() {
            if f["isLocked"].as_bool().unwrap_or(false) {
                continue;
            }
            let fnm = f["filename"].as_str().unwrap_or("");
            let low = fnm.to_lowercase();
            if !(low.ends_with(".flac") || low.ends_with(".mp3") || low.ends_with(".m4a")) {
                continue;
            }
            if low.contains("karaoke") || low.contains("instrumental") || low.contains("5.1") {
                continue;
            }
            let sz = f["size"].as_u64().unwrap_or(0);
            if sz < 1_000_000 {
                continue;
            }
            if !slsk_file_matches(fnm, target_artist, target_title) {
                continue;
            }
            let fnm_norm = norm(fnm);
            let hits = t_words.iter().filter(|w| fnm_norm.contains(*w)).count();
            let title_bonus = if !t_words.is_empty() && hits == t_words.len() {
                600
            } else {
                (hits as i32) * 150
            };
            let sc = (if low.ends_with(".flac") { 1000 } else { 300 })
                + (if free { 250 } else { 0 })
                + title_bonus
                - (qlen.min(500) / 5);
            if best.as_ref().is_none_or(|b| sc > b.0) {
                best = Some((sc, SlskCandidate { user: u.clone(), file: fnm.to_string(), size: sz }));
            }
        }
        if let Some(b) = best {
            cands.push(b);
            seen_users.insert(u.clone());
        }
    }
    cands.sort_by_key(|x| std::cmp::Reverse(x.0));
    cands.into_iter().take(6).map(|x| x.1).collect()
}

// Deliver idempotently to every requester; journal removal is conditional so a
// concurrent new destination cannot disappear after the last attachment.
async fn deliver_request(state: &AppState, item: &QueueItem, song_id: &str) -> Result<Vec<String>, StatusCode> {
    let _guard = state.enqueue_guard.lock().await;
    let mut requesters = item.requesters.clone();
    let journal = state.request_journal.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    for _ in 0..32 {
        let snapshot = journal.snapshot().await;
        let job = snapshot.active.get(&requests::key(&item.artist, &item.title)).cloned();
        let destinations = match &job {
            Some(job) => { requesters.clear(); job.destinations.clone() },
            None => match (&item.owner, &item.playlist_id) {
                (Some(owner), Some(id)) => vec![requests::Destination { owner:owner.clone(), playlist_id:Some(id.clone()) }],
                (None, Some(_)) => return Err(StatusCode::CONFLICT),
                _ => Vec::new(),
            },
        };
        for dest in destinations {
            if !requesters.contains(&dest.owner) { requesters.push(dest.owner.clone()); }
            let Some(id) = dest.playlist_id else { continue };
            let nav = state.nav_identity.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
            let pl = nav.call(&dest.owner, "getPlaylist.view", &[("id".into(), id.clone())]).await?;
            let present = pl["playlist"]["entry"].as_array().map(|entries| entries.iter().any(|v| v["id"].as_str() == Some(song_id))).unwrap_or(false);
            if !present { nav.call(&dest.owner, "updatePlaylist.view", &[("playlistId".into(), id), ("songIdToAdd".into(), song_id.into())]).await?; }
        }
        match job {
            None => return Ok(requesters),
            Some(job) => if journal.remove_if_unchanged(&job).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? { return Ok(requesters); },
        }
    }
    Err(StatusCode::SERVICE_UNAVAILABLE)
}

async fn recover_personal_requests(state: &AppState) -> Result<(), StatusCode> {
    let journal = state.request_journal.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let _guard = state.enqueue_guard.lock().await;
    let snapshot = journal.snapshot().await;
    let mut q = state.queue.lock().await;
    q.retain(|item| item.id.starts_with("dl-") || item.id.starts_with("tor-") || !snapshot.active.get(&requests::key(&item.artist,&item.title))
        .map(|job| job.destinations.is_empty()).unwrap_or(false));
    let inf = state.in_flight.lock().await;
    let existing: HashSet<String> = q.iter().chain(inf.iter()).map(|x| requests::key(&x.artist, &x.title)).collect();
    for (key, req) in snapshot.active {
        if existing.contains(&key) { continue; }
        let Some(dest) = req.destinations.first() else { continue };
        q.push_back(QueueItem { id:format!("recover-{:x}", rand::random::<u64>()), artist:req.artist, title:req.title,
            playlist_id:dest.playlist_id.clone(), owner:Some(dest.owner.clone()), requesters:vec![dest.owner.clone()], status:"queued".into(), detail:"Demande récupérée après redémarrage".into(),
            slsk_user:None, slsk_file:None, slsk_size:None, backups: Vec::new(), torrent_tag: None, source_key: None, attempts: 0, next_retry: 0, wait_since: 0 });
    }
    save_queue_disk(&state.data_dir, &q);
    Ok(())
}

async fn stop_cancelled_search(state: &AppState, item: &QueueItem) -> bool {
    let _guard = state.enqueue_guard.lock().await;
    let cancelled = match &state.request_journal {
        Some(j) => j.snapshot().await.active.get(&requests::key(&item.artist,&item.title))
            .map(|job| job.destinations.is_empty()).unwrap_or(false),
        None => false,
    };
    if cancelled { *state.current_item.write().await = None; }
    cancelled
}

/// Délai avant la relance automatique n° `attempts` (0 = première).
/// 15 min, 1 h, 3 h, 6 h, 12 h, puis 24 h ; au plus MAX_AUTO_RETRIES essais.
const MAX_AUTO_RETRIES: u32 = 10;
const INDEX_WAIT_MAX_SECS: u64 = 150;
fn auto_retry_delay_secs(attempts: u32) -> u64 {
    match attempts {
        0 => 15 * 60,
        1 => 3600,
        2 => 3 * 3600,
        3 => 6 * 3600,
        4 => 12 * 3600,
        _ => 24 * 3600,
    }
}

/// Relance en boucle, avec espacement croissant, les titres restés introuvables.
/// Priorité basse : un seul titre à la fois, et seulement quand la file est vide,
/// pour ne jamais retarder les demandes des membres ni harceler Soulseek.
async fn auto_retry_worker(state: AppState) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        // Ne rien faire si un travail est en cours ou en attente.
        if state.current_item.read().await.is_some() || !state.queue.lock().await.is_empty() {
            continue;
        }

        let picked = {
            let _guard = state.enqueue_guard.lock().await;
            let busy_ids: Vec<String> = {
                let inf = state.in_flight.lock().await;
                let q = state.queue.lock().await;
                inf.iter().map(|i| i.id.clone()).chain(q.iter().map(|i| i.id.clone())).collect()
            };
            let mut h = state.history.write().await;
            let mut changed = false;
            let mut chosen: Option<usize> = None;
            for (idx, it) in h.iter_mut().enumerate() {
                if it.status != "failed" || it.attempts >= MAX_AUTO_RETRIES {
                    continue;
                }
                if it.next_retry == 0 {
                    it.next_retry = now + auto_retry_delay_secs(it.attempts);
                    changed = true;
                    continue;
                }
                if it.next_retry <= now
                    && !busy_ids.contains(&it.id)
                    && chosen.is_none()
                {
                    chosen = Some(idx);
                }
            }
            let item = chosen.map(|idx| h.remove(idx));
            if changed || item.is_some() {
                save_history_disk(&state.data_dir, &h);
            }
            item
        };

        if let Some(mut it) = picked {
            it.attempts += 1;
            it.next_retry = 0;
            it.status = "queued".into();
            it.detail = format!("Nouvelle tentative automatique ({}/{})", it.attempts, MAX_AUTO_RETRIES);
            it.slsk_user = None;
            it.slsk_file = None;
            it.backups.clear();
            it.torrent_tag = None;
            let _guard = state.enqueue_guard.lock().await;
            let mut q = state.queue.lock().await;
            q.push_back(it);
            save_queue_disk(&state.data_dir, &q);
        }
    }
}

async fn search_worker(state: AppState) {
    'work: loop {
        let maybe_item = {
            let _guard = state.enqueue_guard.lock().await;
            let mut q = state.queue.lock().await;
            let it = q.pop_front();
            if let Some(item) = &it {
                *state.current_item.write().await = Some(item.clone());
                save_queue_disk(&state.data_dir, &q);
            }
            it
        };
        let Some(mut item) = maybe_item else {
            *state.current_item.write().await = None;
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        };

        // Never start another search when an exact title is already indexed.
        // If the library is unavailable, defer rather than guessing it is absent.
        match all_library_songs(&state).await {
            Ok(songs) => if let Some(id) = match_local_ready(&songs, &item.artist, &item.title) {
                match deliver_request(&state, &item, &id).await {
                    Ok(owners) => {
                        item.owner = owners.first().cloned(); item.requesters = owners; item.status = "done".into(); item.detail = "Déjà présent en bibliothèque ✓".into();
                        let mut h = state.history.write().await; h.push(item); save_history_disk(&state.data_dir, &h);
                    }
                    Err(_) => {
                        item.status = "downloading".into(); item.detail = "Titre prêt, ajout aux playlists en attente".into();
                        let mut inf = state.in_flight.lock().await; inf.push(item); save_inflight_disk(&state.data_dir, &inf);
                    }
                }
                *state.current_item.write().await = None;
                continue;
            },
            Err(_) => {
                let _guard = state.enqueue_guard.lock().await;
                let cancelled = match &state.request_journal {
                    Some(j) => j.snapshot().await.active.get(&requests::key(&item.artist,&item.title))
                        .map(|job| job.destinations.is_empty()).unwrap_or(false),
                    None => false,
                };
                if !cancelled {
                    item.detail = "Bibliothèque indisponible, réessai en attente".into();
                    let mut q = state.queue.lock().await; q.push_front(item); save_queue_disk(&state.data_dir, &q);
                }
                *state.current_item.write().await = None;
                drop(_guard);
                tokio::time::sleep(Duration::from_secs(15)).await;
                continue;
            }
        }

        if stop_cancelled_search(&state,&item).await { continue 'work; }
        let clean_art = item
            .artist
            .split(" with ")
            .next()
            .unwrap_or(&item.artist)
            .split(',')
            .next()
            .unwrap_or(&item.artist)
            .trim()
            .to_string();
        let clean_tit = clean_title(&item.title);
        let q_primary = norm(&format!("{} {}", clean_art, clean_tit));
        let q_alt = format!("{} flac", norm(&clean_tit));

        item.status = "searching".into();
        let order = state.sources.get().order.clone();
        for tier in &order {
            if stop_cancelled_search(&state,&item).await { continue 'work; }
            match tier.as_str() {
                "soulseek" => {
                item.detail = "Recherche Soulseek (FLAC)...".into();
                *state.current_item.write().await = Some(item.clone());

                let mut enqueued_slsk = false;
                if let Some(tok) = get_slskd_token(&state).await {
                    let mut remaining = slskd_query_candidates(&state, &tok, &q_primary, &item.artist, &item.title).await;
                    if remaining.is_empty() && !q_alt.trim().is_empty() {
                        item.detail = "Soulseek (requête élargie)...".into();
                        *state.current_item.write().await = Some(item.clone());
                        remaining = slskd_query_candidates(&state, &tok, &q_alt, &item.artist, &item.title).await;
                    }
                    while !remaining.is_empty() {
                        if stop_cancelled_search(&state,&item).await { continue 'work; }
                        let cand = remaining.remove(0);
                        let url = format!(
                            "{}/api/v0/transfers/downloads/{}",
                            state.sources.get().slskd.url,
                            urlencoding::encode(&cand.user)
                        );
                        if state
                            .http
                            .post(&url)
                            .slsk_auth(&tok)
                            .json(&serde_json::json!([{"filename": cand.file, "size": cand.size}]))
                            .send()
                            .await
                            .map(|r| r.status().is_success())
                            .unwrap_or(false)
                        {
                            item.slsk_user = Some(cand.user);
                            item.slsk_file = Some(cand.file);
                            item.slsk_size = Some(cand.size);
                            item.backups = remaining;
                            item.status = "downloading".into();
                            item.detail = "Soulseek : en file chez le pair...".into();
                            enqueued_slsk = true;
                            break;
                        }
                    }
                }

                if enqueued_slsk {
                    let mut inf = state.in_flight.lock().await;
                    inf.push(item);
                    save_inflight_disk(&state.data_dir, &inf);
                    drop(inf);
                    *state.current_item.write().await = None;
                    tokio::time::sleep(Duration::from_secs(6)).await;
                    continue 'work;
                }
                }
                "torrents" => {
                    let src = state.sources.get();
                    if !src.torrents() { continue; }
                    item.detail = "Recherche de torrents...".into();
                    *state.current_item.write().await = Some(item.clone());
                    let found = torrents::search(&src.prowlarr, &format!("{clean_art} {clean_tit}")).await.unwrap_or_else(|e| { eprintln!("Prowlarr : {e}"); Vec::new() });
                    let words: Vec<String> = norm(&clean_art).split_whitespace().map(str::to_owned).collect();
                    // Le nom doit citer l'artiste, et un seul titre ne justifie pas une discographie entière.
                    let best = found.iter().find(|f| f.size < 1_600_000_000 && { let n = norm(&f.title); !words.is_empty() && words.iter().all(|w| n.split(' ').any(|x| x == w)) });
                    if let Some(best) = best {
                        if stop_cancelled_search(&state,&item).await { continue 'work; }
                        match start_torrent(&src, best).await {
                            Ok((tag, key)) => {
                                item.torrent_tag = Some(tag); item.source_key = key;
                                item.status = "downloading".into();
                                item.detail = format!("Torrent ({}) : en attente...", best.indexer);
                                let mut inf = state.in_flight.lock().await;
                                inf.push(item);
                                save_inflight_disk(&state.data_dir, &inf);
                                drop(inf);
                                *state.current_item.write().await = None;
                                tokio::time::sleep(Duration::from_secs(3)).await;
                                continue 'work;
                            }
                            Err(e) => eprintln!("Torrent refusé : {e}"),
                        }
                    }
                }
                "extra" => {
                // Source externe facultative : une commande choisie par l'administrateur.
                if let Some(command) = state.cfg.source_command.clone() {
                    if stop_cancelled_search(&state,&item).await { continue 'work; }
                    item.detail = "Source externe...".into();
                    *state.current_item.write().await = Some(item.clone());
                    match sources::run(&command, &state.data_dir, &state.music_dir, &item.artist, &item.title).await {
                        Ok(file) => {
                            tag_file(&state.cfg, &file, &item.artist, &item.title).await;
                            let _ = subsonic_get(&state, "startScan.view", &[]).await;
                            item.status = "downloading".into();
                            item.detail = "Reçu, indexation Navidrome...".into();
                            let mut inf = state.in_flight.lock().await;
                            inf.push(item);
                            save_inflight_disk(&state.data_dir, &inf);
                            drop(inf);
                            *state.current_item.write().await = None;
                            continue 'work;
                        }
                        Err(e) => eprintln!("source externe : {e}"),
                    }
                }
                }
                _ => {}
            }
        }

        item.status = "failed".into();
        item.detail = if state.sources.downloads() { "Introuvable" } else { "Aucune source de téléchargement activée" }.into();

        *state.current_item.write().await = None;
        let mut h = state.history.write().await;
        h.push(item);
        save_history_disk(&state.data_dir, &h);
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

fn sync_dir_recursive(src_dir: &StdPath, music_dir: &StdPath, folder_label: &str, depth: u8, dup_re: &Regex, ignore: &[String]) -> Vec<PathBuf> {
    let mut copied = Vec::new();
    if depth > 3 {
        return copied;
    }
    let Ok(entries) = fs::read_dir(src_dir) else { return copied };
    for entry in entries.flatten() {
        let fp = entry.path();
        if fp.is_dir() {
            let sub_name = fp.file_name().and_then(|n| n.to_str()).unwrap_or(folder_label);
            let low = sub_name.to_lowercase();
            if ignore.iter().any(|w| low.contains(w.as_str())) { continue; }
            copied.extend(sync_dir_recursive(&fp, music_dir, sub_name, depth + 1, dup_re, ignore));
        } else if fp.is_file() {
            let fname = fp.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let low = fname.to_lowercase();
            if !(low.ends_with(".flac") || low.ends_with(".mp3") || low.ends_with(".m4a")) {
                continue;
            }
            if dup_re.is_match(fname) {
                continue;
            }
            let dst_dir = music_dir.join(folder_label);
            let dst_file = dst_dir.join(fname);
            if dst_file.exists() {
                continue;
            }
            if low.ends_with(".flac") {
                let mut hdr = [0u8; 4];
                let ok = fs::File::open(&fp)
                    .and_then(|mut f| f.read_exact(&mut hdr))
                    .is_ok()
                    && &hdr == b"fLaC";
                if !ok {
                    continue;
                }
            }
            let _ = fs::create_dir_all(&dst_dir);
            // Lien dur : instantané, atomique, sans doubler l'espace disque.
            // Repli sur une copie vers un fichier temporaire puis renommage
            // (jamais de fichier tronqué visible sous le nom final).
            if fs::hard_link(&fp, &dst_file).is_ok() {
                copied.push(dst_file.clone());
            } else {
                let tmp = dst_dir.join(format!(".{}.part", fname));
                if fs::copy(&fp, &tmp).is_ok() && fs::rename(&tmp, &dst_file).is_ok() {
                    copied.push(dst_file.clone());
                } else {
                    let _ = fs::remove_file(&tmp);
                }
            }
        }
    }
    copied
}

fn sync_completed_slskd_files(complete_dir: &StdPath, music_dir: &StdPath, ignore: &[String]) -> Vec<PathBuf> {
    let dup_re = Regex::new(r"(?i)_\d{15,20}\.(flac|mp3|m4a)$").unwrap();
    sync_dir_recursive(complete_dir, music_dir, "Imports", 0, &dup_re, ignore)
}

/// Tags officiels sur les fichiers tout juste arrivés. Quand le fichier vient d'une
/// demande, le titre demandé fait foi (les tags Soulseek sont souvent faux).
async fn tag_new_files(state: &AppState, files: &[PathBuf]) {
    let wanted: Vec<(String, String, String)> = state.in_flight.lock().await.iter()
        .filter_map(|it| it.slsk_file.as_ref().map(|f| (f.rsplit(['\\', '/']).next().unwrap_or(f).to_string(), it.artist.clone(), it.title.clone())))
        .collect();
    for f in files {
        let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let (artist, title) = wanted.iter().find(|w| w.0 == name).map(|w| (w.1.as_str(), w.2.as_str())).unwrap_or(("", ""));
        tag_file(&state.cfg, f, artist, title).await;
    }
}

async fn collect_slskd_files(state: &AppState) -> Vec<PathBuf> {
    if !state.sources.get().slskd.enabled() { return Vec::new(); }
    let (from, to, ignore) = (state.cfg.slskd_dir.clone(), state.music_dir.clone(), state.cfg.import_ignore.clone());
    tokio::task::spawn_blocking(move || sync_completed_slskd_files(&from, &to, &ignore)).await.unwrap_or_default()
}

/// Envoie un résultat à qBittorrent. Rend l'étiquette de suivi et l'empreinte du lien.
async fn start_torrent(src: &settings::Sources, found: &torrents::Found) -> Result<(String, Option<String>), String> {
    let link = torrents::resolve(&src.prowlarr, found).await?;
    let key = if let torrents::Link::Magnet(m) = &link { torrents::magnet_hash(m) } else { None };
    let tag = format!("{}-{:016x}", torrents::CATEGORY, rand::random::<u64>());
    torrents::Qbit::open(&src.qbittorrent).await?.add(&link, &tag, &src.torrent_path).await?;
    Ok((tag, key))
}

enum TorrentNews { Progress(String), Imported(usize), Failed(String) }

/// Où en sont les torrents demandés ici. Un torrent terminé est importé une seule fois.
async fn follow_torrents(state: &AppState) -> HashMap<String, TorrentNews> {
    let mut news = HashMap::new();
    let wanted: Vec<(String, bool)> = state.in_flight.lock().await.iter()
        .filter_map(|x| x.torrent_tag.clone().map(|t| (t, x.detail.contains("ndexation")))).collect();
    if wanted.iter().all(|w| w.1) { return news; }
    let src = state.sources.get();
    let list = match async { torrents::Qbit::open(&src.qbittorrent).await?.list().await }.await {
        Ok(l) => l,
        Err(e) => { for (tag, done) in wanted { if !done { news.insert(tag, TorrentNews::Progress(format!("Torrent en pause : {e}"))); } } return news; }
    };
    for (tag, done) in wanted {
        if done { continue; }
        let n = match list.iter().find(|t| torrents::has_tag(t, &tag)) {
            None => TorrentNews::Failed("Torrent absent de qBittorrent".into()),
            Some(t) => {
                let st = t["state"].as_str().unwrap_or("");
                if matches!(st, "error" | "missingFiles") { TorrentNews::Failed("qBittorrent signale une erreur sur ce torrent".into()) }
                else if t["progress"].as_f64().unwrap_or(0.0) >= 1.0 && !matches!(st, "moving" | "checkingUP" | "checkingResumeData") {
                    let (from, music) = (torrents::local_path(t["content_path"].as_str().unwrap_or(""), &src.torrent_path, &state.cfg.torrents_dir), state.music_dir.clone());
                    let r = match from {
                        Some(f) => tokio::task::spawn_blocking(move || torrents::import(&f, &music)).await.unwrap_or_else(|_| Err("Import interrompu".into())),
                        None => Err("Torrent rangé hors du dossier prévu. Vérifie le dossier des torrents dans Réglages, Sources.".into()),
                    };
                    match r { Ok(files) => { tag_new_files(state, &files).await; TorrentNews::Imported(files.len()) } Err(e) => TorrentNews::Failed(e) }
                } else {
                    let pct = t["progress"].as_f64().unwrap_or(0.0) * 100.0;
                    TorrentNews::Progress(match st {
                        "metaDL" | "forcedMetaDL" => "Torrent : recherche de sources...".into(),
                        "stalledDL" => format!("Torrent : {pct:.0} %, aucune source pour l'instant"),
                        "pausedDL" | "stoppedDL" => format!("Torrent : {pct:.0} %, en pause dans qBittorrent"),
                        _ => format!("Torrent : {pct:.0} %"),
                    })
                }
            }
        };
        news.insert(tag, n);
    }
    news
}

async fn api_sources_search(State(state): State<AppState>, headers: HeaderMap, Json(req): Json<SlskSearchReq>) -> Result<Json<serde_json::Value>, StatusCode> {
    if get_username(&headers).is_empty() { return Err(StatusCode::UNAUTHORIZED); }
    let src = state.sources.get();
    let soulseek = async {
        if !src.slskd.enabled() { return serde_json::Value::Null; }
        match api_slskd_search(State(state.clone()), Json(SlskSearchReq { query: req.query.clone() })).await {
            Ok(j) => j.0["results"].clone(), Err(_) => serde_json::json!({ "error": "Soulseek ne répond pas." }),
        }
    };
    let tor = async {
        if !src.torrents() { return serde_json::Value::Null; }
        match torrents::search(&src.prowlarr, &req.query).await {
            // Le lien reste ici : il peut contenir la clé Prowlarr.
            Ok(l) => l.iter().map(|f| serde_json::json!({ "id": torrents::offer(f), "title": f.title, "indexer": f.indexer, "seeders": f.seeders, "size": f.size, "ext": if f.flac { "FLAC" } else { "AUDIO" } })).collect(),
            Err(e) => serde_json::json!({ "error": e }),
        }
    };
    let (s, t) = tokio::join!(soulseek, tor);
    Ok(Json(serde_json::json!({ "soulseek": s, "torrents": t })))
}

#[derive(Deserialize)]
struct TorrentReq { id: String }

async fn api_torrent_download(State(state): State<AppState>, headers: HeaderMap, Json(req): Json<TorrentReq>) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let user = get_username(&headers);
    if user.is_empty() { return Err(upload_err(StatusCode::UNAUTHORIZED, "Connexion requise.")); }
    let found = torrents::offered(&req.id).ok_or_else(|| upload_err(StatusCode::NOT_FOUND, "Ce résultat a expiré : relance la recherche."))?;
    let _guard = state.enqueue_guard.lock().await;
    let (tag, key) = start_torrent(&state.sources.get(), &found).await.map_err(|e| upload_err(StatusCode::BAD_GATEWAY, &e))?;
    let mut inf = state.in_flight.lock().await;
    inf.push(QueueItem {
        id: format!("tor-{:016x}", rand::random::<u64>()), artist: found.indexer, title: found.title, playlist_id: None,
        owner: Some(user.clone()), requesters: vec![user], status: "downloading".into(), detail: "Torrent : envoyé à qBittorrent".into(),
        slsk_user: None, slsk_file: None, slsk_size: None, backups: Vec::new(), torrent_tag: Some(tag), source_key: key, attempts: 0, next_retry: 0, wait_since: 0,
    });
    write_private_json(&state.data_dir.join("inflight.json"), &*inf).map_err(|c| upload_err(c, "Écriture impossible."))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Reconnaissance d'un extrait du micro par une commande externe choisie par l'administrateur.
/// Appel : `<commande> <fichier>` ; réponse JSON `{found, title, artist, album, cover}`.
async fn api_recognize(State(state): State<AppState>, body: Bytes) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let bad = |m| upload_err(StatusCode::BAD_GATEWAY, m);
    let command = state.cfg.recognize_command.clone().ok_or_else(|| upload_err(StatusCode::NOT_FOUND, "Reconnaissance éteinte."))?;
    let file = state.data_dir.join(format!("extrait-{:016x}", rand::random::<u64>()));
    tokio::fs::write(&file, &body).await.map_err(|_| bad("Écriture impossible."))?;
    let mut cmd = sources::command(&command);
    let out = tokio::time::timeout(Duration::from_secs(40), cmd.arg(&file).output()).await;
    let _ = fs::remove_file(&file);
    let out = out.ok().and_then(Result::ok).filter(|o| o.status.success()).ok_or_else(|| bad("La reconnaissance n'a pas répondu."))?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| bad("Réponse de la reconnaissance illisible."))?;
    let text = |k: &str| v[k].as_str().unwrap_or("").chars().take(300).collect::<String>();
    let (title, artist) = (text("title"), text("artist"));
    if v["found"].as_bool() != Some(true) || title.is_empty() { return Ok(Json(serde_json::json!({ "found": false }))); }
    let local = all_library_songs(&state).await.ok().and_then(|s| match_local_song(&s, &artist, &title));
    Ok(Json(serde_json::json!({ "found": true, "title": title, "artist": artist, "album": text("album"), "cover": Some(text("cover")).filter(|c| c.starts_with("https://")), "localId": local })))
}

async fn import_watcher(state: AppState) {
    // Pending or legacy transfers can remain unindexed for hours. Avoid
    // triggering a full library scan on every six-second polling iteration.
    let mut last_scan: Option<tokio::time::Instant> = None;
    loop {
        tokio::time::sleep(Duration::from_secs(6)).await;

        // 1. Copy newly completed slskd files into the music library
        let newly_copied = collect_slskd_files(&state).await;
        tag_new_files(&state, &newly_copied).await;
        if !newly_copied.is_empty() && subsonic_get(&state, "startScan.view", &[]).await.is_ok() {
            last_scan = Some(tokio::time::Instant::now());
        }

        // 2. Check all in_flight items
        let has_inflight = !state.in_flight.lock().await.is_empty();
        if !has_inflight {
            continue;
        }

        let mut transfer_map: HashMap<(String, String), (String, f64)> = HashMap::new();
        let slsk_tok = get_slskd_token(&state).await;
        if let Some(tok) = &slsk_tok {
            if let Ok(resp) = state
                .http
                .get(format!("{}/api/v0/transfers/downloads", state.sources.get().slskd.url))
                .slsk_auth(tok)
                .send()
                .await
            {
                if let Ok(dls) = resp.json::<Vec<serde_json::Value>>().await {
                    for du in dls {
                        let uname = du["username"].as_str().unwrap_or("").to_string();
                        for dir in du["directories"].as_array().cloned().unwrap_or_default() {
                            for f in dir["files"].as_array().cloned().unwrap_or_default() {
                                let fnm = f["filename"].as_str().unwrap_or("").to_string();
                                let st = f["state"].as_str().unwrap_or("").to_string();
                                let pct = f["percentComplete"].as_f64().unwrap_or(0.0);
                                transfer_map.insert((uname.clone(), fnm), (st, pct));
                            }
                        }
                    }
                }
            }
        }

        let torrent_news = follow_torrents(&state).await;

        let local_songs = match all_library_songs(&state).await {
            Ok(songs) => songs,
            Err(_) => continue,
        };

        let mut finished_items = Vec::new();
        let mut requeue_items = Vec::new();
        let mut need_scan = false;
        let mut fresh_torrent = false;
        {
            let mut inf = state.in_flight.lock().await;
            let mut i = 0;
            while i < inf.len() {
                // Only mark DONE when the track is actually indexed & playable in Navidrome!
                if !local_songs.is_empty() && match_local_ready(&local_songs, &inf[i].artist, &inf[i].title).is_some() {
                    let mut done_it = inf.remove(i);
                    done_it.status = "done".into();
                    done_it.detail = "Écoutable en bibliothèque ✓".into();
                    finished_items.push(done_it);
                    continue;
                }

                // Délai maximal entre « téléchargé » et « écoutable » : au-delà, le
                // fichier reçu ne correspond pas au titre demandé ; on relance au lieu
                // d'attendre indéfiniment.
                if !inf[i].id.starts_with("pod-") && inf[i].detail.contains("ndexation") {
                    let now = now_secs();
                    if inf[i].wait_since == 0 {
                        inf[i].wait_since = now;
                    } else if now.saturating_sub(inf[i].wait_since) > INDEX_WAIT_MAX_SECS {
                        let mut it = inf.remove(i);
                        it.wait_since = 0;
                        it.attempts += 1;
                        it.slsk_user = None;
                        it.slsk_file = None;
                        it.slsk_size = None;
                        it.backups.clear();
                        it.torrent_tag = None;
                        if requeue_items.iter().any(|r: &QueueItem| r.id == it.id) || inf.iter().any(|r| r.id == it.id) {
                            continue; // doublon du même travail : un seul suffit
                        }
                        if it.attempts <= 1 {
                            it.status = "queued".into();
                            it.detail = "Fichier reçu différent du titre, nouvelle recherche...".into();
                            requeue_items.push(it);
                        } else {
                            it.status = "failed".into();
                            it.detail = "Fichier reçu différent du titre demandé".into();
                            it.next_retry = 0;
                            finished_items.push(it);
                        }
                        continue;
                    }
                } else {
                    inf[i].wait_since = 0;
                }

                if let Some(tag) = inf[i].torrent_tag.clone() {
                    match torrent_news.get(&tag) {
                        Some(TorrentNews::Progress(text)) => inf[i].detail = text.clone(),
                        Some(TorrentNews::Imported(n)) => {
                            need_scan = true; fresh_torrent = true;
                            if inf[i].id.starts_with("tor-") {
                                let mut it = inf.remove(i);
                                (it.status, it.detail) = if *n > 0 { ("done".into(), format!("{n} titre{} ajouté{} à la bibliothèque", if *n > 1 { "s" } else { "" }, if *n > 1 { "s" } else { "" })) }
                                    else { ("failed".into(), "Aucun nouveau fichier audio dans ce torrent".into()) };
                                finished_items.push(it);
                                continue;
                            }
                            inf[i].detail = "Torrent terminé, indexation Navidrome...".into();
                        }
                        Some(TorrentNews::Failed(text)) => {
                            let mut it = inf.remove(i);
                            it.status = "failed".into(); it.detail = text.clone();
                            finished_items.push(it);
                            continue;
                        }
                        None => {}
                    }
                    i += 1;
                    continue;
                }

                let (Some(u), Some(fnm)) = (inf[i].slsk_user.clone(), inf[i].slsk_file.clone()) else {
                    // Podcast, ou fichier de la source externe en attente d'indexation
                    if !inf[i].id.starts_with("pod-") {
                        need_scan = true;
                    }
                    i += 1;
                    continue;
                };

                if let Some((st, pct)) = transfer_map.get(&(u, fnm)) {
                    if st.contains("Succeeded") {
                        inf[i].detail = "Téléchargé, indexation Navidrome...".into();
                        need_scan = true;
                    } else if st.contains("Rejected") || st.contains("Errored") || st.contains("Cancelled") || st.contains("TimedOut") {
                        if !inf[i].backups.is_empty() {
                            if let Some(tok) = &slsk_tok {
                                let next_cand = inf[i].backups.remove(0);
                                let url = format!(
                                    "{}/api/v0/transfers/downloads/{}",
                                    state.sources.get().slskd.url,
                                    urlencoding::encode(&next_cand.user)
                                );
                                if state
                                    .http
                                    .post(&url)
                                    .slsk_auth(tok)
                                    .json(&serde_json::json!([{"filename": next_cand.file, "size": next_cand.size}]))
                                    .send()
                                    .await
                                    .map(|r| r.status().is_success())
                                    .unwrap_or(false)
                                {
                                    inf[i].slsk_user = Some(next_cand.user);
                                    inf[i].slsk_file = Some(next_cand.file);
                                    inf[i].slsk_size = Some(next_cand.size);
                                    inf[i].detail = "Nouveau pair sélectionné...".into();
                                    i += 1;
                                    continue;
                                }
                            }
                        }
                        let mut fail_it = inf.remove(i);
                        fail_it.status = "failed".into();
                        fail_it.detail = format!("Rejeté ({})", st);
                        finished_items.push(fail_it);
                        continue;
                    } else if st.contains("InProgress") {
                        inf[i].detail = format!("Soulseek : {:.0}%...", pct);
                    } else if st.contains("Queued") {
                        inf[i].detail = "Soulseek : en file chez le pair...".into();
                    }
                } else {
                    let mut retry_it = inf.remove(i);
                    retry_it.status = "queued".into();
                    retry_it.detail = "Relancé...".into();
                    retry_it.slsk_user = None;
                    retry_it.slsk_file = None;
                    requeue_items.push(retry_it);
                    continue;
                }
                i += 1;
            }
            save_inflight_disk(&state.data_dir, &inf);
        }

        if need_scan && (fresh_torrent || last_scan.is_none_or(|last| last.elapsed() >= Duration::from_secs(60))) {
            let late = collect_slskd_files(&state).await;
            tag_new_files(&state, &late).await;
            if subsonic_get(&state, "startScan.view", &[]).await.is_ok() {
                last_scan = Some(tokio::time::Instant::now());
            }
        }

        if !requeue_items.is_empty() {
            let mut q = state.queue.lock().await;
            for rit in requeue_items {
                q.push_back(rit);
            }
            save_queue_disk(&state.data_dir, &q);
        }

        if !finished_items.is_empty() {
            let mut delivered = Vec::new();
            let mut retry = Vec::new();
            for mut item in finished_items {
                if item.status == "done" && !item.id.starts_with("tor-") {
                    let result = match_local_ready(&local_songs, &item.artist, &item.title);
                    let owners = match result { Some(id) => deliver_request(&state, &item, &id).await.ok(), None => None };
                    if let Some(owners) = owners { item.owner = owners.first().cloned(); item.requesters = owners; } else {
                        item.status = "downloading".into();
                        item.detail = "Titre prêt, ajout aux playlists en attente".into();
                        retry.push(item);
                        continue;
                    }
                }
                delivered.push(item);
            }
            if !retry.is_empty() {
                let mut inf = state.in_flight.lock().await;
                inf.extend(retry);
                save_inflight_disk(&state.data_dir, &inf);
            }
            if !delivered.is_empty() {
                let mut h = state.history.write().await;
                h.extend(delivered);
                save_history_disk(&state.data_dir, &h);
            }
        }
    }
}

#[cfg(test)]
mod matching_tests {
    use super::*;
    #[test]
    fn soulseek_rejects_wrong_files_seen_in_production() {
        assert!(!slsk_file_matches("@@x\\Low Birth Weight\\01 - Snowfall Soon.flac", "Øneheart & reidenshi", "Snowfall"));
        assert!(!slsk_file_matches("@@x\\Intense Symphonic Metal Covers, Vol. 14\\01-13 Spooky Scary Skeletons.flac", "The Score", "Skeletons"));
        assert!(!slsk_file_matches("@@x\\Magazines or Novels (2014)\\Andy Grammer - Magazines or Novels - 13 - Good to Be Alive (Hallelujah).flac", "The Score", "Good To Be Alive"));
        assert!(!slsk_file_matches("@@x\\The Score\\Skeletons (Slowed).flac", "The Score", "Skeletons"));
    }
    #[test]
    fn soulseek_accepts_right_files() {
        assert!(slsk_file_matches("@@x\\The Score - Pressure (2020)\\03 - The Score - Skeletons.flac", "The Score", "Skeletons"));
        assert!(slsk_file_matches("@@x\\Music\\Øneheart\\Øneheart & reidenshi - snowfall.mp3", "Øneheart & reidenshi", "Snowfall"));
        assert!(slsk_file_matches("@@x\\Rise (2013)\\The Score - Rise\\03 - Good to Be Alive.flac", "The Score", "Good To Be Alive"));
    }
    #[test]
    fn loose_match_handles_featuring_but_not_remix() {
        let songs = vec![
            serde_json::json!({"id": "1", "artist": "The Score • Fitz", "title": "Big Dreams"}),
            serde_json::json!({"id": "2", "artist": "Lana Del Rey", "title": "Summertime Sadness (Remix)"}),
        ];
        assert_eq!(match_local_ready(&songs, "The Score", "Big Dreams (feat. FITZ)").as_deref(), Some("1"));
        assert_eq!(match_local_ready(&songs, "Lana Del Rey", "Summertime Sadness"), None);
    }
    #[test]
    fn requested_slowed_version_is_required() {
        assert!(!slsk_file_matches("@@x\\Disorder (2021)\\Kxllswxtch - Disorder - 08 - Waste.flac", "KXLLSWXTCH", "WASTE (Slowed Version)"));
        assert!(slsk_file_matches("@@x\\KXLLSWXTCH\\KXLLSWXTCH - WASTE (Slowed).mp3", "KXLLSWXTCH", "WASTE (Slowed Version)"));
        let songs = vec![serde_json::json!({"id": "n", "artist": "Kxllswxtch", "title": "Waste"})];
        assert_eq!(match_local_ready(&songs, "KXLLSWXTCH", "WASTE (Slowed Version)"), None);
        let songs = vec![serde_json::json!({"id": "s", "artist": "KXLLSWXTCH", "title": "WASTE (Slowed)"})];
        assert_eq!(match_local_ready(&songs, "KXLLSWXTCH", "WASTE (Slowed Version)").as_deref(), Some("s"));
    }
    #[test]
    fn catalog_match_never_uses_a_shared_word() {
        let songs = vec![
            serde_json::json!({"id": "x", "artist": "The Animals", "title": "Sometimes", "path": "Pink Floyd/Time.flac"}),
            serde_json::json!({"id": "t", "artist": "Pink Floyd", "title": "Time"}),
        ];
        assert_eq!(match_local_song(&songs, "Pink Floyd", "Time (2011 Remastered Version)").as_deref(), Some("t"));
        assert_eq!(match_local_song(&songs, "The Score", "Time"), None);
    }
    #[test]
    fn album_page_refuses_another_artist_or_album() {
        let r = vec![
            serde_json::json!({"collectionId": 1, "collectionName": "The Wall (Tribute)", "artistName": "Karaoke Band"}),
            serde_json::json!({"collectionId": 2, "collectionName": "The Wall (Remastered)", "artistName": "Pink Floyd"}),
            serde_json::json!({"collectionId": 3, "collectionName": "The Wall: Live in Berlin", "artistName": "Roger Waters"}),
        ];
        assert_eq!(pick_best_album(&r, "The Wall", "Pink Floyd"), Some(2));
        assert_eq!(pick_best_album(&r, "The Animals", "The Animals"), None);
        assert_eq!(pick_best_album(&r, "The Wall: Live in Berlin", "Roger Waters"), Some(3));
    }
    #[test]
    fn duplicates_collapse_but_live_stays_apart() {
        let a = |id: &str, t: &str, al: &str, bits: u64| serde_json::json!({"id": id, "artist": "Pink Floyd", "title": t, "album": al, "duration": 380, "channelCount": 2, "bitDepth": bits});
        let out = dedup_songs(vec![a("1", "Money", "The Dark Side of the Moon", 16), a("2", "Money", "The Dark Side Of The Moon", 24), a("3", "Money", "The Dark Side of the Moon (Live at Wembley 1974)", 24)]);
        assert_eq!(out.iter().map(|s| s["id"].as_str().unwrap()).collect::<Vec<_>>(), vec!["2", "3"]);
        let albums = dedup_albums(vec![
            serde_json::json!({"name": "The Dark Side of the Moon", "artist": "Pink Floyd", "songCount": 2}),
            serde_json::json!({"name": "The Dark Side of the Moon (Live at Wembley 1974)", "artist": "Pink Floyd", "songCount": 1}),
        ]);
        assert_eq!(albums.len(), 2);
    }
    #[test]
    fn playlist_card_counts_only_playable_tracks() {
        let mut card = serde_json::json!({"id": "p", "songCount": 25, "duration": 900});
        set_playable_count(&mut card, &serde_json::Value::Null);
        assert_eq!(card["songCount"], 25);
        set_playable_count(&mut card, &serde_json::json!({"id": "p", "entry": [{"duration": 100}, {"duration": 98}]}));
        assert_eq!((card["songCount"].as_u64(), card["duration"].as_u64()), (Some(2), Some(198)));
        set_playable_count(&mut card, &serde_json::json!({"id": "p"}));
        assert_eq!(card["songCount"], 0);
    }
    #[test]
    fn album_links_each_file_once_and_by_duration() {
        let t = |title: &str, d: u64| serde_json::json!({"artist": "Pink Floyd", "title": title, "duration": d, "localId": null});
        let local = vec![serde_json::json!({"id": "a", "artist": "Pink Floyd", "title": "In the Flesh?", "duration": 198})];
        let mut tracks = vec![t("In the Flesh", 255), t("In the Flesh?", 198), t("In the Flesh?", 199)];
        link_album_tracks(&mut tracks, &local);
        assert!(tracks[0]["localId"].is_null());
        assert_eq!(tracks[1]["localId"], "a");
        assert!(tracks[2]["localId"].is_null());
        tracks[0]["localId"] = serde_json::json!("a");
        link_album_tracks(&mut tracks, &local);
        assert_eq!(tracks.iter().filter(|t| t["localId"] == "a").count(), 1);
    }
    #[test]
    fn lyrics_need_same_song_and_close_duration() {
        let l = vec![
            serde_json::json!({"artistName": "Other", "trackName": "Time", "duration": 420.0, "syncedLyrics": "[00:01.00] non"}),
            serde_json::json!({"artistName": "Pink Floyd", "trackName": "Time", "duration": 414.0, "syncedLyrics": "[00:01.00] decale", "plainLyrics": "texte"}),
        ];
        let v = pick_lyrics(&l, "Pink Floyd", "Time", 422.0);
        assert_eq!((v["synced"].as_str(), v["plain"].as_str()), (Some(""), Some("texte")));
        assert_eq!(pick_lyrics(&l, "Air", "Time", 422.0)["found"], false);
    }
    #[test]
    fn retry_backoff_grows_then_caps() {
        assert_eq!(auto_retry_delay_secs(0), 900);
        assert!(auto_retry_delay_secs(3) > auto_retry_delay_secs(2));
        assert_eq!(auto_retry_delay_secs(9), 86400);
    }
}

/// Polices livrées avec l'application : aucun appel à un service extérieur.
async fn font(Path(name): Path<String>) -> Result<Response, StatusCode> {
    let data: &'static [u8] = match name.as_str() {
        "titre.woff2" => include_bytes!("../static/polices/titre.woff2"),
        "titre-ext.woff2" => include_bytes!("../static/polices/titre-ext.woff2"),
        "texte.woff2" => include_bytes!("../static/polices/texte.woff2"),
        "texte-ext.woff2" => include_bytes!("../static/polices/texte-ext.woff2"),
        _ => return Err(StatusCode::NOT_FOUND),
    };
    Ok(([(header::CONTENT_TYPE, "font/woff2"), (header::CACHE_CONTROL, "public, max-age=604800")], data).into_response())
}

async fn login_html(headers: HeaderMap) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], page!(headers, "/login.html"))
}

/// État du service, sans rien révéler : utilisé par le contrôle de santé de Docker.
async fn healthz(State(state): State<AppState>) -> impl IntoResponse {
    match subsonic_get(&state, "ping.view", &[]).await {
        Ok(_) => (StatusCode::OK, "ok"),
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, "navidrome indisponible"),
    }
}

async fn shutdown_signal() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
    tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = auth::cli(&args).await { std::process::exit(code); }
    let cfg = match config::Config::from_env() {
        Ok(c) => Arc::new(c),
        Err(e) => { eprintln!("Configuration invalide / Invalid configuration : {}", i18n::both(&e)); std::process::exit(2); }
    };
    let data_dir = cfg.data_dir.clone();
    if let Err(e) = fs::create_dir_all(&data_dir) {
        eprintln!("Dossier de données {} inaccessible : {e}", data_dir.display()); std::process::exit(2);
    }
    let _ = fs::create_dir_all(data_dir.join("covers/tracks"));
    let initial_queue = load_queue_disk(&data_dir).expect("file illisible : sauvegarde conservée");
    let initial_inflight = load_inflight_disk(&data_dir).expect("transferts illisibles : sauvegarde conservée");
    let mut initial_history = load_history_disk(&data_dir).expect("historique illisible : sauvegarde conservée");

    // Un transfert interrompu par un redémarrage repart dans la liste active.
    let mut recovered_inflight = initial_inflight;
    let mut cleaned_history = Vec::new();
    for it in initial_history.drain(..) {
        if it.status == "downloading" && it.slsk_user.is_some() { recovered_inflight.push(it); } else { cleaned_history.push(it); }
    }

    let auth = match auth::Auth::open(&cfg) {
        Ok(a) => Arc::new(a),
        Err(e) => { eprintln!("Comptes illisibles : {e}"); std::process::exit(2); }
    };
    let sources = match settings::Store::open(&cfg) { Ok(s) => Arc::new(s), Err(e) => { eprintln!("{e}"); std::process::exit(2); } };
    let state = AppState {
        sources,
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap(),
        cfg: cfg.clone(),
        auth: auth.clone(),
        nav_identity: match nav_identity::NavIdentityClient::new(&cfg.nav_socket) {
            Ok(c) => Some(c),
            Err(e) => { eprintln!("Client Navidrome impossible : {e}"); std::process::exit(2); }
        },
        abs_token: Arc::new(RwLock::new(None)),
        slskd_token: Arc::new(RwLock::new(None)),
        data_dir: data_dir.clone(),
        music_dir: cfg.music_dir.clone(),
        queue: Arc::new(Mutex::new(initial_queue)),
        current_item: Arc::new(RwLock::new(None)),
        in_flight: Arc::new(Mutex::new(recovered_inflight)),
        history: Arc::new(RwLock::new(cleaned_history)),
        devices: Arc::new(RwLock::new(HashMap::new())),
        known_users: Arc::new(Mutex::new(load_known_users(&data_dir))),
        request_journal: Some(Arc::new(requests::Journal::open(data_dir.join("requests-v2.json")).expect("journal des demandes illisible"))),
        enqueue_guard: Arc::new(Mutex::new(())),
        playlist_meta_lock: Arc::new(Mutex::new(())),
        stats_lock: Arc::new(Mutex::new(())),
        uploads: Arc::new(upload::UploadGuard::new(upload::Limits::from_env(), Some(data_dir.join("upload-quota.json")))),
        langs: Arc::new(i18n::Store::open(data_dir.join("langues.json"))),
        shares: Arc::new(share::Store::open(data_dir.join("partages.json")).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(2) })),
    };

    recover_personal_requests(&state).await.expect("récupération des demandes impossible");
    tokio::spawn(nav_identity::keep_service_account(state.nav_identity.clone().unwrap(), cfg.nav_service_user.clone()));
    // En secours, les demandes attendent dans la file : le serveur principal les traitera.
    if !cfg.standby {
        tokio::spawn(search_worker(state.clone()));
        tokio::spawn(auto_retry_worker(state.clone()));
        tokio::spawn(import_watcher(state.clone()));
    }

    let app = Router::new()
        .route("/", get(index_html))
        .route("/login", get(login_html))
        .route("/healthz", get(healthz))
        .merge(auth::routes())
        .route("/logo.png", get(logo_png))
        .route("/logo-petit.png", get(logo_small_png))
        .route("/logo-masque.png", get(logo_mask_png))
        .route("/manifest.json", get(manifest_json))
        .route("/sw.js", get(sw_js))
        .route("/offline.js", get(offline_js))
        .route("/ui.css", get(ui_css))
        .route("/favoris.svg", get(favorites_cover))
        .route("/api/favorites", post(favorites::change))
        .route("/polices/:name", get(font))
        .route("/ui.js", get(ui_js))
        .route("/api/me", get(api_me))
        .route("/api/home", get(api_home))
        .route("/api/albums", get(api_albums))
        .route("/api/mix", get(api_personal_mix))
        .route("/api/library/songs", get(api_library_songs))
        .route("/api/library/resolve", get(api_library_resolve))
        .route("/api/devices/heartbeat", post(api_devices_heartbeat))
        .route("/api/devices", get(api_devices_list))
        .route("/api/devices/command", post(api_devices_command))
        .route("/api/playlists/create", post(api_playlists_create).layer(DefaultBodyLimit::max(6 * 1024 * 1024)))
        .route("/api/playlists/:id/update", post(api_playlist_update).layer(DefaultBodyLimit::max(6 * 1024 * 1024)))
        .route("/api/playlists/:id/add", post(api_playlist_add))
        .route("/api/playlists/:id/remove", post(api_playlist_remove))
        .route("/api/playlists/:id/delete", post(api_playlist_delete))
        .route("/api/playlists/:id/share", get(share::members).post(share::grant))
        .route("/api/language", post(i18n::choose))
        .route("/api/heard", post(recap::heard))
        .route("/api/recap", get(recap::show))
        .route("/api/radio", post(radio::next))
        .route("/api/links", get(share::mine).post(share::create))
        .route("/api/links/:token", axum::routing::delete(share::revoke))
        .route("/api/shared/:token", get(share::open))
        .route("/api/shared/:token/keep", post(share::keep))
        .route("/api/admin/guests", post(share::set_guests))
        .route("/p/:token", get(share::landing))
        .route("/api/guest/:token", get(share::guest))
        .route("/api/guest/:token/stream/:id", get(share::guest_stream))
        .route("/api/guest/:token/art/:id", get(share::guest_art))
        .route("/api/import/text-preview", post(api_import_text_preview))
        .route("/api/import/text-start", post(api_import_text_start))
        .route("/api/catalog/search", get(api_catalog_search))
        .route("/api/lyrics", get(api_lyrics))
        .route("/api/catalog/artist/:id", get(api_catalog_artist))
        .route("/api/catalog/album/:id", get(api_catalog_album))
        .route("/api/catalog/album-by-name", get(api_catalog_album_by_name))
        .route("/api/profile", get(api_profile))
        .route("/api/play-event", post(api_play_event))
        .route("/api/admin/overview", get(api_admin_overview))
        .route("/api/admin/users", get(api_admin_users))
        .route("/api/admin/users/:user/playlists", get(api_admin_user_playlists))
        .route("/api/admin/users/:user/playlists/:id", get(api_admin_user_playlist))
        .route("/api/admin/scan", post(api_admin_scan))
        .route("/api/upload", post(api_upload).layer(DefaultBodyLimit::disable()))
        .route("/api/upload/quota", get(api_upload_quota))
        .route("/api/playlists", get(api_playlists))
        .route("/api/playlist/:id", get(api_playlist))
        .route("/api/playlist/:id/cover", get(api_playlist_cover))
        .route("/api/songs", get(api_songs))
        .route("/api/stream/:id", get(api_stream))
        .route("/api/art/:id", get(api_art))
        .route("/api/import/preview", post(api_import_preview))
        .route("/api/import/start", post(api_import_start))
        .route("/api/spotify/preview", post(api_import_preview))
        .route("/api/spotify/import", post(api_import_start))
        .route("/api/queue", get(api_queue))
        .route("/api/queue/retry-failed", post(api_queue_retry_failed))
        .route("/api/queue/retry/:id", post(api_queue_retry_one))
        .route("/api/queue/cancel/:id", post(api_queue_cancel))
        .route("/api/queue/clear-history", post(api_queue_clear_history))
        .route("/api/catalog/queue-tracks", post(api_catalog_queue_tracks))
        .route("/api/slskd/search", post(api_slskd_search))
        .route("/api/slskd/download", post(api_slskd_download))
        .route("/api/sources/search", post(api_sources_search))
        .route("/api/torrents/download", post(api_torrent_download))
        .route("/api/recognize", post(api_recognize).layer(DefaultBodyLimit::max(5 * 1024 * 1024)))
        .route("/api/podcast/feed", get(api_podcast_feed))
        .route("/api/podcast/download", post(api_podcast_download))
        .route("/api/podcasts", get(api_podcasts))
        .route("/api/podcast-cover/:item_id", get(api_podcast_cover))
        .route("/api/podcast-stream/:item_id/:ino", get(api_podcast_stream))
        .route("/api/admin/sources", get(settings::show).post(settings::save))
        .route("/api/admin/sources/test", post(settings::test));
    let app = app.layer(middleware::from_fn_with_state(state.clone(), auth::guard)).with_state(state);

    let listener = match tokio::net::TcpListener::bind(cfg.listen).await {
        Ok(l) => l,
        Err(e) => { eprintln!("Écoute impossible sur {} : {e}", cfg.listen); std::process::exit(2); }
    };
    println!("{} {} : écoute sur / listening on {}", env!("APP_NAME"), env!("CARGO_PKG_VERSION"), cfg.listen);
    if cfg.local_login {
        if let Some(code) = auth.setup_code().await {
            println!("\n    Premier démarrage : ouvre la page et crée le compte administrateur.\n    First start: open the page and create the administrator account.\n\n    Code d'installation / Setup code : {code}\n");
        }
    }
    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
        .with_graceful_shutdown(shutdown_signal()).await.unwrap();
}

#[cfg(test)]
mod device_isolation_tests {
    use super::*;

    pub fn test_state() -> AppState {
        AppState {
            http: reqwest::Client::new(), cfg: Arc::new(config::Config::for_tests()), sources: Arc::new(settings::Store::for_tests()), auth: Arc::new(auth::Auth::for_tests()), nav_identity: None,
            abs_token: Arc::new(RwLock::new(None)), slskd_token: Arc::new(RwLock::new(None)),
            data_dir: PathBuf::new(), music_dir: PathBuf::new(),
            queue: Arc::new(Mutex::new(VecDeque::new())), current_item: Arc::new(RwLock::new(None)),
            in_flight: Arc::new(Mutex::new(Vec::new())), history: Arc::new(RwLock::new(Vec::new())),
            devices: Arc::new(RwLock::new(HashMap::new())), known_users: Arc::new(Mutex::new(HashSet::new())), request_journal: None, enqueue_guard: Arc::new(Mutex::new(())), playlist_meta_lock: Arc::new(Mutex::new(())), stats_lock: Arc::new(Mutex::new(())),
            uploads: Arc::new(upload::UploadGuard::new(upload::Limits::from_env(), None)),
            langs: Arc::new(i18n::Store::open(std::env::temp_dir().join("langues-absentes.json"))),
            shares: Arc::new(share::Store::open(std::env::temp_dir().join("partages-absent.json")).unwrap()),
        }
    }
    fn identity(user: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("remote-user", user.parse().unwrap());
        h
    }
    fn heartbeat(id: &str, name: &str) -> Json<DeviceHeartbeatReq> {
        Json(DeviceHeartbeatReq { id: id.into(), name: name.into(), platform: "test".into(), current_title: None, current_artist: None, is_playing: None })
    }
    fn command(id: &str) -> Json<DeviceCommandReq> {
        Json(DeviceCommandReq { target_id: id.into(), action: "pause".into(), song_id: None, queue_ids: None, position: None, volume: None })
    }
    #[tokio::test]
    async fn devices_and_commands_are_isolated_even_with_identical_ids() {
        let s = test_state();
        let _ = api_devices_heartbeat(State(s.clone()), identity("alice"), heartbeat("same", "Alice")).await.unwrap();
        let _ = api_devices_heartbeat(State(s.clone()), identity("bob"), heartbeat("same", "Bob")).await.unwrap();
        let _ = api_devices_heartbeat(State(s.clone()), identity("bob"), heartbeat("only-bob", "Bob 2")).await.unwrap();
        let a = api_devices_list(State(s.clone()), identity("alice")).await.unwrap().0;
        let b = api_devices_list(State(s.clone()), identity("bob")).await.unwrap().0;
        assert_eq!(a["devices"].as_array().unwrap().len(), 1);
        assert_eq!(a["devices"][0]["name"], "Alice");
        assert_eq!(b["devices"].as_array().unwrap().len(), 2);
        assert_eq!(api_devices_command(State(s.clone()), identity("alice"), command("only-bob")).await.unwrap().0["ok"], false);
        assert_eq!(api_devices_command(State(s.clone()), identity("alice"), command("same")).await.unwrap().0["ok"], true);
        let bob = api_devices_heartbeat(State(s.clone()), identity("bob"), heartbeat("same", "Bob")).await.unwrap().0;
        let alice = api_devices_heartbeat(State(s.clone()), identity("alice"), heartbeat("same", "Alice")).await.unwrap().0;
        assert_eq!(bob["commands"].as_array().unwrap().len(), 0);
        assert_eq!(alice["commands"].as_array().unwrap().len(), 1);
    }
    #[tokio::test]
    async fn all_device_operations_require_identity() {
        let s = test_state();
        assert!(matches!(api_devices_list(State(s.clone()), HeaderMap::new()).await, Err(StatusCode::UNAUTHORIZED)));
        assert!(matches!(api_devices_heartbeat(State(s.clone()), HeaderMap::new(), heartbeat("x", "x")).await, Err(StatusCode::UNAUTHORIZED)));
        assert!(matches!(api_devices_command(State(s), HeaderMap::new(), command("x")).await, Err(StatusCode::UNAUTHORIZED)));
    }
    #[tokio::test]
    #[ignore = "requires a disposable Navidrome Unix socket"]
    async fn personal_playlist_handlers_enforce_user_isolation() {
        let path = std::env::var("APP_NAV_TEST_SOCKET").unwrap();
        assert!(path.contains("app-socktest."));
        assert_eq!(std::env::var("APP_NAV_TEST_CONFIRM").as_deref(), Ok("isolated"));
        let mut state = test_state();
        state.nav_identity = Some(nav_identity::NavIdentityClient::new(StdPath::new(&path)).unwrap());
        state.data_dir = StdPath::new(&path).parent().unwrap().join("app-test");
        fs::create_dir_all(&state.data_dir).unwrap();
        let created = api_playlists_create(State(state.clone()), identity("app_test_a"), Json(CreatePlaylistReq { name: "Private fixture".into(), description: None, cover_data_url: None, song_ids: None })).await.unwrap().0;
        let id = created["id"].as_str().unwrap().to_owned();
        assert!(api_playlist(State(state.clone()), Path(id.clone()), identity("app_test_a")).await.is_ok());
        assert!(api_playlist(State(state.clone()), Path(id.clone()), identity("app_test_b")).await.is_err());
        remember_user(&state, "app_test_a").await.unwrap();
        assert!(api_admin_user_playlists(State(state.clone()), identity("app_test_b"), Path("app_test_a".into())).await.is_err());
        let mut admin = identity("administrator");
        admin.insert("remote-groups", auth::ADMIN_GROUP.parse().unwrap());
        let listed = api_admin_user_playlists(State(state.clone()), admin.clone(), Path("app_test_a".into())).await.unwrap().0;
        assert!(listed["playlists"].as_array().unwrap().iter().any(|p| p["id"] == id));
        assert!(api_admin_user_playlist(State(state.clone()), admin, Path(("app_test_a".into(), id.clone()))).await.is_ok());
        assert!(api_playlist_delete(State(state.clone()), identity("app_test_b"), Path(id.clone())).await.is_err());
        assert!(api_playlist(State(state.clone()), Path(id.clone()), identity("app_test_a")).await.is_ok());
        assert!(api_playlist_delete(State(state.clone()), identity("app_test_a"), Path(id)).await.is_ok());
        assert!(api_playlists(State(state), HeaderMap::new()).await.is_err());
    }

    fn fixture_item(id: &str, owner: Option<&str>) -> QueueItem {
        QueueItem { id:id.into(), artist:"Artist".into(), title:"Title".into(), playlist_id:None,
            owner:owner.map(str::to_owned), requesters:owner.map(|u| vec![u.to_owned()]).unwrap_or_default(), status:"queued".into(), detail:String::new(), slsk_user:None,
            slsk_file:None, slsk_size:None, backups: Vec::new(), torrent_tag: None, source_key: None, attempts: 0, next_retry: 0, wait_since: 0 }
    }
    #[tokio::test]
    async fn queue_visibility_and_cancel_are_scoped_to_owner() {
        let mut state=test_state();
        let dir=std::env::temp_dir().join(format!("app-queue-test-{:x}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap(); state.data_dir=dir.clone();
        { let mut q=state.queue.lock().await; q.push_back(fixture_item("a",Some("alice"))); q.push_back(fixture_item("b",Some("bob"))); q.push_back(fixture_item("legacy",None)); }
        let visible=api_queue(State(state.clone()), identity("alice")).await.unwrap().0;
        assert_eq!(visible["active"].as_array().unwrap().len(), 1);
        assert_eq!(visible["active"][0]["id"], "a");
        let fields = visible["active"][0].as_object().unwrap();
        for name in ["playlist_id", "slsk_user", "slsk_file", "slsk_size", "source_key", "backups"] { assert!(!fields.contains_key(name)); }
        let denied=api_queue_cancel(State(state.clone()), identity("alice"), Path("b".into())).await.unwrap().0;
        assert_eq!(denied["ok"],false);
        assert_eq!(state.queue.lock().await.len(),3);
        let mut admin=identity("admin"); admin.insert("remote-groups", auth::ADMIN_GROUP.parse().unwrap());
        assert_eq!(api_queue(State(state.clone()), admin).await.unwrap().0["active"].as_array().unwrap().len(),3);
        assert!(api_queue(State(state.clone()), HeaderMap::new()).await.is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn same_soulseek_source_is_shared_and_survives_restart() {
        let mut state=test_state();
        let dir=std::env::temp_dir().join(format!("app-source-dedup-{:x}",rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap(); state.data_dir=dir.clone();
        let mut item=fixture_item("source",Some("alice")); item.status="downloading".into();
        item.slsk_user=Some("peer".into()); item.slsk_file=Some("path/song.flac".into()); item.slsk_size=Some(100);
        state.in_flight.lock().await.push(item);
        let mut jobs=Vec::new();
        for n in 0..8 { let st=state.clone(); jobs.push(tokio::spawn(async move {
            api_slskd_download(State(st),identity(&format!("user{n}")),Json(SlskDownloadReq { username:"peer".into(), filename:"path/song.flac".into(), size:100, artist:None, title:None })).await.unwrap().0
        })); }
        for job in jobs { assert_eq!(job.await.unwrap()["shared"], true); }
        let disk=load_inflight_disk(&dir).unwrap(); assert_eq!(disk.len(),1); assert_eq!(disk[0].requesters.len(),9);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn queue_files_are_atomic_and_corruption_is_not_silently_discarded() {
        let dir = std::env::temp_dir().join(format!("app-queue-io-{:x}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let mut q=VecDeque::new(); q.push_back(fixture_item("a",Some("alice")));
        save_queue_disk(&dir, &q); assert_eq!(load_queue_disk(&dir).unwrap().len(), 1);
        fs::write(dir.join("inflight.json"), b"not json").unwrap();
        assert!(load_inflight_disk(&dir).is_err());
        assert_eq!(fs::read(dir.join("inflight.json")).unwrap(), b"not json");
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn shared_queue_does_not_expose_other_users_playlist_or_peer_details() {
        let mut state = test_state();
        let dir = std::env::temp_dir().join(format!("app-shared-queue-{:x}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap(); state.data_dir = dir.clone();
        let journal = Arc::new(requests::Journal::open(dir.join("requests.json")).unwrap());
        journal.insert("Artist", "Title", requests::Destination { owner:"alice".into(), playlist_id:Some("alice-private".into()) }).await.unwrap();
        journal.insert("Artist", "Title", requests::Destination { owner:"bob".into(), playlist_id:Some("bob-private".into()) }).await.unwrap();
        state.request_journal = Some(journal);
        let mut item = fixture_item("shared", Some("alice")); item.playlist_id=Some("alice-private".into());
        item.slsk_user=Some("peer".into()); item.slsk_file=Some("private/path.flac".into());
        state.queue.lock().await.push_back(item);
        let out=api_queue(State(state.clone()), identity("bob")).await.unwrap().0;
        let x=&out["active"][0]; assert_eq!(x["requesters"],serde_json::json!(["bob"]));
        assert!(!x.to_string().contains("alice-private"));
        assert!(!x.to_string().contains("private/path.flac"));
        assert!(!x.to_string().contains("alice"));
        let result=api_queue_cancel(State(state.clone()),identity("bob"),Path("shared".into())).await.unwrap().0;
        assert_eq!(result["detached"],true);
        assert!(api_queue(State(state.clone()),identity("bob")).await.unwrap().0["active"].as_array().unwrap().is_empty());
        assert_eq!(api_queue(State(state.clone()),identity("alice")).await.unwrap().0["active"].as_array().unwrap().len(),1);
        let reopened=requests::Journal::open(dir.join("requests.json")).unwrap().snapshot().await;
        assert_eq!(reopened.active.values().next().unwrap().destinations.len(),1);
        assert_eq!(reopened.active.values().next().unwrap().destinations[0].owner,"alice");
        assert_eq!(api_queue_cancel(State(state.clone()),identity("alice"),Path("shared".into())).await.unwrap().0["detached"],true);
        assert!(state.queue.lock().await.is_empty());
        recover_personal_requests(&state).await.unwrap();
        assert!(state.queue.lock().await.is_empty());
        let mut fresh=fixture_item("fresh",Some("bob")); fresh.playlist_id=Some("bob-new".into());
        assert_eq!(enqueue_personal(&state,vec![fresh]).await.unwrap(),1);
        assert_eq!(state.queue.lock().await.len(),1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn cancelled_running_request_can_be_rejoined_without_second_search() {
        let mut state=test_state();
        let dir=std::env::temp_dir().join(format!("app-cancel-running-{:x}",rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap(); state.data_dir=dir.clone();
        state.request_journal=Some(Arc::new(requests::Journal::open(dir.join("requests.json")).unwrap()));
        let item=fixture_item("running",Some("alice"));
        assert_eq!(enqueue_personal(&state,vec![item.clone()]).await.unwrap(),1);
        state.queue.lock().await.pop_front();
        *state.current_item.write().await=Some(item.clone());
        let cancelled=api_queue_cancel(State(state.clone()),identity("alice"),Path("running".into())).await.unwrap().0;
        assert_eq!(cancelled["transfer_continues"],true);
        let next=fixture_item("new",Some("bob"));
        assert_eq!(enqueue_personal(&state,vec![next]).await.unwrap(),0);
        assert!(state.queue.lock().await.is_empty());
        assert_eq!(deliver_request(&state,&item,"song").await.unwrap(),vec!["bob".to_string()]);
        assert!(state.request_journal.as_ref().unwrap().snapshot().await.active.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn stopped_cancelled_search_can_be_requested_again() {
        let mut state=test_state();
        let dir=std::env::temp_dir().join(format!("app-stop-search-{:x}",rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap(); state.data_dir=dir.clone();
        state.request_journal=Some(Arc::new(requests::Journal::open(dir.join("requests.json")).unwrap()));
        let item=fixture_item("running",Some("alice"));
        assert_eq!(enqueue_personal(&state,vec![item.clone()]).await.unwrap(),1);
        state.queue.lock().await.pop_front(); *state.current_item.write().await=Some(item.clone());
        assert_eq!(api_queue_cancel(State(state.clone()),identity("alice"),Path("running".into())).await.unwrap().0["ok"],true);
        assert!(stop_cancelled_search(&state,&item).await);
        assert!(state.current_item.read().await.is_none());
        assert_eq!(enqueue_personal(&state,vec![fixture_item("new",Some("bob"))]).await.unwrap(),1);
        assert_eq!(state.queue.lock().await.len(),1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    #[ignore = "requires a disposable Navidrome Unix socket"]
    async fn shared_request_is_delivered_to_both_private_playlists() {
        let socket = std::env::var("APP_NAV_TEST_SOCKET").unwrap();
        assert!(socket.contains("app-socktest."));
        assert_eq!(std::env::var("APP_NAV_TEST_CONFIRM").as_deref(), Ok("isolated"));
        let mut state = test_state();
        let nav = nav_identity::NavIdentityClient::new(StdPath::new(&socket)).unwrap();
        state.nav_identity = Some(nav.clone());
        state.data_dir = StdPath::new(&socket).parent().unwrap().join("delivery-fixture");
        fs::create_dir_all(&state.data_dir).unwrap();
        state.request_journal = Some(Arc::new(requests::Journal::open(state.data_dir.join("requests.json")).unwrap()));
        for user in ["request_a", "request_b"] { nav.provision(user).await.unwrap(); }
        let songs = nav.call("request_a", "getRandomSongs.view", &[("size".into(),"1".into())]).await.unwrap();
        let id = songs["randomSongs"]["song"][0]["id"].as_str().expect("test library must contain a song").to_string();
        let mut ids = Vec::new();
        for user in ["request_a", "request_b"] {
            let pl = nav.call(user, "createPlaylist.view", &[("name".into(),"Delivery fixture".into())]).await.unwrap();
            ids.push(pl["playlist"]["id"].as_str().unwrap().to_string());
        }
        let mut first = fixture_item("job-a",Some("request_a"));
        first.playlist_id = Some(ids[0].clone());
        let mut second = fixture_item("job-b",Some("request_b"));
        second.playlist_id = Some(ids[1].clone());
        assert_eq!(enqueue_personal(&state, vec![first.clone()]).await.unwrap(), 1);
        assert_eq!(enqueue_personal(&state, vec![second]).await.unwrap(), 0);
        assert_eq!(state.queue.lock().await.len(), 1);
        deliver_request(&state, &first, &id).await.unwrap();
        for (user, pid) in [("request_a",&ids[0]),("request_b",&ids[1])] {
            let pl = nav.call(user, "getPlaylist.view", &[("id".into(),pid.clone())]).await.unwrap();
            assert!(pl["playlist"]["entry"].as_array().unwrap().iter().any(|x| x["id"] == id));
        }
        assert!(state.request_journal.as_ref().unwrap().snapshot().await.active.is_empty());
    }

    #[tokio::test]
    async fn concurrent_play_events_preserve_each_users_history() {
        let mut state=test_state();
        let dir=std::env::temp_dir().join(format!("app-stats-test-{:x}",rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap(); state.data_dir=dir.clone();
        let mut jobs=Vec::new();
        for i in 0..20 {
            let st=state.clone();
            jobs.push(tokio::spawn(async move {
                let user=if i%2==0 {"alice"} else {"bob"};
                let _ = api_play_event(State(st), identity(user), Json(PlayEventReq {id:"track".into(),title:"Test".into(),artist:"Fixture".into(),duration:Some(1)})).await.unwrap();
            }));
        }
        for job in jobs { job.await.unwrap(); }
        let data=load_all_stats(&dir).unwrap();
        assert_eq!(data["alice"].total_plays,10);assert_eq!(data["bob"].total_plays,10);
        fs::write(dir.join("stats.json"),b"invalid").unwrap();
        assert!(api_play_event(State(state), identity("alice"), Json(PlayEventReq {id:"track".into(),title:"Test".into(),artist:"Fixture".into(),duration:None})).await.is_err());
        assert_eq!(fs::read(dir.join("stats.json")).unwrap(),b"invalid");
        fs::remove_dir_all(dir).unwrap();
    }

}

#[cfg(test)]
mod upload_integration_tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("app-up-{}-{}-{}", tag, std::process::id(), rand::thread_rng().gen::<u32>()));
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn state_in(music: &StdPath, limits: upload::Limits) -> AppState {
        let mut s = device_isolation_tests::test_state();
        s.music_dir = music.to_path_buf();
        s.uploads = Arc::new(upload::UploadGuard::new(limits, None));
        s
    }
    fn big() -> upload::Limits { upload::Limits { max_file: 1024 * 1024, daily_bytes: 3 * 1024 * 1024, daily_files: 5 } }
    fn hdrs(user: &str, name: &str, len: usize) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("remote-user", user.parse().unwrap());
        h.insert("x-app-upload", "1".parse().unwrap());
        h.insert("x-filename", urlencoding::encode(name).to_string().parse().unwrap());
        h.insert(header::CONTENT_LENGTH, len.to_string().parse().unwrap());
        h
    }
    fn mp3_bytes(n: usize) -> Vec<u8> {
        let mut v = b"ID3\x04\x00\x00\x00\x00\x00\x00".to_vec();
        v.resize(n, 0x55);
        v
    }
    async fn send(st: &AppState, user: &str, name: &str, data: Vec<u8>) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
        let h = hdrs(user, name, data.len());
        api_upload(State(st.clone()), h, Body::from(data)).await
    }
    fn count_files(dir: &StdPath) -> usize {
        fn walk(d: &StdPath, n: &mut usize) {
            if let Ok(rd) = fs::read_dir(d) { for e in rd.flatten() { let p = e.path(); if p.is_dir() { walk(&p, n) } else { *n += 1 } } }
        }
        let mut n = 0; walk(dir, &mut n); n
    }

    #[tokio::test]
    async fn valid_mp3_is_stored_readable_in_user_folder() {
        let m = tmpdir("ok");
        let st = state_in(&m, big());
        let r = send(&st, "alice", "Mon Titre.mp3", mp3_bytes(4096)).await.ok().unwrap();
        assert_eq!(r.0["path"], "Uploads/alice/Mon Titre.mp3");
        let f = m.join("Uploads/alice/Mon Titre.mp3");
        assert_eq!(fs::read(&f).unwrap().len(), 4096);
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o644);
            assert_eq!(fs::metadata(m.join("Uploads/alice")).unwrap().permissions().mode() & 0o777, 0o755);
        }
        // pas de .part résiduel, doublon renommé sans écraser
        let r2 = send(&st, "alice", "Mon Titre.mp3", mp3_bytes(2048)).await.ok().unwrap();
        assert_eq!(r2.0["path"], "Uploads/alice/Mon Titre (2).mp3");
        assert_eq!(fs::read(&f).unwrap().len(), 4096);
        assert_eq!(count_files(&m), 2);
        let _ = fs::remove_dir_all(m);
    }

    #[tokio::test]
    async fn fake_mp3_and_mismatched_content_are_refused_and_leave_nothing() {
        let m = tmpdir("fake");
        let st = state_in(&m, big());
        let mut php = b"<?php system($_GET['c']); ?>".to_vec(); php.resize(500, b' ');
        assert_eq!(send(&st, "bob", "evil.mp3", php).await.err().unwrap().0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        let mut exe = b"MZ\x90\x00\x03\x00\x00\x00\x04\x00\x00\x00".to_vec(); exe.resize(500, 0);
        assert_eq!(send(&st, "bob", "x.flac", exe).await.err().unwrap().0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        // vrai MP3 déguisé en .flac : l'extension doit concorder
        assert_eq!(send(&st, "bob", "x.flac", mp3_bytes(500)).await.err().unwrap().0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(send(&st, "bob", "x.exe", mp3_bytes(500)).await.err().unwrap().0, StatusCode::BAD_REQUEST);
        assert_eq!(count_files(&m), 0);
        // le quota a été rendu
        assert_eq!(st.uploads.remaining("bob", today_index()).1, 5);
        let _ = fs::remove_dir_all(m);
    }

    #[tokio::test]
    async fn path_traversal_names_are_refused() {
        let m = tmpdir("trav");
        let st = state_in(&m, big());
        for n in ["../../evil.mp3", "..%2F..%2Fx.mp3", "a/b.mp3", "..\\x.mp3", "/etc/cron.d/x.mp3"] {
            let r = send(&st, "carol", n, mp3_bytes(500)).await;
            assert_eq!(r.err().unwrap().0, StatusCode::BAD_REQUEST, "{n}");
        }
        // Une identité piégée reste confinée sous Uploads/
        let r = send(&st, "../../etc", "ok.mp3", mp3_bytes(500)).await.ok().unwrap();
        assert!(r.0["path"].as_str().unwrap().starts_with("Uploads/"));
        assert!(!r.0["path"].as_str().unwrap().contains(".."));
        assert!(!m.parent().unwrap().join("etc").exists());
        let _ = fs::remove_dir_all(m);
    }

    #[tokio::test]
    async fn header_and_identity_are_required() {
        let m = tmpdir("hdr");
        let st = state_in(&m, big());
        let mut h = hdrs("dave", "a.mp3", 500);
        h.remove("x-app-upload");
        assert_eq!(api_upload(State(st.clone()), h, Body::from(mp3_bytes(500))).await.err().unwrap().0, StatusCode::FORBIDDEN);
        let mut h = hdrs("dave", "a.mp3", 500);
        h.remove("remote-user");
        assert_eq!(api_upload(State(st.clone()), h, Body::from(mp3_bytes(500))).await.err().unwrap().0, StatusCode::UNAUTHORIZED);
        let mut h = hdrs("dave", "a.mp3", 500);
        h.remove(header::CONTENT_LENGTH);
        assert_eq!(api_upload(State(st.clone()), h, Body::from(mp3_bytes(500))).await.err().unwrap().0, StatusCode::LENGTH_REQUIRED);
        assert_eq!(count_files(&m), 0);
        let _ = fs::remove_dir_all(m);
    }

    #[tokio::test]
    async fn size_and_daily_quotas_are_enforced() {
        let m = tmpdir("quota");
        let st = state_in(&m, upload::Limits { max_file: 10_000, daily_bytes: 25_000, daily_files: 3 });
        assert_eq!(send(&st, "erin", "big.mp3", mp3_bytes(10_001)).await.err().unwrap().0, StatusCode::PAYLOAD_TOO_LARGE);
        for i in 0..2 { assert!(send(&st, "erin", &format!("t{i}.mp3"), mp3_bytes(10_000)).await.is_ok()); }
        assert_eq!(send(&st, "erin", "t3.mp3", mp3_bytes(10_000)).await.err().unwrap().0, StatusCode::TOO_MANY_REQUESTS);
        assert!(send(&st, "erin", "t3.mp3", mp3_bytes(1_000)).await.is_ok());
        assert_eq!(send(&st, "erin", "t4.mp3", mp3_bytes(100)).await.err().unwrap().0, StatusCode::TOO_MANY_REQUESTS);
        // un autre membre n'est pas bloqué
        assert!(send(&st, "frank", "t.mp3", mp3_bytes(10_000)).await.is_ok());
        let _ = fs::remove_dir_all(m);
    }

    #[tokio::test]
    async fn body_longer_or_shorter_than_declared_is_refused() {
        let m = tmpdir("len");
        let st = state_in(&m, big());
        let h = hdrs("gina", "a.mp3", 500);
        let r = api_upload(State(st.clone()), h, Body::from(mp3_bytes(900))).await;
        assert_eq!(r.err().unwrap().0, StatusCode::PAYLOAD_TOO_LARGE);
        let h = hdrs("gina", "a.mp3", 900);
        let r = api_upload(State(st.clone()), h, Body::from(mp3_bytes(500))).await;
        assert_eq!(r.err().unwrap().0, StatusCode::BAD_REQUEST);
        assert_eq!(count_files(&m), 0, "aucun .part résiduel");
        let _ = fs::remove_dir_all(m);
    }
}

#[cfg(test)]
mod import_tests {
    use super::*;
    #[test]
    fn ignored_folders_never_reach_the_library() {
        let root = std::env::temp_dir().join(format!("app-import-{:x}", rand::random::<u64>()));
        let (from, to) = (root.join("recu"), root.join("musique"));
        for d in ["Album", "Album KARAOKE 2020"] {
            fs::create_dir_all(from.join(d)).unwrap();
            fs::write(from.join(d).join("titre.mp3"), b"x").unwrap();
        }
        assert_eq!(sync_completed_slskd_files(&from, &to, &["karaoke".into()]), [to.join("Album/titre.mp3")]);
        assert!(!to.join("Album KARAOKE 2020").exists());
        assert_eq!(sync_completed_slskd_files(&from, &to, &[]).len(), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
