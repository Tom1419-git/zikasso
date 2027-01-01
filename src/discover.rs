//! « À découvrir » : des artistes absents de la bibliothèque, proches de ceux que ce compte écoute.
//!
//! Tout est recalculé à partir des écoutes, des favoris et des playlists du compte. Seul un nom
//! d'artiste part chez Deezer, jamais un compte ni un historique. Pochettes et extraits passent par
//! le serveur : le navigateur ne contacte pas Deezer. La seule chose enregistrée est la liste des
//! artistes écartés (`discover-dismissed.json`).
use crate::{all_library_songs, album_key, dedup_songs, favorites, hd_artwork, load_all_stats, match_local_loose, norm, personal_nav,
    primary_artist, primary_display, safe_fetch, same_artist, write_private_json, AppState};
use axum::{body::Bytes, extract::{Path as UrlPath, State}, http::{header, HeaderMap, StatusCode}, response::{IntoResponse, Response}, Json};
use rand::Rng;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet, VecDeque}, path::PathBuf, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tokio::sync::Mutex;

pub const DEEZER: &str = "https://api.deezer.com";
const SEEDS: usize = 5;
const PER_SEED: usize = 2;
const SHOWN: usize = 8;
const KEPT: Duration = Duration::from_secs(24 * 3600);
/// Après une panne, on ne réessaie pas tout de suite.
const PAUSE: Duration = Duration::from_secs(120);

#[derive(Default)]
struct Memory {
    answers: HashMap<String, (Instant, Value)>,
    /// Adresse de la pochette de chaque titre proposé.
    covers: HashMap<u64, String>,
    previews: VecDeque<(u64, Bytes)>,
    down: Option<Instant>,
}

pub struct Store { path: PathBuf, base: String, memory: Mutex<Memory>, writing: Mutex<()> }

impl Store {
    pub fn open(path: PathBuf, base: String) -> Self { Store { path, base: base.trim_end_matches('/').to_string(), memory: Default::default(), writing: Default::default() } }

