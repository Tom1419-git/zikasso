//! Récapitulatif de l'année, propre à chaque compte : ce qui a vraiment été écouté.
use crate::{all_library_songs, dedup_songs, get_username, load_all_stats, save_all_stats, AppState};
use axum::{extract::{Query, State}, http::{HeaderMap, StatusCode}, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::{BTreeSet, HashMap}, time::{SystemTime, UNIX_EPOCH}};

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Year {
    plays: u64,
    seconds: u64,
    /// Secondes par mois, puis par heure de la journée.
    months: [u64; 12],
    hours: [u64; 24],
    /// Jours avec de la musique, de 0101 à 1231.
    days: BTreeSet<u16>,
    tracks: HashMap<String, Track>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Track { title: String, artist: String, plays: u64, seconds: u64 }

#[derive(Deserialize)]
pub struct Heard { id: String, title: String, artist: String, #[serde(default)] duration: u64, /** Secondes réellement entendues. */ seconds: u64, /** Minutes d'avance sur l'heure universelle. */ #[serde(default)] offset: i64 }

/// (année, mois, jour, heure) à l'endroit où se trouve la personne.
fn local(ts: i64, offset: i64) -> (i64, usize, usize, usize) {
    let t = ts + offset.clamp(-14 * 60, 14 * 60) * 60;
    let (days, hour) = (t.div_euclid(86_400), t.rem_euclid(86_400) / 3600);
    // Calendrier civil, d'après l'algorithme de Howard Hinnant.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month as usize, (doy - (153 * mp + 2) / 5 + 1) as usize, hour as usize)
}
fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) }

impl Year {
    /// Artiste et nombre d'écoutes de chaque titre de l'année.
    pub fn artists(&self) -> impl Iterator<Item = (&str, u64)> { self.tracks.values().map(|t| (t.artist.as_str(), t.plays)) }

    fn add(&mut self, h: &Heard, month: usize, day: usize, hour: usize) {
        // Une écoute compte à partir de 30 secondes, ou de la moitié d'un titre court.
        let played = h.seconds >= 30 || (h.duration > 0 && h.seconds * 2 >= h.duration);
        self.seconds += h.seconds;
        self.months[month - 1] += h.seconds;
        self.hours[hour] += h.seconds;
        self.days.insert((month * 100 + day) as u16);
        let t = self.tracks.entry(h.id.clone()).or_default();
        (t.title, t.artist) = (h.title.clone(), h.artist.clone());
        t.seconds += h.seconds;
        if played { self.plays += 1; t.plays += 1; }
    }
}

pub async fn heard(State(st): State<AppState>, headers: HeaderMap, Json(h): Json<Heard>) -> Result<Json<Value>, StatusCode> {
    if h.id.is_empty() || h.id.len() > 200 || h.title.len() > 1000 || h.artist.len() > 1000 || h.seconds > 86_400 || h.duration > 86_400 { return Err(StatusCode::BAD_REQUEST); }
    if h.seconds == 0 { return Ok(Json(json!({ "ok": true }))); }
    let (year, month, day, hour) = local(now(), h.offset);
    let _guard = st.stats_lock.lock().await;
    let mut all = load_all_stats(&st.data_dir)?;
    all.entry(get_username(&headers)).or_default().years.entry(year.to_string()).or_default().add(&h, month, day, hour);
    save_all_stats(&st.data_dir, &all)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct Which { year: Option<String> }

pub async fn show(State(st): State<AppState>, headers: HeaderMap, Query(q): Query<Which>) -> Result<Json<Value>, StatusCode> {
    let mine = load_all_stats(&st.data_dir)?.remove(&get_username(&headers)).unwrap_or_default().years;
    let years: Vec<&String> = mine.keys().rev().collect();
    let year = q.year.filter(|y| mine.contains_key(y)).or_else(|| years.first().map(|y| y.to_string())).unwrap_or_else(|| local(now(), 0).0.to_string());
    let data = mine.get(&year).cloned().unwrap_or_default();
    let library = dedup_songs(all_library_songs(&st).await.unwrap_or_default());
    let mut out = summary(&data, &library);
    out["year"] = year.into();
    out["years"] = json!(years);
    Ok(Json(out))
}

/// Nom, puis secondes et titre dont la pochette le représente.
type Totals = HashMap<String, (u64, String)>;
fn ranked(m: Totals, n: usize) -> Vec<Value> {
    let mut v: Vec<_> = m.into_iter().filter(|x| !x.0.is_empty()).collect();
    v.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then_with(|| a.0.cmp(&b.0)));
    v.into_iter().take(n).map(|(name, (seconds, cover))| json!({ "name": name, "seconds": seconds, "cover": cover })).collect()
}

