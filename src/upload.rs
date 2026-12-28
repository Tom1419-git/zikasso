// Import de fichiers audio par les membres : logique pure (assainissement,
// octets magiques, quotas), sans dépendance à l'état de l'application.

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Instant,
};

pub const SNIFF_LEN: usize = 12;
pub const MIN_FILE_BYTES: u64 = 64;
pub const MAX_ACTIVE_PER_USER: u32 = 2;
pub const SCAN_MIN_INTERVAL_SECS: u64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Mp3,
    Flac,
    M4a,
}

impl Kind {
    pub fn from_ext(ext: &str) -> Option<Kind> {
        match ext {
            "mp3" => Some(Kind::Mp3),
            "flac" => Some(Kind::Flac),
            "m4a" => Some(Kind::M4a),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    Traversal,
    BadExtension,
}

impl NameError {
    pub fn message(&self) -> &'static str {
        match self {
            NameError::Empty => "Nom de fichier vide ou illisible.",
            NameError::Traversal => "Nom de fichier refusé : il contient un chemin ou des caractères interdits.",
            NameError::BadExtension => "Format non accepté : seuls les fichiers .mp3, .flac et .m4a sont autorisés.",
        }
    }
}

/// Nom client brut (déjà décodé) vers (radical assaini, extension minuscule).
/// Refuse tout nom contenant un séparateur de chemin, `..` ou un octet nul.
pub fn sanitize_filename(raw: &str) -> Result<(String, String), NameError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(NameError::Empty);
    }
    if raw.contains('/') || raw.contains('\\') || raw.contains('\0') || raw.contains("..") {
        return Err(NameError::Traversal);
    }
    let (stem_raw, ext_raw) = match raw.rfind('.') {
        Some(i) if i + 1 < raw.len() => (&raw[..i], &raw[i + 1..]),
        _ => return Err(NameError::BadExtension),
    };
    let ext = ext_raw.to_ascii_lowercase();
    if Kind::from_ext(&ext).is_none() {
        return Err(NameError::BadExtension);
    }
    let cleaned: String = stem_raw
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '%' | '\u{202e}' | '\u{200b}') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace() || c == '_').to_string();
    let stem: String = cleaned.chars().take(100).collect();
    let stem = stem.trim_end_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    if stem.is_empty() {
        return Err(NameError::Empty);
    }
    Ok((stem, ext))
}

/// Nom de dossier sûr pour un utilisateur. Si l'identité contient autre chose
/// que [A-Za-z0-9._-], un court condensé évite les collisions.
pub fn user_dir_name(user: &str) -> String {
    let user = user.trim();
    let mut s: String = user
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else if c == '.' || c == '@' { '-' } else { '_' })
        .collect();
    s = s.trim_matches(|c: char| c == '-' || c == '_').chars().take(48).collect();
    let plain = !s.is_empty() && s == user;
    if plain {
        s
    } else {
        let h = format!("{:x}", md5::compute(user.as_bytes()));
        if s.is_empty() { format!("user-{}", &h[..8]) } else { format!("{}-{}", s, &h[..6]) }
    }
}

/// Détecte le format réel d'après les premiers octets, jamais d'après le nom.
pub fn sniff(head: &[u8]) -> Option<Kind> {
    if head.len() >= 10 && &head[0..3] == b"ID3" && (2..=4).contains(&head[3]) && head[4] != 0xFF {
        return Some(Kind::Mp3);
    }
    if head.len() >= 4 && head[0] == 0xFF && (head[1] & 0xE0) == 0xE0 {
        let version = (head[1] >> 3) & 3;
        let layer = (head[1] >> 1) & 3;
        let bitrate = head[2] >> 4;
        if version != 1 && layer != 0 && bitrate != 0x0F {
            return Some(Kind::Mp3);
        }
    }
    if head.len() >= 4 && &head[0..4] == b"fLaC" {
        return Some(Kind::Flac);
    }
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        let brand = &head[8..12];
        if matches!(brand, b"M4A " | b"M4B " | b"mp42" | b"mp41" | b"isom" | b"iso2") {
            return Some(Kind::M4a);
        }
    }
    None
}

#[derive(Clone, Debug)]
pub struct Limits {
    pub max_file: u64,
    pub daily_bytes: u64,
    pub daily_files: u32,
}