    fn all_dismissed(&self) -> HashMap<String, Vec<String>> {
        std::fs::read(&self.path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn dismissed(&self, user: &str) -> HashSet<String> { self.all_dismissed().remove(user).unwrap_or_default().into_iter().collect() }
    async fn change(&self, user: &str, edit: impl FnOnce(&mut Vec<String>)) -> Result<(), StatusCode> {
        let _guard = self.writing.lock().await;
        let mut all = self.all_dismissed();
        let mut mine = all.remove(user).unwrap_or_default();
        edit(&mut mine);
        if !mine.is_empty() { all.insert(user.into(), mine); }
        write_private_json(&self.path, &all)
    }
    pub async fn forget(&self, user: &str) -> Result<(), StatusCode> { self.change(user, Vec::clear).await }

    async fn get(&self, http: &reqwest::Client, path: &str) -> Option<Value> {
        {
            let m = self.memory.lock().await;
            if let Some((at, v)) = m.answers.get(path) { if at.elapsed() < KEPT { return Some(v.clone()); } }
            if m.down.is_some_and(|t| t.elapsed() < PAUSE) { return None; }
        }
        let answer = async {
            let v: Value = http.get(format!("{}/{path}", self.base)).timeout(Duration::from_secs(3)).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
            // Deezer répond 200 avec un champ « error » quand la cadence est dépassée.
            v.get("error").is_none().then_some(v)
        }.await;
        let mut m = self.memory.lock().await;
        match &answer {
            Some(v) => {
                if m.answers.len() > 2000 { m.answers.clear(); }
                m.answers.insert(path.to_string(), (Instant::now(), v.clone()));
                m.down = None;
            }
            None => m.down = Some(Instant::now()),
        }
        answer
    }
}

/// Pourquoi un artiste sert de point de départ, du plus fort au plus faible.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Why { Listened, Favorite, Playlist }
impl Why {
    fn code(self) -> &'static str { match self { Why::Listened => "listened", Why::Favorite => "favorite", Why::Playlist => "playlist" } }
}

#[derive(Debug)]
struct Seed { name: String, score: u64, why: Why }

fn unknown(key: &str) -> bool { key.is_empty() || key.contains("unknown") || key == "various artists" || key == "artiste inconnu" }

/// Les artistes d'un compte, le plus présent d'abord.
fn seeds(marks: impl IntoIterator<Item = (String, u64, Why)>) -> Vec<Seed> {
    let mut found: HashMap<String, Seed> = HashMap::new();
    for (artist, weight, why) in marks {
        let name = primary_display(&artist);
        let key = norm(&name);
        if unknown(&key) || weight == 0 { continue; }
        let s = found.entry(key).or_insert(Seed { name, score: 0, why });
        s.score += weight;
        s.why = s.why.min(why);
    }
    let mut out: Vec<Seed> = found.into_values().collect();
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
    out
}

/// `count` éléments à partir d'un point qui avance chaque jour.
fn turn<T>(mut list: Vec<T>, day: usize, count: usize) -> Vec<T> {
    if !list.is_empty() { let n = day % list.len(); list.rotate_left(n); }
    list.truncate(count);
    list
}

/// Tous les noms d'artistes déjà présents : entiers et premier crédité.
fn owned_artists(songs: &[Value]) -> HashSet<String> {
    let mut out = HashSet::new();
    for s in songs {
        for field in ["artist", "displayArtist", "albumArtist", "displayAlbumArtist"] {
            if let Some(a) = s[field].as_str() { out.insert(norm(a)); out.insert(primary_artist(a)); }
        }
    }
    out
}

async fn related(st: &AppState, seed: &str, owned: &HashSet<String>, dismissed: &HashSet<String>, day: usize) -> Vec<(u64, String)> {
    let Some(found) = st.discover.get(&st.http, &format!("search/artist?limit=5&q={}", urlencoding::encode(seed))).await else { return Vec::new() };
    // Nom exact seulement : un homonyme approximatif donnerait une raison fausse.
    let Some(id) = found["data"].as_array().and_then(|l| l.iter().find(|a| norm(a["name"].as_str().unwrap_or("")) == norm(seed))).and_then(|a| a["id"].as_u64()) else { return Vec::new() };
    let Some(near) = st.discover.get(&st.http, &format!("artist/{id}/related?limit=20")).await else { return Vec::new() };
    let fresh: Vec<(u64, String)> = near["data"].as_array().map(Vec::as_slice).unwrap_or(&[]).iter()
        .filter_map(|a| Some((a["id"].as_u64()?, a["name"].as_str()?.to_string())))
        .filter(|(_, name)| { let k = norm(name); !unknown(&k) && !dismissed.contains(&k) && !owned.contains(&k) })
        .collect();
    turn(fresh, day, PER_SEED * 2)
}

async fn top_track(st: &AppState, artist: u64, songs: &[Value]) -> Option<(Value, String)> {
    let top = st.discover.get(&st.http, &format!("artist/{artist}/top?limit=5")).await?;
    top["data"].as_array()?.iter().find_map(|t| {
        let (id, title, name) = (t["id"].as_u64()?, t["title"].as_str()?, t["artist"]["name"].as_str()?);
        if match_local_loose(songs, name, title).is_some() { return None; }
        let cover = t["album"]["cover_big"].as_str().unwrap_or("").to_string();
        Some((json!({ "id": id, "title": title, "artist": name, "album": t["album"]["title"], "duration": t["duration"],
            "preview": t["preview"].as_str().is_some_and(|p| !p.is_empty()), "cover": !cover.is_empty() }), cover))
    })
}

async fn tracks(st: &AppState, seeds: &[&Seed], songs: &[Value], dismissed: &HashSet<String>, day: usize) -> Vec<Value> {
    let owned = owned_artists(songs);
    let near = futures_util::future::join_all(seeds.iter().map(|s| related(st, &s.name, &owned, dismissed, day))).await;
    // Un tour par artiste de départ, pour qu'aucun ne prenne toute la place.
    let (mut picked, mut used) = (Vec::new(), HashSet::new());
    for rank in 0..PER_SEED * 2 {
        for (seed, list) in seeds.iter().zip(&near) {
            if let Some((id, name)) = list.get(rank) { if picked.len() < SHOWN + 4 && used.insert(norm(name)) { picked.push((*seed, *id)); } }
        }
    }
    let found = futures_util::future::join_all(picked.iter().map(|(_, id)| top_track(st, *id, songs))).await;
    let mut out = Vec::new();
    let mut memory = st.discover.memory.lock().await;
    if memory.covers.len() > 2000 { memory.covers.clear(); }
    for ((seed, _), found) in picked.iter().zip(found) {
        let Some((mut track, cover)) = found else { continue };
        if dismissed.contains(&norm(track["artist"].as_str().unwrap_or(""))) { continue; }
        memory.covers.insert(track["id"].as_u64().unwrap_or(0), cover);
        track["because"] = json!(seed.name);
        track["why"] = json!(seed.why.code());
        out.push(track);
        if out.len() == SHOWN { break; }
    }
    out
}

/// D'autres albums d'un artiste que la personne a déjà, chez iTunes comme les pages d'album.
async fn albums(st: &AppState, artist: &str, songs: &[Value]) -> Vec<Value> {
    if unknown(&norm(artist)) { return Vec::new(); }
    let owned: HashSet<String> = songs.iter().map(|s| album_key(s["album"].as_str().unwrap_or(""))).collect();
    let url = format!("https://itunes.apple.com/search?term={}&entity=album&limit=20", urlencoding::encode(artist));
    let Ok(r) = st.http.get(url).timeout(Duration::from_secs(4)).send().await else { return Vec::new() };
    let Ok(v) = r.json::<Value>().await else { return Vec::new() };
    v["results"].as_array().cloned().unwrap_or_default().iter()
        .filter(|a| same_artist(a["artistName"].as_str().unwrap_or(""), artist)
            && !owned.contains(&album_key(a["collectionName"].as_str().unwrap_or(""))))
        .take(8)
        .map(|a| json!({
            "id": a["collectionId"], "title": a["collectionName"], "artist": a["artistName"],
            "cover": hd_artwork(a["artworkUrl100"].as_str().unwrap_or("")),
        })).collect()
}

pub async fn show(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
    let (nav, user) = personal_nav(&st, &headers).await?;
    let dismissed = st.discover.dismissed(&user);
    let hidden = dismissed.len();
    if !st.cfg.external_metadata { return Ok(Json(json!({ "enabled": false, "tracks": [], "albums": [], "hidden": 0 }))); }
    let songs = dedup_songs(all_library_songs(&st).await?);
    if songs.is_empty() { return Ok(Json(json!({ "enabled": true, "empty": true, "tracks": [], "albums": [], "hidden": hidden }))); }

    let mut marks: Vec<(String, u64, Why)> = Vec::new();
    let stats = load_all_stats(&st.data_dir)?.remove(&user).unwrap_or_default();
    for year in stats.years.values().rev().take(2) { marks.extend(year.artists().map(|(a, plays)| (a.to_string(), plays, Why::Listened))); }
    marks.extend(stats.recent.iter().map(|p| (p.artist.clone(), 1, Why::Listened)));
    let artist_of = |s: &Value| s["artist"].as_str().unwrap_or("").to_string();
    // Favoris et playlists sont un plus : leur absence ne prive pas des écoutes.
    marks.extend(favorites::songs(&nav, &user).await.unwrap_or_default().iter().map(|s| (artist_of(s), 3, Why::Favorite)));
    if let Ok(list) = nav.call(&user, "getPlaylists.view", &[]).await {
        let mine = list["playlists"]["playlist"].as_array().cloned().unwrap_or_default();
        for p in mine.iter().filter(|p| p["owner"].as_str().is_some_and(|o| o.eq_ignore_ascii_case(&user))).take(15) {
            let Some(id) = p["id"].as_str() else { continue };
            let Ok(full) = nav.call(&user, "getPlaylist.view", &[("id".into(), id.into())]).await else { continue };
            marks.extend(full["playlist"]["entry"].as_array().map(Vec::as_slice).unwrap_or(&[]).iter().map(|s| (artist_of(s), 1, Why::Playlist)));
        }
    }

    let day = (SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 86_400) as usize;
    let all = seeds(marks);
    let top = turn(all.iter().take(12).collect(), day, SEEDS);
    // Sans rien d'écouté, on garde un rayon d'albums d'après la bibliothèque, sans prétendre connaître les goûts.
    let of = match top.get(day % top.len().max(1)) {
        Some(s) => s.name.clone(),
        None => primary_display(songs[rand::thread_rng().gen_range(0..songs.len())]["artist"].as_str().unwrap_or("")),
    };
    let albums_job = async { if dismissed.contains(&norm(&of)) { Vec::new() } else { albums(&st, &of, &songs).await } };
    // Si Deezer traîne, mieux vaut répondre sans titres que faire attendre.
    let tracks_job = async { tokio::time::timeout(Duration::from_secs(7), tracks(&st, &top, &songs, &dismissed, day)).await.unwrap_or_default() };
    let (tracks, albums) = tokio::join!(tracks_job, albums_job);
    Ok(Json(json!({ "enabled": true, "personal": !top.is_empty(), "tracks": tracks, "albums": albums, "albumsOf": of, "hidden": hidden })))
}

#[derive(Deserialize)]
pub struct Dismiss { artist: String }

pub async fn dismiss(State(st): State<AppState>, headers: HeaderMap, Json(d): Json<Dismiss>) -> Result<Json<Value>, StatusCode> {
    let (_, user) = personal_nav(&st, &headers).await?;
    let key = norm(&d.artist);
    if key.is_empty() || key.len() > 200 { return Err(StatusCode::BAD_REQUEST); }
    st.discover.change(&user, |mine| { if !mine.contains(&key) && mine.len() < 1000 { mine.push(key.clone()); } }).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn restore(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
    let (_, user) = personal_nav(&st, &headers).await?;
    st.discover.forget(&user).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Les adresses viennent de Deezer, mais on ne relaie que son réseau d'images et d'extraits.
async fn media(st: &AppState, url: &str, max: usize) -> Result<Bytes, StatusCode> {
    let host = reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).ok_or(StatusCode::BAD_GATEWAY)?;
    if host.ends_with(".dzcdn.net") { return Ok(safe_fetch::bytes(url, max).await?.into()); }
    // Essais : un faux Deezer sert ses propres fichiers.
    if st.discover.base != DEEZER && url.starts_with(&format!("{}/", st.discover.base)) {
        let r = st.http.get(url).timeout(Duration::from_secs(5)).send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
        return r.error_for_status().map_err(|_| StatusCode::BAD_GATEWAY)?.bytes().await.map_err(|_| StatusCode::BAD_GATEWAY);
    }
    Err(StatusCode::BAD_GATEWAY)
}

pub async fn cover(State(st): State<AppState>, UrlPath(id): UrlPath<u64>) -> Result<Response, StatusCode> {
    let url = st.discover.memory.lock().await.covers.get(&id).cloned().ok_or(StatusCode::NOT_FOUND)?;
    let data = media(&st, &url, 2 * 1024 * 1024).await?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "private, max-age=86400")], data).into_response())
}

