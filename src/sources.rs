//! Point d'extension : une commande externe peut fournir un titre absent de la bibliothèque.
//!
//! Appel : `<commande> <artiste> <titre> <dossier>`. La commande dépose un seul fichier
//! .mp3, .flac ou .m4a dans le dossier, puis termine avec le code 0.
//! Voir docs/sources.md. Aucune commande n'est fournie ni activée par défaut.
use crate::upload;
use std::{fs, io::Read, path::{Path, PathBuf}, time::Duration};

const MAX_RUN: Duration = Duration::from_secs(15 * 60);

pub async fn run(command: &Path, data_dir: &Path, music_dir: &Path, artist: &str, title: &str) -> Result<PathBuf, String> {
    let work = data_dir.join(format!("source-{:016x}", rand::random::<u64>()));
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let result = run_in(command, &work, music_dir, artist, title).await;
    let _ = fs::remove_dir_all(&work);
    result
}

/// Prépare une commande externe sans lui transmettre les secrets du serveur.
pub fn command(path: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(path);
    cmd.kill_on_drop(true).stdin(std::process::Stdio::null());
    for (k, _) in std::env::vars_os() { let n = k.to_string_lossy(); if ["APP_", "SLSKD_", "SOULSEEK_"].iter().any(|p| n.starts_with(p)) { cmd.env_remove(&k); } }
    cmd
}

async fn run_in(command: &Path, work: &Path, music_dir: &Path, artist: &str, title: &str) -> Result<PathBuf, String> {
    let mut cmd = self::command(command);
    cmd.arg(artist).arg(title).arg(work);
    let out = tokio::time::timeout(MAX_RUN, cmd.output()).await.map_err(|_| "délai dépassé".to_string())?.map_err(|e| e.to_string())?;
    if !out.status.success() { return Err(format!("rien trouvé ({})", out.status)); }
    let mut files = Vec::new();
    for e in fs::read_dir(work).map_err(|e| e.to_string())?.flatten() {
        if e.file_type().map(|t| t.is_file()).unwrap_or(false) {
            if let Ok((stem, ext)) = upload::sanitize_filename(&e.file_name().to_string_lossy()) { files.push((e.path(), stem, ext)); }
        }
    }
    let [(file, stem, ext)] = files.as_slice() else { return Err(format!("un seul fichier audio attendu, {} reçu(s)", files.len())); };
    let mut head = [0u8; upload::SNIFF_LEN];
    fs::File::open(file).and_then(|mut f| f.read_exact(&mut head)).map_err(|e| e.to_string())?;
    if upload::sniff(&head).is_none() || upload::sniff(&head) != upload::Kind::from_ext(ext) { return Err("le fichier reçu n'est pas de l'audio valide".into()); }
    let dir = music_dir.join("Imports");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Copie sous un nom masqué puis lien sans écrasement : jamais de fichier à moitié écrit.
    let part = dir.join(format!(".{:016x}.part", rand::random::<u64>()));
    fs::copy(file, &part).map_err(|e| e.to_string())?;
    let placed = (1..=999).map(|n| dir.join(upload::candidate_name(stem, ext, n))).find(|p| fs::hard_link(&part, p).is_ok());
    let _ = fs::remove_file(&part);
    placed.ok_or_else(|| "écriture impossible dans la bibliothèque".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    fn setup(script: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("app-source-{:x}", rand::random::<u64>()));
        fs::create_dir_all(d.join("music")).unwrap();
        let s = d.join("source.sh");
        fs::write(&s, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&s, fs::Permissions::from_mode(0o755)).unwrap();
        (d, s)
    }
    #[tokio::test]
    async fn a_valid_file_is_published_and_arguments_are_not_interpreted() {
        let (d, s) = setup("printf 'fLaC0000000000000000' > \"$3/$1 - $2.flac\"");
        let f = run(&s, &d, &d.join("music"), "A; touch pirate", "$(id)").await.unwrap();
        assert_eq!(f.file_name().unwrap(), "A; touch pirate - $(id).flac");
        assert!(!Path::new("pirate").exists());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2);
        fs::remove_dir_all(d).unwrap();
    }
    #[tokio::test]
    async fn failures_and_wrong_content_leave_nothing() {
        for script in ["exit 3", "true", "echo pas-de-l-audio > \"$3/a.flac\"", "printf 'fLaC0000000000000000' > \"$3/a.flac\"; cp \"$3/a.flac\" \"$3/b.flac\""] {
            let (d, s) = setup(script);
            assert!(run(&s, &d, &d.join("music"), "A", "B").await.is_err());
            assert_eq!(fs::read_dir(d.join("music")).unwrap().count(), 0);
            fs::remove_dir_all(d).unwrap();
        }
    }
}
