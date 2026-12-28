//! Torrents : recherche par Prowlarr, téléchargement par qBittorrent, import des fichiers terminés.
//! Aucun indexeur n'est fourni : chacun choisit les siens dans son Prowlarr.
use crate::settings::{client, explain, folder, status, Source};
use reqwest::header;
use serde_json::Value;
use std::{collections::HashMap, fs, io::Read, path::{Component, Path, PathBuf}, sync::{LazyLock, Mutex}, time::{Duration, Instant}};

/// Catégorie posée dans qBittorrent : seuls ces torrents sont suivis.
pub const CATEGORY: &str = env!("APP_SLUG");
const MAX_TORRENT_FILE: usize = 10 * 1024 * 1024;

#[derive(Clone)]
pub struct Found { pub title: String, pub indexer: String, pub seeders: i64, pub size: u64, pub flac: bool, link: String }

static OFFERS: LazyLock<Mutex<HashMap<String, (Found, Instant)>>> = LazyLock::new(Default::default);

/// Garde le lien sur le serveur (il contient souvent la clé Prowlarr) et rend un identifiant pour l'interface.
pub fn offer(f: &Found) -> String {
    let id = format!("{:032x}", rand::random::<u128>());
    let mut o = OFFERS.lock().unwrap();
    o.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(3600));
    if o.len() > 2000 { o.clear(); }
    o.insert(id.clone(), (f.clone(), Instant::now()));
    id
}
pub fn offered(id: &str) -> Option<Found> { OFFERS.lock().unwrap().get(id).map(|x| x.0.clone()) }

pub async fn search(p: &Source, query: &str) -> Result<Vec<Found>, String> {
    if query.trim().is_empty() { return Ok(Vec::new()); }
    let r = client().get(format!("{}/api/v1/search", p.url)).header("X-Api-Key", &p.api_key)
        .query(&[("query", query.trim()), ("type", "search"), ("categories", "3000"), ("limit", "100")])
        .timeout(Duration::from_secs(40)).send().await.map_err(explain)?;
    status(r.status(), "Prowlarr")?;
    let all: Vec<Value> = r.json().await.map_err(|_| "Réponse de Prowlarr illisible.")?;
    Ok(ranked(&all))
}

fn ranked(all: &[Value]) -> Vec<Found> {
    let mut out: Vec<Found> = all.iter().filter_map(|x| {
        if x["protocol"].as_str().is_some_and(|p| p != "torrent") { return None; }
        let seeders = x["seeders"].as_i64().unwrap_or(0);
        let title = x["title"].as_str().filter(|t| !t.is_empty())?.to_string();
        let link = ["magnetUrl", "downloadUrl"].iter().filter_map(|k| x[*k].as_str()).find(|u| !u.is_empty())?.to_string();
        let low = title.to_lowercase();
        let flac = ["flac", "lossless", "24bit", "24-bit"].iter().any(|w| low.contains(w));
        (seeders > 0).then(|| Found { title, indexer: x["indexer"].as_str().unwrap_or("Torrent").into(), seeders, size: x["size"].as_u64().unwrap_or(0), flac, link })
    }).collect();
    out.sort_by_key(|f| std::cmp::Reverse((f.flac, f.seeders)));
    out.truncate(20);
    out
}

/// Empreinte d'un lien magnet, en hexadécimal : la même quel que soit le nom ou les trackers.
pub fn magnet_hash(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw).ok().filter(|u| u.scheme() == "magnet")?;
    let hash = url.query_pairs().find_map(|(k, v)| (k == "xt").then(|| v.to_ascii_lowercase().strip_prefix("urn:btih:").map(String::from)).flatten())?;
    if hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()) { return Some(hash); }
    if hash.len() != 32 { return None; }
    let (mut acc, mut bits, mut out) = (0u32, 0u8, String::with_capacity(40));
    for c in hash.bytes() {
        let v = match c { b'a'..=b'z' => c - b'a', b'2'..=b'7' => c - b'2' + 26, _ => return None };
        acc = (acc << 5) | u32::from(v); bits += 5;
        if bits >= 8 { bits -= 8; out.push_str(&format!("{:02x}", (acc >> bits) & 255)); }
        acc &= (1u32 << bits) - 1;
    }
    Some(out)
}

pub enum Link { Magnet(String), File(Vec<u8>) }

