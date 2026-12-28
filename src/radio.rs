//! Radio : une suite de titres proches d'un titre de départ, tirée de la seule bibliothèque.
use crate::{all_library_songs, dedup_songs, favorites, load_all_stats, personal_nav, AppState};
use axum::{extract::State, http::{HeaderMap, StatusCode}, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const LENGTH: usize = 25;

#[derive(Deserialize)]
pub struct Req { id: String, /** Titres déjà dans la file. */ #[serde(default)] exclude: Vec<String> }

pub async fn next(State(st): State<AppState>, headers: HeaderMap, Json(req): Json<Req>) -> Result<Json<Value>, StatusCode> {
    if req.exclude.len() > 5000 { return Err(StatusCode::BAD_REQUEST); }
    let (nav, me) = personal_nav(&st, &headers).await?;
    let all = all_library_songs(&st).await?;
    let seed = all.iter().find(|s| s["id"].as_str() == Some(&req.id)).cloned().ok_or(StatusCode::NOT_FOUND)?;
    let favs: HashSet<String> = favorites::songs(&nav, &me).await.unwrap_or_default().iter().filter_map(|s| s["id"].as_str().map(String::from)).collect();
    let counts = load_all_stats(&st.data_dir)?.remove(&me).unwrap_or_default().track_counts;
    Ok(Json(json!({ "songs": select(&seed, &dedup_songs(all), &favs, &counts, &req.exclude, LENGTH) })))
}

fn artist(s: &Value) -> String { s["artist"].as_str().unwrap_or("").trim().to_lowercase() }
/// Un titre peut porter plusieurs genres, dans une liste ou séparés par une virgule.
fn genres(s: &Value) -> HashSet<String> {
    let list = s["genres"].as_array().into_iter().flatten().filter_map(|g| g["name"].as_str().or(g.as_str()));
    list.chain(s["genre"].as_str()).flat_map(|g| g.split([',', ';', '/'])).map(|g| g.trim().to_lowercase()).filter(|g| !g.is_empty()).collect()
}
/// Poids d'un titre : ressemblance avec le départ, puis goûts de la personne.
fn weight(seed: &Value, s: &Value, favs: &HashSet<String>, counts: &HashMap<String, u64>) -> f64 {
    let id = s["id"].as_str().unwrap_or("");
    let mut w = 1.0;
    if !artist(s).is_empty() && artist(s) == artist(seed) { w += 5.0; }
    if !genres(seed).is_disjoint(&genres(s)) { w += 6.0; }
    if let (Some(a), Some(b)) = (seed["year"].as_i64().filter(|y| *y > 0), s["year"].as_i64().filter(|y| *y > 0)) {
        w += match (a - b).abs() { 0..=3 => 2.0, 4..=8 => 1.0, _ => 0.0 };
    }
    // Les goûts départagent des titres proches, sans amener à eux seuls un titre sans rapport.
    if w > 1.0 { if favs.contains(id) { w += 1.5; } w += counts.get(id).copied().unwrap_or(0).min(3) as f64 * 0.4; }
    w * w
}

fn select(seed: &Value, songs: &[Value], favs: &HashSet<String>, counts: &HashMap<String, u64>, exclude: &[String], n: usize) -> Vec<Value> {
    let start = seed["id"].as_str().unwrap_or("");
    // Petite bibliothèque : une fois tout entendu, seuls les derniers titres restent écartés.
    let known: HashSet<&str> = exclude.iter().map(String::as_str).chain([start]).collect();
    let last: HashSet<&str> = exclude.iter().rev().take(songs.len() / 2).map(String::as_str).chain([start]).collect();
    // Tirage pondéré sans remise : chaque titre tire un nombre, d'autant plus grand qu'il est proche.
    let draw = |skip: &HashSet<&str>, n: usize| -> Vec<&Value> {
        let mut d: Vec<(f64, &Value)> = songs.iter().filter(|s| s["id"].as_str().is_some_and(|id| !skip.contains(id)))
            .map(|s| (rand::random::<f64>().max(1e-12).powf(1.0 / weight(seed, s, favs, counts)), s)).collect();
        d.sort_by(|a, b| b.0.total_cmp(&a.0));
        d.into_iter().take(n).map(|x| x.1).collect()
    };
    let mut left = draw(&known, n);
    if left.len() < n {
        let skip: HashSet<&str> = last.into_iter().chain(left.iter().filter_map(|s| s["id"].as_str())).collect();
        left.extend(draw(&skip, n - left.len()));
    }
    // Jamais plus de deux titres du même artiste à la suite, si un autre est disponible.
    let mut out: Vec<Value> = Vec::new();
    while !left.is_empty() {
        let end = out.len();
        let tired = if end >= 2 && artist(&out[end - 1]) == artist(&out[end - 2]) { Some(artist(&out[end - 1])) } else { None };
        let i = left.iter().position(|s| Some(artist(s)) != tired).unwrap_or(0);
        out.push(left.remove(i).clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn song(i: usize, artist: &str, genre: &str, year: u32) -> Value { json!({ "id": format!("{artist}{i}"), "artist": artist, "genre": genre, "year": year }) }
    fn run(seed: &Value, songs: &[Value], exclude: &[String], n: usize) -> Vec<Value> { select(seed, songs, &HashSet::new(), &HashMap::new(), exclude, n) }
    #[test]
    fn close_songs_come_first_without_the_seed_or_known_ones() {
        let mut songs: Vec<Value> = (0..40).map(|i| song(i, ["A", "B", "C", "D"][i % 4], "Jazz; Soul", 1970)).collect();
        songs.extend((0..200).map(|i| song(i, "Z", "Metal", 2020)));
        let near: usize = (0..50).map(|_| run(&songs[0], &songs, &["B1".into()], 20)).map(|r| {
            assert_eq!(r.len(), 20);
            assert!(r.iter().all(|s| s["id"] != "A0" && s["id"] != "B1"));
            assert_eq!(r.iter().map(|s| s["id"].to_string()).collect::<HashSet<_>>().len(), 20, "sans doublon");
            r.iter().filter(|s| s["artist"] != "Z").count()
        }).sum();
        assert!(near > 700, "{near} titres proches sur 1000");
    }
    #[test]
    fn no_artist_plays_three_times_in_a_row() {
        let songs: Vec<Value> = (0..30).map(|i| song(i, if i % 3 == 0 { "B" } else { "A" }, "Pop", 2000)).collect();
        for _ in 0..50 {
            let r = run(&songs[0], &songs, &[], 12);
            for i in 2..r.len() {
                let same = r[i - 2]["artist"] == r[i - 1]["artist"] && r[i - 1]["artist"] == r[i]["artist"];
                assert!(!same || r[i..].iter().all(|s| s["artist"] == r[i]["artist"]), "un autre artiste était disponible");
            }
        }
    }
    #[test]
    fn works_without_tags_and_never_runs_dry() {
        let songs: Vec<Value> = (0..6).map(|i| json!({ "id": i.to_string() })).collect();
        assert_eq!(run(&songs[0], &songs, &[], 25).len(), 5);
        let all: Vec<String> = (0..6).map(|i| i.to_string()).collect();
        let again = run(&songs[0], &songs, &all, 25);
        assert!(!again.is_empty() && again.iter().all(|s| s["id"] != "5"), "les derniers entendus attendent");
    }
}
