//! Favoris : ce sont les favoris de Navidrome, propres à chaque compte.
//! Ils se présentent comme une playlist d'identifiant fixe, qu'on ne peut ni renommer ni supprimer.
use crate::{nav_identity::NavIdentityClient, personal_nav, AppState};
use axum::{extract::State, http::{HeaderMap, StatusCode}, Json};
use serde::Deserialize;
use serde_json::{json, Value};

pub const ID: &str = "favoris";

/// Titres favoris, du plus récent au plus ancien.
pub async fn songs(nav: &NavIdentityClient, owner: &str) -> Result<Vec<Value>, StatusCode> {
    let mut r = nav.call(owner, "getStarred2.view", &[]).await?;
    let mut list = match r["starred2"]["song"].take() { Value::Array(a) => a, _ => Vec::new() };
    list.sort_by(|a, b| b["starred"].as_str().unwrap_or("").cmp(a["starred"].as_str().unwrap_or("")));
    Ok(list)
}

pub fn card(songs: &[Value]) -> Value {
    json!({ "id": ID, "name": "Favoris", "favorites": true, "customCover": "/favoris.svg", "songCount": songs.len(),
        "duration": songs.iter().filter_map(|s| s["duration"].as_u64()).sum::<u64>() })
}

pub fn ids(songs: &[Value]) -> Vec<&str> { songs.iter().filter_map(|s| s["id"].as_str()).collect() }

pub async fn set(nav: &NavIdentityClient, owner: &str, ids: Vec<String>, on: bool) -> Result<Value, StatusCode> {
    if ids.is_empty() { return Ok(json!({ "ok": true })); }
    if ids.len() > 1000 || ids.iter().any(|i| i.is_empty() || i.len() > 100) { return Err(StatusCode::BAD_REQUEST); }
    let params: Vec<_> = ids.into_iter().map(|i| ("id".to_string(), i)).collect();
    // Par paquets : l'adresse de la requête a une longueur limitée.
    for part in params.chunks(50) { nav.call(owner, if on { "star.view" } else { "unstar.view" }, part).await?; }
    Ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
pub struct Change { id: String, on: bool }

pub async fn change(State(st): State<AppState>, headers: HeaderMap, Json(c): Json<Change>) -> Result<Json<Value>, StatusCode> {
    let (nav, owner) = personal_nav(&st, &headers).await?;
    set(&nav, &owner, vec![c.id], c.on).await.map(Json)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_card_counts_songs_and_cannot_be_confused_with_a_navidrome_id() {
        let s = [json!({"id": "a", "duration": 10}), json!({"id": "b", "duration": 5})];
        let c = card(&s);
        assert_eq!((c["songCount"].as_u64(), c["duration"].as_u64()), (Some(2), Some(15)));
        assert_eq!(ids(&s), ["a", "b"]);
        assert!(ID.len() < 22, "les identifiants de Navidrome ont 22 caractères");
    }
}