/// Transforme un résultat en lien magnet ou en fichier .torrent. Seul Prowlarr lui-même est contacté.
pub async fn resolve(p: &Source, f: &Found) -> Result<Link, String> {
    if f.link.starts_with("magnet:") { return Ok(Link::Magnet(f.link.clone())); }
    let (Ok(link), Ok(base)) = (reqwest::Url::parse(&f.link), reqwest::Url::parse(&p.url)) else { return Err("Lien du torrent illisible.".into()) };
    if link.origin() != base.origin() { return Err("Prowlarr donne un lien vers une autre adresse que la sienne. Mets la même adresse dans les réglages.".into()); }
    let mut r = client().get(link).header("X-Api-Key", &p.api_key).timeout(Duration::from_secs(40)).send().await.map_err(explain)?;
    if r.status().is_redirection() {
        return r.headers().get(header::LOCATION).and_then(|l| l.to_str().ok()).filter(|l| l.starts_with("magnet:")).map(|l| Link::Magnet(l.into()))
            .ok_or_else(|| "Prowlarr renvoie vers un site au lieu de donner le torrent.".into());
    }
    status(r.status(), "Prowlarr")?;
    let mut body = Vec::new();
    while let Some(c) = r.chunk().await.map_err(explain)? {
        body.extend_from_slice(&c);
        if body.len() > MAX_TORRENT_FILE { return Err("Fichier torrent trop gros.".into()); }
    }
    if body.first() != Some(&b'd') { return Err("Prowlarr n'a pas donné un fichier torrent valide.".into()); }
    Ok(Link::File(body))
}

