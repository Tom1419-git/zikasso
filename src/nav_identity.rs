//! Accès Navidrome par socket privé : ne jamais retomber sur le compte administrateur.
use axum::http::StatusCode;
use reqwest::{redirect::Policy, Client};
use serde_json::Value;
use std::{path::Path, time::Duration};

#[derive(Clone)]
pub struct NavIdentityClient { client: Client, stream: Client }
impl NavIdentityClient {
    pub fn new(socket: &Path) -> Result<Self, reqwest::Error> {
        let base = || Client::builder().unix_socket(socket.to_path_buf()).redirect(Policy::limited(3));
        // Pas de durée totale pour l'audio : un titre peut mettre longtemps à être lu.
        Ok(Self { client: base().timeout(Duration::from_secs(15)).build()?, stream: base().build()? })
    }

    fn valid_owner(owner: &str) -> Result<(), StatusCode> {
        if owner.is_empty() || owner.trim() != owner || owner.len() > 150 || owner.chars().any(char::is_control) {
            Err(StatusCode::UNAUTHORIZED)
        } else { Ok(()) }
    }

    // L'interface effectue le provisionnement à la première connexion. La réponse
    // contenant des jetons est consommée et détruite localement, jamais enregistrée.
    pub async fn provision(&self, owner: &str) -> Result<(), StatusCode> {
        Self::valid_owner(owner)?;
        let response = self.client.get("http://localhost/").header("Remote-User", owner)
            .send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
        if !response.status().is_success() { return Err(StatusCode::BAD_GATEWAY); }
        // Confirmer par une requête authentifiée : la page peut être servie
        // même si la création ou l'authentification a échoué.
        let result = self.call(owner, "getUser.view", &[("username".into(), owner.into())]).await?;
        if result["user"]["username"].as_str() != Some(owner) { return Err(StatusCode::BAD_GATEWAY); }
        Ok(())
    }

    pub async fn call(&self, owner: &str, endpoint: &str, params: &[(String, String)]) -> Result<Value, StatusCode> {
        Self::valid_owner(owner)?;
        if !endpoint.ends_with(".view") || !endpoint.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
            return Err(StatusCode::BAD_REQUEST);
        }
        let response = self.client.get(format!("http://localhost/rest/{endpoint}"))
            .header("Remote-User", owner).query(&Self::query(params)).send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
        if !response.status().is_success() { return Err(StatusCode::BAD_GATEWAY); }
        let json: Value = response.json().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
        let result = json.get("subsonic-response").ok_or(StatusCode::BAD_GATEWAY)?;
        if result["status"] != "ok" { return Err(StatusCode::FORBIDDEN); }
        Ok(result.clone())
    }

    fn query(params: &[(String, String)]) -> Vec<(String, String)> {
        let mut q = vec![("v".to_string(),"1.16.1".to_string()),("c".to_string(),env!("APP_NAME").to_string()),("f".to_string(),"json".to_string())];
        q.extend(params.iter().cloned());
        q
    }

    /// Réponse brute (audio, image), transmise au fil de l'eau.
    pub async fn raw(&self, owner: &str, endpoint: &str, params: &[(String, String)], range: Option<&axum::http::HeaderValue>) -> Result<reqwest::Response, StatusCode> {
        Self::valid_owner(owner)?;
        let mut req = self.stream.get(format!("http://localhost/rest/{endpoint}")).header("Remote-User", owner).query(&Self::query(params));
        if let Some(r) = range { req = req.header("Range", r); }
        tokio::time::timeout(Duration::from_secs(30), req.send()).await
            .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?.map_err(|_| StatusCode::BAD_GATEWAY)
    }

    /// Supprime le compte Navidrome d'un membre, avec ses playlists.
    pub async fn delete_user(&self, admin: &str, name: &str) -> Result<(), StatusCode> {
        let list: Value = self.client.get("http://localhost/api/user").header("Remote-User", admin)
            .send().await.map_err(|_| StatusCode::BAD_GATEWAY)?.json().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
        let Some(id) = list.as_array().and_then(|a| a.iter().find(|u| u["userName"].as_str() == Some(name))).and_then(|u| u["id"].as_str()) else { return Ok(()) };
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') { return Err(StatusCode::BAD_GATEWAY); }
        let r = self.client.delete(format!("http://localhost/api/user/{id}")).header("Remote-User", admin).send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
        if r.status().is_success() { Ok(()) } else { Err(StatusCode::BAD_GATEWAY) }
    }

    async fn service_is_admin(&self, name: &str) -> Result<bool, StatusCode> {
        let r = self.call(name, "getUser.view", &[("username".into(), name.into())]).await?;
        Ok(r["user"]["username"].as_str() == Some(name) && r["user"]["adminRole"].as_bool() == Some(true))
    }

    /// Premier démarrage : crée le compte de service. Son mot de passe est aléatoire et
    /// jamais conservé, puisque le socket privé suffit à l'identifier.
    async fn create_service(&self, name: &str) -> Result<bool, StatusCode> {
        use base64::Engine;
        let pass = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
        let r = self.client.post("http://localhost/auth/createAdmin").json(&serde_json::json!({ "username": name, "password": pass }))
            .send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
        Ok(r.status().is_success())
    }
}

/// Attend Navidrome puis vérifie le compte de service, en expliquant tout blocage dans le journal.
pub async fn keep_service_account(nav: NavIdentityClient, name: String) {
    let mut said = "";
    loop {
        let problem = match nav.service_is_admin(&name).await {
            Ok(true) => { println!("Navidrome prêt, compte de service vérifié / Navidrome ready, service account checked : {name}"); return; }
            Ok(false) => "le compte de service n'est pas administrateur de Navidrome",
            Err(_) => match nav.create_service(&name).await {
                Ok(true) => continue,
                Ok(false) => "Navidrome a déjà un administrateur : indique son nom dans APP_NAVIDROME_ADMIN",
                Err(_) => "Navidrome ne répond pas encore sur son socket",
            },
        };
        if problem != said { eprintln!("Attente de Navidrome / Waiting for Navidrome : {}", crate::i18n::both(problem)); said = problem; }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires a disposable Navidrome Unix socket"]
    async fn isolated_navidrome_provision_and_playlist_privacy() {
        let path = std::env::var("APP_NAV_TEST_SOCKET").expect("test socket required");
        assert!(path.contains("app-socktest."));
        assert_eq!(std::env::var("APP_NAV_TEST_CONFIRM").as_deref(), Ok("isolated"));
        let c = NavIdentityClient::new(Path::new(&path)).unwrap();
        c.provision("app_test_a").await.unwrap();
        c.provision("app_test_b").await.unwrap();
        let playlist = c.call("app_test_a", "createPlaylist.view", &[("name".into(), "Temporary private test".into())]).await.unwrap();
        let id = playlist["playlist"]["id"].as_str().unwrap().to_string();
        let q = [("id".into(), id)];
        assert!(c.call("app_test_a", "getPlaylist.view", &q).await.is_ok());
        assert!(c.call("app_test_b", "getPlaylist.view", &q).await.is_err());
        assert!(c.call("", "getPlaylist.view", &q).await.is_err());
    }
    #[test]
    fn identity_must_be_present_and_not_contain_control_characters() {
        for s in ["", " ", " alice", "alice\n"] { assert!(NavIdentityClient::valid_owner(s).is_err()); }
        assert!(NavIdentityClient::valid_owner("alice").is_ok());
    }
}
