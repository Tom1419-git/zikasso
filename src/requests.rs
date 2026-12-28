//! Pure request coalescing model; callers must serialize updates durably.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Destination { pub owner: String, pub playlist_id: Option<String> }
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Request { pub artist: String, pub title: String, pub destinations: Vec<Destination> }
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Requests { pub active: BTreeMap<String, Request> }
fn canonical(s: &str) -> String { s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase() }
pub fn key(artist: &str, title: &str) -> String {
    let a = canonical(artist); let t = canonical(title);
    format!("{}:{}{}", a.len(), a, t)
}
impl Requests {
    // Exact normalized matching intentionally keeps live, remix and album versions distinct.
    pub fn insert(&mut self, artist: &str, title: &str, dest: Destination) -> Result<bool, &'static str> {
        if artist.trim().is_empty() || title.trim().is_empty() || dest.owner.trim().is_empty() { return Err("missing identity or track"); }
        let key = key(artist, title);
        if let Some(item) = self.active.get_mut(&key) {
            let reactivated = item.destinations.is_empty();
            if !item.destinations.contains(&dest) { item.destinations.push(dest); }
            Ok(reactivated)
        } else {
            self.active.insert(key, Request { artist: artist.trim().into(), title: title.trim().into(), destinations: vec![dest] });
            Ok(true)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_track_keeps_each_users_playlist_without_second_search() {
        let mut q = Requests::default();
        let a = Destination { owner:"alice".into(), playlist_id:Some("a".into()) };
        let b = Destination { owner:"bob".into(), playlist_id:Some("b".into()) };
        assert!(q.insert("Artist", "The Track", a.clone()).unwrap());
        assert!(!q.insert("artist", " The  Track ", b.clone()).unwrap());
        assert!(!q.insert("artist", "the track", a).unwrap());
        assert_eq!(q.active.values().next().unwrap().destinations, vec![Destination { owner:"alice".into(),playlist_id:Some("a".into()) }, b]);
        assert!(q.insert("Artist", "The Track (live)", Destination { owner:"bob".into(),playlist_id:None }).unwrap());
        assert_eq!(q.active.len(), 2);
        let json = serde_json::to_string(&q).unwrap();
        assert_eq!(serde_json::from_str::<Requests>(&json).unwrap().active.len(), 2);
    }
}

/// Serializes request registration and persists every accepted destination before
/// returning to the caller. The acquisition worker recovers pending destinations from this journal.
pub struct Journal {
    path: std::path::PathBuf,
    state: tokio::sync::Mutex<Requests>,
}
impl Journal {
    pub fn open(path: std::path::PathBuf) -> std::io::Result<Self> {
        let state = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(std::io::Error::other)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Requests::default(),
            Err(e) => return Err(e),
        };
        Ok(Self { path, state: tokio::sync::Mutex::new(state) })
    }
    fn persist(&self, next: &Requests) -> std::io::Result<std::path::PathBuf> {
        use std::io::Write;
        let data = serde_json::to_vec(next).map_err(std::io::Error::other)?;
        let parent = self.path.parent().ok_or_else(|| std::io::Error::other("missing parent"))?;
        std::fs::create_dir_all(parent)?;
        let temp = parent.join(format!(".requests-{:016x}.tmp", rand::random::<u64>()));
        let save = || -> std::io::Result<()> {
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; opts.mode(0o600); }
            let mut file = opts.open(&temp)?;
            file.write_all(&data)?;
            file.sync_all()?;
            std::fs::rename(&temp, &self.path)?;
            Ok(())
        };
        if let Err(e) = save() { let _ = std::fs::remove_file(temp); return Err(e); }
        Ok(parent.to_path_buf())
    }
    pub async fn insert(&self, artist: &str, title: &str, dest: Destination) -> std::io::Result<bool> {
        let mut guard = self.state.lock().await;
        let mut next = guard.clone();
        let created = next.insert(artist, title, dest).map_err(std::io::Error::other)?;
        let parent = self.persist(&next)?;
        *guard = next;
        std::fs::File::open(parent)?.sync_all()?;
        Ok(created)
    }
    /// Removes a completed job only when no destination was added meanwhile.
    pub async fn remove_if_unchanged(&self, expected: &Request) -> std::io::Result<bool> {
        let mut guard = self.state.lock().await;
        let k = key(&expected.artist, &expected.title);
        if guard.active.get(&k) != Some(expected) { return Ok(false); }
        let mut next = guard.clone();
        next.active.remove(&k);
        let parent = self.persist(&next)?;
        *guard = next;
        std::fs::File::open(parent)?.sync_all()?;
        Ok(true)
    }

    /// Persist an empty tombstone for the last requester, preventing crash recovery
    /// from resurrecting a cancelled queued request.
    pub async fn detach_shared(&self, artist: &str, title: &str, owner: &str) -> std::io::Result<Option<bool>> {
        let mut guard = self.state.lock().await;
        let mut next = guard.clone();
        let Some(job) = next.active.get_mut(&key(artist, title)) else { return Ok(None) };
        if !job.destinations.iter().any(|d| d.owner == owner) { return Ok(Some(false)); }
        job.destinations.retain(|d| d.owner != owner);
        let parent = self.persist(&next)?;
        *guard = next;
        std::fs::File::open(parent)?.sync_all()?;
        Ok(Some(true))
    }
    pub async fn snapshot(&self) -> Requests { self.state.lock().await.clone() }
}

#[cfg(test)]
mod journal_tests {
    use super::*;
    #[tokio::test]
    async fn concurrent_requests_survive_reopen_without_duplicate_jobs() {
        let dir = std::env::temp_dir().join(format!("app-journal-test-{:016x}", rand::random::<u64>()));
        let path = dir.join("requests.json");
        let journal = std::sync::Arc::new(Journal::open(path.clone()).unwrap());
        let mut jobs = Vec::new();
        for i in 0..12 {
            let j = journal.clone();
            jobs.push(tokio::spawn(async move { j.insert("Artist", "Song", Destination { owner:format!("user{i}"), playlist_id:None }).await.unwrap() }));
        }
        let mut created = 0;
        for j in jobs { if j.await.unwrap() { created += 1; } }
        assert_eq!(created, 1);
        drop(journal);
        let reopened = Journal::open(path).unwrap();
        let state = reopened.snapshot().await;
        assert_eq!(state.active.len(), 1);
        assert_eq!(state.active.values().next().unwrap().destinations.len(), 12);
        let earlier = state.active.values().next().unwrap().clone();
        reopened.insert("Artist", "Song", Destination { owner:"late".into(), playlist_id:None }).await.unwrap();
        assert!(!reopened.remove_if_unchanged(&earlier).await.unwrap());
        let latest = reopened.snapshot().await.active.values().next().unwrap().clone();
        assert!(reopened.remove_if_unchanged(&latest).await.unwrap());
        assert!(Journal::open(dir.join("requests.json")).unwrap().snapshot().await.active.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