/// Session qBittorrent, ouverte pour chaque échange.
pub struct Qbit { url: String, cookie: String }
impl Qbit {
    pub async fn open(s: &Source) -> Result<Self, String> {
        let r = client().post(format!("{}/api/v2/auth/login", s.url)).header(header::REFERER, &s.url)
            .form(&[("username", &s.user), ("password", &s.pass)]).send().await.map_err(explain)?;
        if r.status() == 403 { return Err("qBittorrent bloque les essais après trop d'erreurs. Attends, ou redémarre-le.".into()); }
        status(r.status(), "qBittorrent")?;
        let cookie = r.headers().get_all(header::SET_COOKIE).iter().filter_map(|c| c.to_str().ok()?.split(';').next().map(String::from)).collect::<Vec<_>>().join("; ");
        let body = r.text().await.unwrap_or_default();
        if body.trim() == "Fails." { return Err("qBittorrent répond, mais refuse le nom ou le mot de passe.".into()); }
        if cookie.is_empty() && !body.trim().is_empty() && body.trim() != "Ok." { return Err("Quelque chose répond, mais ce n'est pas qBittorrent. Vérifie le port.".into()); }
        Ok(Qbit { url: s.url.clone(), cookie })
    }
    fn req(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        client().request(method, format!("{}/api/v2/{path}", self.url)).header(header::REFERER, &self.url).header(header::COOKIE, &self.cookie)
    }
    async fn version(&self) -> Result<String, String> {
        let r = self.req(reqwest::Method::GET, "app/version").send().await.map_err(explain)?;
        status(r.status(), "qBittorrent")?;
        r.text().await.map_err(explain)
    }
    pub async fn add(&self, link: &Link, tag: &str, save_path: &str) -> Result<(), String> {
        let edge = format!("----{:032x}", rand::random::<u128>());
        let mut b = Vec::new();
        let mut field = |k: &str, v: &str| b.extend_from_slice(format!("--{edge}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
        for (k, v) in [("category", CATEGORY), ("tags", tag), ("savepath", save_path), ("autoTMM", "false")] { field(k, v); }
        match link {
            Link::Magnet(m) => field("urls", &m.replace(['\r', '\n'], "")),
            Link::File(f) => {
                b.extend_from_slice(format!("--{edge}\r\nContent-Disposition: form-data; name=\"torrents\"; filename=\"a.torrent\"\r\nContent-Type: application/x-bittorrent\r\n\r\n").as_bytes());
                b.extend_from_slice(f); b.extend_from_slice(b"\r\n");
            }
        }
        b.extend_from_slice(format!("--{edge}--\r\n").as_bytes());
        let r = self.req(reqwest::Method::POST, "torrents/add").header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={edge}")).body(b).send().await.map_err(explain)?;
        let code = r.status();
        let body = r.text().await.unwrap_or_default();
        if code.is_success() && accepted(&body) { return Ok(()); }
        if code == 409 || code.is_success() { return Err("qBittorrent a refusé ce torrent. Il y est peut-être déjà.".into()); }
        status(code, "qBittorrent")
    }
    pub async fn list(&self) -> Result<Vec<Value>, String> {
        let r = self.req(reqwest::Method::GET, "torrents/info").query(&[("category", CATEGORY)]).send().await.map_err(explain)?;
        status(r.status(), "qBittorrent")?;
        r.json().await.map_err(|_| "Réponse de qBittorrent illisible.".into())
    }
}
/// « Ok. » jusqu'à la version 5.1, un petit bilan JSON ensuite.
fn accepted(body: &str) -> bool {
    match serde_json::from_str::<Value>(body) {
        Ok(v) if v.is_object() => v["success_count"].as_u64().unwrap_or(0) + v["pending_count"].as_u64().unwrap_or(0) > 0,
        _ => body.trim() != "Fails.",
    }
}

pub fn has_tag(t: &Value, tag: &str) -> bool { t["tags"].as_str().unwrap_or("").split(',').any(|x| x.trim() == tag) }

/// Chemin vu par qBittorrent, traduit vers le même dossier vu d'ici.
pub fn local_path(content: &str, qbit_root: &str, here: &Path) -> Option<PathBuf> {
    let rest = content.strip_prefix(qbit_root.trim_end_matches(['/', '\\']))?;
    let rest = rest.strip_prefix(['/', '\\'])?.replace('\\', "/");
    let rel = Path::new(&rest);
    (rel.components().next().is_some() && rel.components().all(|c| matches!(c, Component::Normal(_)))).then(|| here.join(rel))
}

/// Ajoute à la bibliothèque les fichiers audio d'un torrent terminé, sans toucher aux originaux (le partage continue).
pub fn import(from: &Path, music: &Path) -> Result<Vec<PathBuf>, String> {
    let name = from.file_name().and_then(|n| n.to_str()).unwrap_or("Torrent");
    let meta = fs::symlink_metadata(from).map_err(|_| format!("Dossier introuvable ici : {}. Vérifie le dossier partagé avec qBittorrent.", from.display()))?;
    let mut files = Vec::new();
    if meta.is_file() { files.push((from.to_path_buf(), PathBuf::from(name))); } else if meta.is_dir() { walk(from, Path::new(name), 0, &mut files); }
    let mut out = Vec::new();
    for (src, rel) in files {
        let dst = music.join("Torrents").join(rel);
        if dst.exists() || !is_audio(&src) { continue; }
        fs::create_dir_all(dst.parent().unwrap()).map_err(|e| format!("Bibliothèque non modifiable : {e}"))?;
        // Lien dur : immédiat et sans doubler la place. Sinon copie complète, puis renommage.
        if fs::hard_link(&src, &dst).is_err() {
            let part = dst.with_file_name(format!(".{:016x}.part", rand::random::<u64>()));
            if let Err(e) = fs::copy(&src, &part).and_then(|_| fs::rename(&part, &dst)) { let _ = fs::remove_file(&part); return Err(format!("Copie impossible : {e}")); }
        }
        out.push(dst);
    }
    Ok(out)
}
fn walk(dir: &Path, rel: &Path, depth: u8, out: &mut Vec<(PathBuf, PathBuf)>) {
    if depth > 4 { return; }
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        // `file_type` ne suit pas les liens : un torrent ne peut pas pointer vers un autre dossier.
        let (Ok(t), rel) = (e.file_type(), rel.join(e.file_name())) else { continue };
        if t.is_dir() { walk(&e.path(), &rel, depth + 1, out); } else if t.is_file() && out.len() < 1000 { out.push((e.path(), rel)); }
    }
}
fn is_audio(p: &Path) -> bool {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mut head = [0u8; crate::upload::SNIFF_LEN];
    let want = crate::upload::Kind::from_ext(&ext);
    want.is_some() && fs::File::open(p).and_then(|mut f| f.read_exact(&mut head)).is_ok() && crate::upload::sniff(&head) == want
}

pub async fn test_prowlarr(s: &Source) -> Result<String, String> {
    let get = |path: &str| client().get(format!("{}/api/v1/{path}", s.url)).header("X-Api-Key", &s.api_key).send();
    let r = get("system/status").await.map_err(explain)?;
    status(r.status(), "Prowlarr")?;
    let v: Value = r.json().await.map_err(|_| "Quelque chose répond, mais ce n'est pas Prowlarr. Vérifie le port.")?;
    if v["appName"] != "Prowlarr" { return Err("Quelque chose répond, mais ce n'est pas Prowlarr. Vérifie le port.".into()); }
    let list: Vec<Value> = get("indexer").await.map_err(explain)?.json().await.unwrap_or_default();
    let n = list.iter().filter(|i| i["enable"].as_bool() == Some(true)).count();
    Ok(if n == 0 { "Connexion réussie. Attention : aucun indexeur actif, ajoute-les dans Prowlarr.".into() } else { format!("Connexion réussie, {n} indexeur{} actif{}.", if n > 1 { "s" } else { "" }, if n > 1 { "s" } else { "" }) })
}
pub async fn test_qbit(s: &Source, dir: &Path) -> Result<String, String> {
    let v = Qbit::open(s).await?.version().await?;
    let v: String = v.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').take(20).collect();
    Ok(format!("Connexion réussie, qBittorrent {v}.{}", folder(dir)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn magnets_have_one_identity() {
        let hex = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(magnet_hash(&format!("magnet:?dn=x&xt=urn:btih:{}&tr=y", hex.to_uppercase())).as_deref(), Some(hex));
        assert_eq!(magnet_hash("magnet:?xt=urn:btih:AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH").as_deref(), Some(hex));
        for bad in ["http://x/?xt=urn:btih:0123456789abcdef0123456789abcdef01234567", "magnet:?xt=urn:btih:court", "magnet:?dn=x"] { assert!(magnet_hash(bad).is_none()); }
    }
    #[test]
    fn results_are_filtered_and_lossless_comes_first() {
        let r = ranked(&[json!({ "title": "A MP3", "seeders": 90, "magnetUrl": "magnet:?a" }), json!({ "title": "A FLAC", "seeders": 3, "downloadUrl": "http://p/1" }),
            json!({ "title": "mort", "seeders": 0, "magnetUrl": "magnet:?b" }), json!({ "title": "usenet", "seeders": 9, "protocol": "usenet", "downloadUrl": "http://p/2" }), json!({ "title": "sans lien", "seeders": 9 })]);
        assert_eq!(r.iter().map(|f| f.title.as_str()).collect::<Vec<_>>(), ["A FLAC", "A MP3"]);
    }
    #[test]
    fn answers_of_old_and_new_qbittorrent() {
        assert!(accepted("Ok.") && accepted(r#"{"success_count":1,"failure_count":0,"pending_count":0}"#) && accepted(r#"{"pending_count":1}"#));
        assert!(!accepted("Fails.") && !accepted(r#"{"success_count":0,"failure_count":1}"#));
    }
    #[test]
    fn paths_stay_inside_the_shared_folder() {
        let here = Path::new("/ici");
        assert_eq!(local_path("/downloads/torrents/Album/CD1", "/downloads/torrents/", here), Some("/ici/Album/CD1".into()));
        assert_eq!(local_path("D:\\dl\\Album", "D:\\dl", here), Some("/ici/Album".into()));
        for bad in ["/downloads/torrents", "/downloads/torrents/", "/downloads/torrents-bis/x", "/etc/passwd", "/downloads/torrents/../x"] { assert!(local_path(bad, "/downloads/torrents", here).is_none(), "{bad}"); }
    }
    #[test]
    fn import_keeps_discs_apart_and_ignores_links_and_fakes() {
        let d = std::env::temp_dir().join(format!("app-torrent-{:x}", rand::random::<u64>()));
        for x in ["src/Album/CD1", "src/Album/CD2", "music"] { fs::create_dir_all(d.join(x)).unwrap(); }
        for x in ["CD1/01.flac", "CD2/01.flac"] { fs::write(d.join("src/Album").join(x), b"fLaC000000000000").unwrap(); }
        fs::write(d.join("src/Album/faux.mp3"), b"#!/bin/sh 0000000").unwrap();
        fs::write(d.join("secret.flac"), b"fLaC000000000000").unwrap();
        std::os::unix::fs::symlink(d.join("secret.flac"), d.join("src/Album/lien.flac")).unwrap();
        assert_eq!(import(&d.join("src/Album"), &d.join("music")).unwrap().len(), 2);
        assert!(d.join("music/Torrents/Album/CD2/01.flac").exists());
        assert!(import(&d.join("src/Album"), &d.join("music")).unwrap().is_empty());
        assert!(import(&d.join("src/absent"), &d.join("music")).is_err());
        fs::remove_dir_all(d).unwrap();
    }
}