fn summary(y: &Year, library: &[Value]) -> Value {
    let songs: HashMap<&str, &Value> = library.iter().filter_map(|s| Some((s["id"].as_str()?, s))).collect();
    let mut tracks: Vec<(&String, &Track)> = y.tracks.iter().collect();
    tracks.sort_by(|a, b| (b.1.plays, b.1.seconds).cmp(&(a.1.plays, a.1.seconds)).then_with(|| a.0.cmp(b.0)));
    // Du plus au moins écouté : la première pochette rencontrée représente l'artiste.
    let mut artists: Totals = HashMap::new();
    let mut genres: Totals = HashMap::new();
    for (id, t) in &tracks {
        artists.entry(t.artist.clone()).or_insert_with(|| (0, id.to_string())).0 += t.seconds;
        if let Some(g) = songs.get(id.as_str()).and_then(|s| s["genre"].as_str()) { genres.entry(g.to_string()).or_insert_with(|| (0, id.to_string())).0 += t.seconds; }
    }
    let top: Vec<Value> = tracks.iter().filter(|t| t.1.plays > 0).take(5).map(|(id, t)| json!({ "id": id, "title": t.title, "artist": t.artist, "plays": t.plays, "here": songs.contains_key(id.as_str()) })).collect();
    let listen: Vec<&Value> = tracks.iter().filter(|t| t.1.plays > 0).filter_map(|(id, _)| songs.get(id.as_str()).copied()).take(50).collect();
    json!({ "plays": y.plays, "seconds": y.seconds, "days": y.days.len(), "months": y.months, "hours": y.hours,
        "artist_count": artists.keys().filter(|a| !a.is_empty()).count(), "track_count": y.tracks.len(),
        "tracks": top, "artists": ranked(artists, 5), "genres": ranked(genres, 4), "songs": listen })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn heard(id: &str, artist: &str, duration: u64, seconds: u64) -> Heard { Heard { id: id.into(), title: id.into(), artist: artist.into(), duration, seconds, offset: 0 } }
    #[test]
    fn dates_follow_the_listener() {
        assert_eq!(local(0, 0), (1970, 1, 1, 0));
        assert_eq!(local(1_709_164_800, 0), (2024, 2, 29, 0));
        let eve = 1_798_759_800; // 31 décembre 2026, 23 h 30 en heure universelle
        assert_eq!(local(eve, 0), (2026, 12, 31, 23));
        assert_eq!(local(eve, 60), (2027, 1, 1, 0));
        assert_eq!(local(eve, 99_999), (2027, 1, 1, 13), "décalage borné");
    }
    #[test]
    fn only_real_listening_counts() {
        let mut y = Year::default();
        y.add(&heard("a", "A", 200, 10), 3, 1, 8); // titre passé
        y.add(&heard("b", "B", 200, 180), 3, 1, 21);
        y.add(&heard("b", "B", 200, 40), 4, 2, 21);
        y.add(&heard("c", "A", 20, 12), 4, 2, 21); // titre court
        let s = summary(&y, &[json!({ "id": "b", "genre": "Jazz" })]);
        assert_eq!((s["plays"].as_u64(), s["seconds"].as_u64(), s["days"].as_u64()), (Some(3), Some(242), Some(2)));
        assert_eq!((s["months"][2].as_u64(), s["months"][3].as_u64(), s["hours"][21].as_u64()), (Some(190), Some(52), Some(232)));
        assert_eq!((s["tracks"][0]["id"].as_str(), s["tracks"][0]["plays"].as_u64(), s["tracks"].as_array().unwrap().len()), (Some("b"), Some(2), 2));
        assert_eq!((s["artists"][0]["name"].as_str(), s["genres"][0]["name"].as_str(), s["songs"].as_array().unwrap().len()), (Some("B"), Some("Jazz"), 1));
        let back: Year = serde_json::from_str(&serde_json::to_string(&y).unwrap()).unwrap();
        assert_eq!((back.seconds, back.days.len()), (242, 2));
    }
}
