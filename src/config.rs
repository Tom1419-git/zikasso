//! Réglages lus au démarrage dans les variables d'environnement.
//! Chaque variable existe aussi en version `NOM_FILE`, pour lire un secret dans un fichier.
use std::{net::SocketAddr, path::PathBuf};

#[derive(Clone, Debug, Default)]
pub struct Service {
    pub url: String,
    pub user: String,
    pub pass: String,
    pub api_key: String,
}
impl Service {
    pub fn enabled(&self) -> bool { !self.url.is_empty() }
}

#[derive(Clone, Debug)]
pub struct Oidc {
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    pub scopes: String,
    pub username_claim: String,
    pub groups_claim: String,
    pub admin_group: String,
    pub allowed_group: String,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub listen: SocketAddr,
    pub public_url: Option<reqwest::Url>,
    pub data_dir: PathBuf,
    pub music_dir: PathBuf,
    pub podcasts_dir: PathBuf,
    pub slskd_dir: PathBuf,
    /// Dossiers reçus à ne jamais ranger : mots en minuscules cherchés dans leur nom.
    pub import_ignore: Vec<String>,
    /// Serveur de secours : écoute, playlists et demandes, mais ni téléchargement ni changement de fichier.
    pub standby: bool,
    /// « image » (officielle), « source » (construite par la personne) ou vide (sans Docker).
    pub install: String,
    /// Dossier partagé avec le programme de mise à jour facultatif.
    pub update_dir: PathBuf,
    pub tagger: PathBuf,
    pub nav_socket: PathBuf,
    pub nav_service_user: String,
    pub external_metadata: bool,
    /// Artistes proches et extraits de « À découvrir ». Ne change que pour les essais.
    pub deezer_url: String,
    pub local_login: bool,
    pub session_days: u64,
    pub oidc: Option<Oidc>,
    pub slskd: Service,
    pub podcasts: Service,
    pub prowlarr: Service,
    pub qbittorrent: Service,
    pub torrents_dir: PathBuf,
    /// Le même dossier, tel que qBittorrent le voit.
    pub qbittorrent_dir: String,
    pub recognize_command: Option<PathBuf>,
    pub source_command: Option<PathBuf>,
}

type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

fn read(get: Lookup, name: &str) -> Result<String, String> {
    if let Some(v) = get(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) { return Ok(v); }
    match get(&format!("{name}_FILE")).filter(|p| !p.trim().is_empty()) {
        Some(p) => std::fs::read_to_string(p.trim()).map(|v| v.trim().to_string()).map_err(|e| format!("{name}_FILE : {e}")),
        None => Ok(String::new()),
    }
}
fn read_or(get: Lookup, name: &str, default: &str) -> Result<String, String> {
    let v = read(get, name)?;
    Ok(if v.is_empty() { default.into() } else { v })
}
fn flag(get: Lookup, name: &str, default: bool) -> Result<bool, String> {
    match read(get, name)?.to_lowercase().as_str() {
        "" => Ok(default),
        "1" | "true" | "yes" | "oui" | "on" => Ok(true),
        "0" | "false" | "no" | "non" | "off" => Ok(false),
        other => Err(format!("{name} doit valoir true ou false, pas « {other} »")),
    }
}
fn http_url(name: &str, raw: &str) -> Result<reqwest::Url, String> {
    let u = reqwest::Url::parse(raw).map_err(|_| format!("{name} n'est pas une adresse valide"))?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() { return Err(format!("{name} doit commencer par http:// ou https://")); }
    if !u.username().is_empty() || u.password().is_some() { return Err(format!("{name} ne doit pas contenir de mot de passe")); }
    Ok(u)
}
fn service(get: Lookup, prefix: &str) -> Result<Service, String> {
    let url = read(get, &format!("{prefix}_URL"))?;
    if url.is_empty() { return Ok(Service::default()); }
    http_url(&format!("{prefix}_URL"), &url)?;
    let s = Service {
        url: url.trim_end_matches('/').into(),
        user: read(get, &format!("{prefix}_USER"))?,
        pass: read(get, &format!("{prefix}_PASSWORD"))?,
        api_key: read(get, &format!("{prefix}_API_KEY"))?,
    };
    if s.api_key.is_empty() && (s.user.is_empty() || s.pass.is_empty()) {
        return Err(format!("{prefix}_URL est rempli : il faut aussi {prefix}_API_KEY, ou {prefix}_USER et {prefix}_PASSWORD"));
    }
    Ok(s)
}