impl Limits {
    pub fn from_env() -> Limits {
        let mb = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok()).filter(|v| *v > 0).unwrap_or(d);
        Limits {
            max_file: mb("APP_UPLOAD_MAX_FILE_MB", 150) * 1024 * 1024,
            daily_bytes: mb("APP_UPLOAD_DAILY_MB", 600) * 1024 * 1024,
            daily_files: mb("APP_UPLOAD_DAILY_FILES", 40) as u32,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum QuotaError {
    TooLarge,
    DailyBytes,
    DailyFiles,
    Busy,
}

impl QuotaError {
    pub fn message(&self) -> &'static str {
        match self {
            QuotaError::TooLarge => "Fichier trop volumineux (limite par fichier dépassée).",
            QuotaError::DailyBytes => "Quota quotidien d'import atteint (volume). Réessaie demain.",
            QuotaError::DailyFiles => "Quota quotidien d'import atteint (nombre de fichiers). Réessaie demain.",
            QuotaError::Busy => "Trop d'imports simultanés : attends la fin des envois en cours.",
        }
    }
}

#[derive(Default, Serialize, Deserialize, Clone, Debug)]
struct Usage {
    bytes: u64,
    files: u32,
}

#[derive(Default, Serialize, Deserialize)]
struct QuotaFile {
    day: u64,
    users: HashMap<String, Usage>,
}

struct Inner {
    q: QuotaFile,
    active: HashMap<String, u32>,
}

struct ScanGate {
    last: Option<Instant>,
    pending: bool,
}

pub struct UploadGuard {
    pub limits: Limits,
    inner: Mutex<Inner>,
    persist: Option<PathBuf>,
    scan: Mutex<ScanGate>,
}

pub enum ScanDecision {
    Now,
    After(std::time::Duration),
    AlreadyPending,
}

impl UploadGuard {
    pub fn new(limits: Limits, persist: Option<PathBuf>) -> UploadGuard {
        let q = persist
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<QuotaFile>(&b).ok())
            .unwrap_or_default();
        UploadGuard {
            limits,
            inner: Mutex::new(Inner { q, active: HashMap::new() }),
            persist,
            scan: Mutex::new(ScanGate { last: None, pending: false }),
        }
    }

    fn save(&self, q: &QuotaFile) {
        if let Some(p) = &self.persist {
            if let Ok(json) = serde_json::to_vec(q) {
                let tmp = p.with_extension("json.tmp");
                if std::fs::write(&tmp, json).is_ok() {
                    let _ = std::fs::rename(&tmp, p);
                }
            }
        }
    }

    /// Réserve `declared` octets pour un envoi. À clore par `finish`.
    pub fn begin(&self, user: &str, declared: u64, day: u64) -> Result<(), QuotaError> {
        if declared > self.limits.max_file {
            return Err(QuotaError::TooLarge);
        }
        let mut g = self.inner.lock().unwrap();
        if g.q.day != day {
            g.q = QuotaFile { day, users: HashMap::new() };
        }
        if *g.active.get(user).unwrap_or(&0) >= MAX_ACTIVE_PER_USER {
            return Err(QuotaError::Busy);
        }
        let u = g.q.users.get(user).cloned().unwrap_or_default();
        if u.files >= self.limits.daily_files {
            return Err(QuotaError::DailyFiles);
        }
        if u.bytes.saturating_add(declared) > self.limits.daily_bytes {
            return Err(QuotaError::DailyBytes);
        }
        let e = g.q.users.entry(user.to_string()).or_default();
        e.bytes += declared;
        e.files += 1;
        *g.active.entry(user.to_string()).or_insert(0) += 1;
        Ok(())
    }

    /// Clôt un envoi : `actual` octets conservés si `ok`, sinon tout est rendu.
    pub fn finish(&self, user: &str, declared: u64, actual: u64, ok: bool) {
        let mut g = self.inner.lock().unwrap();
        if let Some(n) = g.active.get_mut(user) {
            *n = n.saturating_sub(1);
        }
        if let Some(e) = g.q.users.get_mut(user) {
            e.bytes = e.bytes.saturating_sub(declared);
            e.files = e.files.saturating_sub(1);
            if ok {
                e.bytes += actual;
                e.files += 1;
            }
        }
        let snap = QuotaFile { day: g.q.day, users: g.q.users.clone() };
        drop(g);
        self.save(&snap);
    }