/// « bytes=a-b » demandé par le lecteur ; Safari refuse de lire un son sans cela.
fn range(h: &HeaderMap, len: usize) -> Option<(usize, usize)> {
    let (a, b) = h.get(header::RANGE)?.to_str().ok()?.strip_prefix("bytes=")?.split_once('-')?;
    let end = if b.is_empty() { len.checked_sub(1)? } else { b.parse::<usize>().ok()?.min(len.checked_sub(1)?) };
    let start = if a.is_empty() { len.saturating_sub(b.parse().ok()?) } else { a.parse().ok()? };
    let end = if a.is_empty() { len - 1 } else { end };
    (start <= end).then_some((start, end))
}

pub async fn preview(State(st): State<AppState>, headers: HeaderMap, UrlPath(id): UrlPath<u64>) -> Result<Response, StatusCode> {
    let kept = { let m = st.discover.memory.lock().await;
        if !m.covers.contains_key(&id) { return Err(StatusCode::NOT_FOUND); }
        m.previews.iter().find(|(i, _)| *i == id).map(|(_, b)| b.clone()) };
    let data = match kept {
        Some(b) => b,
        None => {
            // L'adresse d'un extrait expire vite : on la redemande au moment de l'écoute.
            let t: Value = st.http.get(format!("{}/track/{id}", st.discover.base)).timeout(Duration::from_secs(4)).send().await
                .map_err(|_| StatusCode::BAD_GATEWAY)?.json().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
            let b = media(&st, t["preview"].as_str().filter(|u| !u.is_empty()).ok_or(StatusCode::NOT_FOUND)?, 3 * 1024 * 1024).await?;
            let mut m = st.discover.memory.lock().await;
            m.previews.push_front((id, b.clone()));
            m.previews.truncate(12);
            b
        }
    };
    let total = data.len();
    let common = [(header::CONTENT_TYPE, "audio/mpeg".to_string()), (header::ACCEPT_RANGES, "bytes".to_string()), (header::CACHE_CONTROL, "private, max-age=600".to_string())];
    Ok(match range(&headers, total) {
        Some((a, b)) => (StatusCode::PARTIAL_CONTENT, common, [(header::CONTENT_RANGE, format!("bytes {a}-{b}/{total}"))], data.slice(a..=b)).into_response(),
        None => (common, data).into_response(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::IntoFuture;

    #[test]
    fn seeds_are_ranked_and_keep_the_strongest_reason() {
        let s = seeds([("Lune Rousse", 1, Why::Playlist), ("Lune Rousse & Invité", 2, Why::Listened), ("Vent d'Est", 3, Why::Favorite),
            ("Unknown Artist", 50, Why::Listened), ("Various Artists", 9, Why::Listened), ("Jamais", 0, Why::Listened)]
            .map(|(a, w, y)| (a.to_string(), w, y)));
        assert_eq!(s.iter().map(|s| (s.name.as_str(), s.score, s.why)).collect::<Vec<_>>(),
            [("Lune Rousse", 3, Why::Listened), ("Vent d'Est", 3, Why::Favorite)]);
    }

    #[test]
    fn the_daily_turn_never_loses_or_repeats() {
        assert_eq!(turn(vec![1, 2, 3], 4, 2), [2, 3]);
        assert_eq!(turn(vec![1], 7, 5), [1]);
        assert!(turn(Vec::<u8>::new(), 3, 2).is_empty());
    }

    #[test]
    fn library_artists_include_featured_and_album_artists() {
        let o = owned_artists(&[json!({"artist": "Lune Rousse feat. Nova", "albumArtist": "Collectif Été"})]);
        for name in ["lune rousse", "lune rousse feat nova", "collectif ete"] { assert!(o.contains(name), "{name}"); }
    }

    #[test]
    fn audio_ranges() {
        let h = |v: &str| { let mut h = HeaderMap::new(); h.insert(header::RANGE, v.parse().unwrap()); h };
        assert_eq!(range(&h("bytes=0-1"), 100), Some((0, 1)));
        assert_eq!(range(&h("bytes=90-"), 100), Some((90, 99)));
        assert_eq!(range(&h("bytes=-10"), 100), Some((90, 99)));
        assert_eq!(range(&h("bytes=0-500"), 100), Some((0, 99)));
        assert_eq!(range(&h("bytes=200-"), 100), None);
        assert_eq!(range(&h("bytes=0-"), 0), None);
    }

    #[tokio::test]
    async fn dismissals_stay_with_their_account() {
        let dir = std::env::temp_dir().join(format!("discover-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(dir.join("discover-dismissed.json"), DEEZER.into());
        s.change("alice", |m| m.push("nova".into())).await.unwrap();
        s.change("bob", |m| m.push("vent".into())).await.unwrap();
        assert_eq!(s.dismissed("alice"), HashSet::from(["nova".to_string()]));
        s.forget("alice").await.unwrap();
        assert!(s.dismissed("alice").is_empty() && s.dismissed("bob").contains("vent"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Faux Deezer local : un artiste connu, trois artistes proches, un titre chacun.
    async fn fake() -> String {
        use axum::{extract::Query, routing::get, Router};
        let app = Router::new()
            .route("/search/artist", get(|Query(q): Query<HashMap<String, String>>| async move {
                Json(json!({ "data": if q["q"] == "Lune Rousse" { json!([{ "id": 9, "name": "Lune Rousses" }, { "id": 1, "name": "Lune Rousse" }]) } else { json!([]) } })) }))
            .route("/artist/:id/related", get(|UrlPath(id): UrlPath<u64>| async move {
                assert_eq!(id, 1, "nom exact attendu");
                Json(json!({ "data": [{ "id": 2, "name": "Déjà Là" }, { "id": 3, "name": "Nova Claire" }, { "id": 4, "name": "Écarté" }, { "id": 5, "name": "Titre Connu" }] })) }))
            .route("/artist/:id/top", get(|UrlPath(id): UrlPath<u64>| async move {
                let (name, title) = match id { 3 => ("Nova Claire", "Aube"), 5 => ("Titre Connu", "Déjà pris"), _ => panic!("artiste à ne pas demander : {id}") };
                Json(json!({ "data": [{ "id": id * 10, "title": title, "duration": 200, "preview": "x", "artist": { "name": name }, "album": { "title": "A", "cover_big": "" } }] })) }));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        tokio::spawn(axum::serve(tokio::net::TcpListener::from_std(listener).unwrap(), app).into_future());
        format!("http://{address}")
    }

    fn state(base: String) -> AppState {
        let mut st = crate::device_isolation_tests::test_state();
        st.discover = std::sync::Arc::new(Store::open(std::env::temp_dir().join("ecartes-absents.json"), base));
        st
    }

    #[tokio::test]
    async fn only_new_artists_and_new_titles_are_proposed_with_their_reason() {
        let st = state(fake().await);
        let seed = Seed { name: "Lune Rousse".into(), score: 5, why: Why::Favorite };
        let songs = [json!({"artist": "Lune Rousse", "title": "Soir"}), json!({"artist": "Déjà Là", "title": "x"}),
            // Le même titre, rangé sous un autre nom d'artiste principal : présent quand même.
            json!({"id": "c", "artist": "Titre Connu", "title": "Déjà pris"})];
        let owned: Vec<Value> = songs[..2].to_vec();
        let out = tracks(&st, &[&seed], &owned, &HashSet::from(["ecarte".to_string()]), 0).await;
        assert_eq!(out.iter().map(|t| t["artist"].as_str().unwrap()).collect::<Vec<_>>(), ["Nova Claire", "Titre Connu"]);
        assert_eq!((out[0]["because"].as_str(), out[0]["why"].as_str()), (Some("Lune Rousse"), Some("favorite")));
        assert!(top_track(&st, 5, &songs).await.is_none(), "un titre déjà présent n'est pas proposé");
    }

    #[tokio::test]
    async fn a_broken_source_gives_nothing_quickly_and_is_not_retried_at_once() {
        let closed = { let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); format!("http://{}", l.local_addr().unwrap()) };
        let st = state(closed);
        let seed = Seed { name: "Lune Rousse".into(), score: 1, why: Why::Listened };
        let start = Instant::now();
        assert!(tracks(&st, &[&seed], &[], &HashSet::new(), 0).await.is_empty());
        assert!(start.elapsed() < Duration::from_secs(4));
        assert!(st.discover.memory.lock().await.down.is_some());
        assert!(st.discover.get(&st.http, "artist/1/top?limit=5").await.is_none());
    }

    #[tokio::test]
    async fn previews_only_exist_for_proposed_titles_and_answer_ranges() {
        let st = state("http://127.0.0.1:1".into());
        assert_eq!(preview(State(st.clone()), HeaderMap::new(), UrlPath(7)).await.unwrap_err(), StatusCode::NOT_FOUND);
        st.discover.memory.lock().await.covers.insert(7, String::new());
        st.discover.memory.lock().await.previews.push_front((7, Bytes::from_static(b"0123456789")));
        let mut h = HeaderMap::new();
        h.insert(header::RANGE, "bytes=2-4".parse().unwrap());
        let r = preview(State(st.clone()), h, UrlPath(7)).await.unwrap();
        assert_eq!((r.status(), r.headers()[header::CONTENT_RANGE].to_str().unwrap()), (StatusCode::PARTIAL_CONTENT, "bytes 2-4/10"));
        assert_eq!(axum::body::to_bytes(r.into_body(), 100).await.unwrap(), "234");
        assert!(media(&st, "https://evil.example/x.mp3", 10).await.is_err());
    }
}