impl Config {
    pub fn from_env() -> Result<Self, String> { Self::parse(&|k| std::env::var(k).ok()) }

    pub fn parse(get: Lookup) -> Result<Self, String> {
        let public = read(get, "APP_PUBLIC_URL")?;
        let public_url = if public.is_empty() { None } else {
            let u = http_url("APP_PUBLIC_URL", &public)?;
            if u.path() != "/" || u.query().is_some() { return Err("APP_PUBLIC_URL ne doit pas contenir de chemin (exemple : https://musique.example.org)".into()); }
            Some(u)
        };
        let issuer = read(get, "APP_OIDC_ISSUER")?;
        let oidc = if issuer.is_empty() { None } else {
            http_url("APP_OIDC_ISSUER", &issuer)?;
            if public_url.is_none() { return Err("La connexion SSO a besoin de APP_PUBLIC_URL".into()); }
            let client_id = read(get, "APP_OIDC_CLIENT_ID")?;
            if client_id.is_empty() { return Err("La connexion SSO a besoin de APP_OIDC_CLIENT_ID".into()); }
            Some(Oidc {
                name: read_or(get, "APP_OIDC_NAME", "SSO")?, issuer, client_id,
                client_secret: read(get, "APP_OIDC_CLIENT_SECRET")?,
                scopes: read_or(get, "APP_OIDC_SCOPES", "openid profile email")?,
                username_claim: read_or(get, "APP_OIDC_USERNAME_CLAIM", "preferred_username")?,
                groups_claim: read_or(get, "APP_OIDC_GROUPS_CLAIM", "groups")?,
                admin_group: read(get, "APP_OIDC_ADMIN_GROUP")?,
                allowed_group: read(get, "APP_OIDC_ALLOWED_GROUP")?,
            })
        };
        let local_login = flag(get, "APP_LOCAL_LOGIN", true)?;
        if !local_login && oidc.is_none() { return Err("APP_LOCAL_LOGIN=false demande une connexion SSO configurée".into()); }
        let command = read(get, "APP_SOURCE_COMMAND")?;
        let torrents_dir = read_or(get, "APP_TORRENTS_DIR", "/downloads/torrents")?;
        Ok(Config {
            listen: read_or(get, "APP_LISTEN", "127.0.0.1:4534")?.parse().map_err(|_| "APP_LISTEN doit ressembler à 0.0.0.0:4534")?,
            public_url,
            data_dir: read_or(get, "APP_DATA_DIR", "/data")?.into(),
            music_dir: read_or(get, "APP_MUSIC_DIR", "/music")?.into(),
            podcasts_dir: read_or(get, "APP_PODCASTS_DIR", "/podcasts")?.into(),
            slskd_dir: read_or(get, "APP_SLSKD_DIR", "/downloads/soulseek")?.into(),
            standby: flag(get, "APP_STANDBY", false)?,
            install: read(get, "APP_INSTALL")?,
            update_dir: read_or(get, "APP_UPDATE_DIR", "/maj")?.into(),
            import_ignore: read(get, "APP_IMPORT_IGNORE")?.split(',').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect(),
            tagger: read_or(get, "APP_TAGGER", "/usr/local/share/serveur/tagger.py")?.into(),
            nav_socket: read_or(get, "APP_NAVIDROME_SOCKET", "/run/navidrome/navidrome.sock")?.into(),
            nav_service_user: read_or(get, "APP_NAVIDROME_ADMIN", "app-service")?,
            external_metadata: flag(get, "APP_EXTERNAL_METADATA", true)?,
            deezer_url: read_or(get, "APP_DEEZER_URL", crate::discover::DEEZER)?,
            local_login,
            session_days: read_or(get, "APP_SESSION_DAYS", "30")?.parse::<u64>().ok().filter(|d| (1..=365).contains(d)).ok_or("APP_SESSION_DAYS doit être entre 1 et 365")?,
            oidc,
            slskd: service(get, "APP_SLSKD")?,
            podcasts: service(get, "APP_AUDIOBOOKSHELF")?,
            prowlarr: service(get, "APP_PROWLARR")?,
            qbittorrent: service(get, "APP_QBITTORRENT")?,
            qbittorrent_dir: read_or(get, "APP_QBITTORRENT_DIR", &torrents_dir)?,
            torrents_dir: torrents_dir.into(),
            recognize_command: Some(read(get, "APP_RECOGNIZE_COMMAND")?).filter(|c| !c.is_empty()).map(Into::into),
            source_command: if command.is_empty() { None } else { Some(command.into()) },
        })
    }