    /// (octets restants, fichiers restants) pour aujourd'hui.
    pub fn remaining(&self, user: &str, day: u64) -> (u64, u32) {
        let g = self.inner.lock().unwrap();
        let u = if g.q.day == day { g.q.users.get(user).cloned().unwrap_or_default() } else { Usage::default() };
        (self.limits.daily_bytes.saturating_sub(u.bytes), self.limits.daily_files.saturating_sub(u.files))
    }

    /// Même principe que import_watcher : pas de scan complet à chaque dépôt.
    pub fn scan_decision(&self) -> ScanDecision {
        let mut g = self.scan.lock().unwrap();
        let min = std::time::Duration::from_secs(SCAN_MIN_INTERVAL_SECS);
        match g.last {
            Some(t) if t.elapsed() < min => {
                if g.pending {
                    ScanDecision::AlreadyPending
                } else {
                    g.pending = true;
                    ScanDecision::After(min - t.elapsed())
                }
            }
            _ => {
                g.last = Some(Instant::now());
                ScanDecision::Now
            }
        }
    }

    pub fn scan_done(&self) {
        let mut g = self.scan.lock().unwrap();
        g.last = Some(Instant::now());
        g.pending = false;
    }
}

/// Premier chemin libre `<stem>.<ext>`, `<stem> (2).<ext>`, ... sous `dir`.
pub fn candidate_name(stem: &str, ext: &str, n: u32) -> String {
    if n <= 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") }
}

