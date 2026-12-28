use std::collections::{HashMap,HashSet};
use serde_json::Value;

/// Build a bounded mix from an individual's history and the shared library.
pub fn select(songs: &[Value], counts: &HashMap<String,u64>, recent: &[String], limit: usize) -> Vec<Value> {
    let recent: HashSet<&str> = recent.iter().map(String::as_str).collect();
    let mut artists: HashMap<String,u64> = HashMap::new();
    for song in songs {
        if let (Some(id), Some(artist)) = (song["id"].as_str(), song["artist"].as_str()) {
            *artists.entry(artist.to_lowercase()).or_default() += counts.get(id).copied().unwrap_or(0);
        }
    }
    let mut seen = HashSet::new();
    let mut candidates: Vec<(i64,String,Value)> = songs.iter().filter_map(|song| {
        let id = song["id"].as_str()?.to_string();
        if !seen.insert(id.clone()) { return None; }
        let artist = song["artist"].as_str().unwrap_or("").to_lowercase();
        let own = counts.get(&id).copied().unwrap_or(0).min(10) as i64;
        let preference = artists.get(&artist).copied().unwrap_or(0).min(20) as i64;
        let penalty = if recent.contains(id.as_str()) { 100 } else { 0 };
        Some((preference * 3 + own - penalty, id, song.clone()))
    }).collect();
    candidates.sort_by(|a,b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    candidates.into_iter().take(limit.min(100)).map(|x| x.2).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn personal_history_and_recent_tracks_change_ranking_and_remove_duplicates() {
        let songs = vec![serde_json::json!({"id":"1","artist":"A"}), serde_json::json!({"id":"2","artist":"B"}), serde_json::json!({"id":"2","artist":"B"})];
        let a = select(&songs, &HashMap::from([("1".into(), 4)]), &[], 20);
        let b = select(&songs, &HashMap::from([("2".into(), 4)]), &["2".into()], 20);
        assert_eq!(a.len(), 2); assert_eq!(a[0]["id"], "1"); assert_eq!(b[0]["id"], "1");
        assert_eq!(select(&songs, &HashMap::from([("2".into(), 4)]), &[], 20)[0]["id"], "2");
    }
}