    #[cfg(test)]
    pub fn for_tests() -> Self { Self::parse(&|_| None).unwrap() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    fn with(pairs: &[(&str, &str)]) -> Result<Config, String> {
        let m: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Config::parse(&|k| m.get(k).cloned())
    }
    #[test]
    fn downloads_and_podcasts_are_off_by_default() {
        let c = with(&[]).unwrap();
        assert!(!c.slskd.enabled() && !c.prowlarr.enabled() && !c.qbittorrent.enabled() && !c.podcasts.enabled() && c.oidc.is_none() && c.local_login);
        assert!(c.listen.ip().is_loopback());
    }
    #[test]
    fn incomplete_services_are_refused_with_a_clear_message() {
        assert!(with(&[("APP_SLSKD_URL", "http://slskd:5030")]).unwrap_err().contains("APP_SLSKD_API_KEY"));
        assert!(with(&[("APP_SLSKD_URL", "http://slskd:5030/"), ("APP_SLSKD_API_KEY", "k")]).unwrap().slskd.enabled());
        assert!(with(&[("APP_OIDC_ISSUER", "https://id.example.org"), ("APP_OIDC_CLIENT_ID", "x")]).is_err());
        assert!(with(&[("APP_LOCAL_LOGIN", "false")]).is_err());
        assert!(with(&[("APP_PUBLIC_URL", "https://example.org/musique")]).is_err());
        assert!(with(&[("APP_EXTERNAL_METADATA", "peut-etre")]).is_err());
    }
    #[test]
    fn ignored_folders_are_split_and_lowercased() {
        assert!(with(&[]).unwrap().import_ignore.is_empty());
        assert_eq!(with(&[("APP_IMPORT_IGNORE", " Karaoke, ,Sans Voix,")]).unwrap().import_ignore, ["karaoke", "sans voix"]);
    }
    #[test]
    fn qbittorrent_may_see_the_folder_under_another_path() {
        assert_eq!(with(&[("APP_TORRENTS_DIR", "/a")]).unwrap().qbittorrent_dir, "/a");
        let c = with(&[("APP_TORRENTS_DIR", "/a"), ("APP_QBITTORRENT_DIR", "/b")]).unwrap();
        assert_eq!((c.torrents_dir.to_str().unwrap(), c.qbittorrent_dir.as_str()), ("/a", "/b"));
    }
    #[test]
    fn secrets_can_come_from_a_file() {
        let p = std::env::temp_dir().join(format!("app-secret-{:x}", rand::random::<u64>()));
        std::fs::write(&p, "cle\n").unwrap();
        let c = with(&[("APP_SLSKD_URL", "http://slskd:5030"), ("APP_SLSKD_API_KEY_FILE", p.to_str().unwrap())]).unwrap();
        assert_eq!(c.slskd.api_key, "cle");
        std::fs::remove_file(p).unwrap();
    }
}