pub fn is_stale_part(path: &Path, max_age: std::time::Duration) -> bool {
    path.extension().map(|e| e == "part").unwrap_or(false)
        && std::fs::metadata(path).and_then(|m| m.modified()).ok()
            .and_then(|t| t.elapsed().ok())
            .map(|a| a > max_age)
            .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lim() -> Limits {
        Limits { max_file: 1000, daily_bytes: 2500, daily_files: 3 }
    }

    #[test]
    fn sanitize_accepts_normal_names() {
        assert_eq!(sanitize_filename("Mon Titre.MP3").unwrap(), ("Mon Titre".into(), "mp3".into()));
        assert_eq!(sanitize_filename("été – live.flac").unwrap().1, "flac");
    }

    #[test]
    fn sanitize_rejects_traversal_and_separators() {
        for n in ["../x.mp3", "a/../b.mp3", "/etc/passwd.mp3", "a/b.mp3", "a\\b.mp3", "..\\x.mp3", "x\0.mp3", "a..b.mp3"] {
            assert_eq!(sanitize_filename(n), Err(NameError::Traversal), "{n}");
        }
    }

    #[test]
    fn sanitize_rejects_bad_extensions() {
        for n in ["a.exe", "a.mp3.php", "a", "a.", "a.mp4", ".mp3x", "a.sh"] {
            assert!(sanitize_filename(n).is_err(), "{n}");
        }
    }

    #[test]
    fn sanitize_strips_control_and_hidden() {
        let (s, e) = sanitize_filename("\u{1}\u{7}.hidden*name?.mp3").unwrap();
        assert!(!s.chars().any(|c| c.is_control() || c == '*' || c == '?'));
        assert!(!s.starts_with('.'));
        assert_eq!(e, "mp3");
        assert_eq!(sanitize_filename("   .mp3"), Err(NameError::Empty));
        assert_eq!(sanitize_filename("\u{1}.mp3"), Err(NameError::Empty));
    }

    #[test]
    fn sanitize_truncates_long_names() {
        let n = format!("{}.mp3", "a".repeat(400));
        assert_eq!(sanitize_filename(&n).unwrap().0.chars().count(), 100);
    }

    #[test]
    fn user_dir_is_safe_and_collision_free() {
        assert_eq!(user_dir_name("alice"), "alice");
        let a = user_dir_name("../../etc");
        assert!(!a.contains('/') && !a.contains(".."), "{a}");
        assert_ne!(user_dir_name("a b"), user_dir_name("a_b"));
        assert!(user_dir_name("///").starts_with("user-"));
        assert!(!user_dir_name(".").starts_with('.'));
    }

    #[test]
    fn sniff_recognises_real_formats() {
        assert_eq!(sniff(b"ID3\x04\x00\x00\x00\x00\x00\x00\x00\x00"), Some(Kind::Mp3));
        assert_eq!(sniff(&[0xFF, 0xFB, 0x90, 0x00, 0, 0, 0, 0, 0, 0, 0, 0]), Some(Kind::Mp3));
        assert_eq!(sniff(b"fLaC\x00\x00\x00\x22\x10\x00\x10\x00"), Some(Kind::Flac));
        assert_eq!(sniff(b"\x00\x00\x00\x20ftypM4A \x00\x00\x00\x00"), Some(Kind::M4a));
    }

    #[test]
    fn sniff_rejects_fakes() {
        assert_eq!(sniff(b"MZ\x90\x00\x03\x00\x00\x00\x04\x00\x00\x00"), None);
        assert_eq!(sniff(b"<?php echo 1; ?>"), None);
        assert_eq!(sniff(b"#!/bin/sh\nrm -rf /\n"), None);
        assert_eq!(sniff(b"\x00\x00\x00\x20ftypheic\x00\x00\x00\x00"), None);
        assert_eq!(sniff(b"ID3\x09\x00\x00\x00\x00\x00\x00"), None);
        assert_eq!(sniff(&[0xFF, 0xFB, 0xF0, 0x00]), None);
        assert_eq!(sniff(b""), None);
    }

    #[test]
    fn extension_must_match_real_content() {
        let flac = sniff(b"fLaC\x00\x00\x00\x22\x10\x00\x10\x00");
        assert_ne!(flac, Kind::from_ext("mp3"));
        assert_eq!(flac, Kind::from_ext("flac"));
    }

    #[test]
    fn quota_per_file_and_daily_limits() {
        let g = UploadGuard::new(lim(), None);
        assert_eq!(g.begin("a", 1001, 1), Err(QuotaError::TooLarge));
        assert!(g.begin("a", 1000, 1).is_ok());
        g.finish("a", 1000, 1000, true);
        assert!(g.begin("a", 1000, 1).is_ok());
        g.finish("a", 1000, 1000, true);
        assert_eq!(g.begin("a", 1000, 1), Err(QuotaError::DailyBytes));
        assert!(g.begin("a", 400, 1).is_ok());
        g.finish("a", 400, 400, true);
        assert_eq!(g.begin("a", 1, 1), Err(QuotaError::DailyFiles));
        // un autre utilisateur n'est pas touché
        assert!(g.begin("b", 1000, 1).is_ok());
        g.finish("b", 1000, 0, false);
        // le lendemain, tout est remis à zéro
        assert!(g.begin("a", 1000, 2).is_ok());
    }

    #[test]
    fn failed_upload_refunds_quota_and_limits_concurrency() {
        let g = UploadGuard::new(lim(), None);
        assert!(g.begin("a", 900, 1).is_ok());
        assert!(g.begin("a", 900, 1).is_ok());
        assert_eq!(g.begin("a", 10, 1), Err(QuotaError::Busy));
        g.finish("a", 900, 0, false);
        g.finish("a", 900, 0, false);
        assert_eq!(g.remaining("a", 1), (2500, 3));
        assert!(g.begin("a", 900, 1).is_ok());
    }

    #[test]
    fn quota_survives_restart() {
        let dir = std::env::temp_dir().join(format!("app-quota-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("q.json");
        let g = UploadGuard::new(lim(), Some(p.clone()));
        g.begin("a", 500, 7).unwrap();
        g.finish("a", 500, 500, true);
        let g2 = UploadGuard::new(lim(), Some(p));
        assert_eq!(g2.remaining("a", 7), (2000, 2));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scan_is_throttled() {
        let g = UploadGuard::new(lim(), None);
        assert!(matches!(g.scan_decision(), ScanDecision::Now));
        assert!(matches!(g.scan_decision(), ScanDecision::After(_)));
        assert!(matches!(g.scan_decision(), ScanDecision::AlreadyPending));
        g.scan_done();
        assert!(matches!(g.scan_decision(), ScanDecision::After(_)));
    }

    #[test]
    fn candidate_names_increment() {
        assert_eq!(candidate_name("a", "mp3", 1), "a.mp3");
        assert_eq!(candidate_name("a", "mp3", 3), "a (3).mp3");
    }
}
