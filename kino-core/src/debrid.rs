use crate::models::{KinoError, Result};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
use serde::Serialize;
use std::time::Duration;

/// Debrid resolver ported from VyseTV (`real_debrid_service.dart` & `torbox_service.dart`).
#[derive(Clone)]
pub struct DebridClient {
    http: reqwest::Client,
}

#[derive(Debug, Clone, Serialize)]
pub struct DebridResolved {
    pub provider: String,
    pub filename: String,
    pub url: String,
}

impl Default for DebridClient {
    fn default() -> Self {
        Self::new()
    }
}

impl DebridClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("Kino/0.1.0")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }

    pub async fn verify_real_debrid(&self, token: &str) -> Result<String> {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", token.trim()))
                .map_err(|_| KinoError::InvalidInput("Invalid token header".into()))?,
        );
        let resp = self
            .http
            .get("https://api.real-debrid.com/rest/1.0/user")
            .headers(headers)
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await?;
        Ok(resp
            .get("username")
            .and_then(|v| v.as_str())
            .unwrap_or("Verified")
            .to_string())
    }

    pub async fn verify_torbox(&self, key: &str) -> Result<String> {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", key.trim()))
                .map_err(|_| KinoError::InvalidInput("Invalid key header".into()))?,
        );
        let resp = self
            .http
            .get("https://api.torbox.app/v1/api/user/me")
            .headers(headers)
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await?;
        if resp.get("success").and_then(|v| v.as_bool()) != Some(true) {
            return Err(KinoError::InvalidInput("TorBox rejected API key".into()));
        }
        Ok(resp
            .pointer("/data/email")
            .and_then(|v| v.as_str())
            .unwrap_or("Verified")
            .to_string())
    }

    pub async fn resolve_real_debrid(&self, token: &str, magnet: &str) -> Result<DebridResolved> {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", token.trim()))
                .map_err(|_| KinoError::InvalidInput("Invalid token".into()))?,
        );

        let add = self
            .http
            .post("https://api.real-debrid.com/rest/1.0/torrents/addMagnet")
            .headers(headers.clone())
            .form(&[("magnet", magnet)])
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await?;

        let torrent_id = add
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| KinoError::NotFound("Real-Debrid did not return torrent id".into()))?;

        // Select all files so Real-Debrid populates links
        let _ = self
            .http
            .post(format!("https://api.real-debrid.com/rest/1.0/torrents/selectFiles/{torrent_id}"))
            .headers(headers.clone())
            .form(&[("files", "all")])
            .send()
            .await;

        let mut link_to_unrestrict = None;
        for _ in 0..8 {
            let info = self
                .http
                .get(format!("https://api.real-debrid.com/rest/1.0/torrents/info/{torrent_id}"))
                .headers(headers.clone())
                .send()
                .await?
                .json::<serde_json::Value>()
                .await?;
            if let Some(links) = info.get("links").and_then(|v| v.as_array()) {
                if let Some(first) = links.first().and_then(|v| v.as_str()) {
                    link_to_unrestrict = Some(first.to_string());
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(800)).await;
        }

        let link = link_to_unrestrict
            .ok_or_else(|| KinoError::NotFound("Torrent is not cached or still downloading on Real-Debrid".into()))?;

        let unrestrict = self
            .http
            .post("https://api.real-debrid.com/rest/1.0/unrestrict/link")
            .headers(headers)
            .form(&[("link", link.as_str())])
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await?;

        let download = unrestrict
            .get("download")
            .and_then(|v| v.as_str())
            .ok_or_else(|| KinoError::NotFound("Missing download URL from Real-Debrid".into()))?;
        let filename = unrestrict
            .get("filename")
            .and_then(|v| v.as_str())
            .unwrap_or("video.mp4")
            .to_string();

        Ok(DebridResolved {
            provider: "Real-Debrid".into(),
            filename,
            url: download.to_string(),
        })
    }

    pub async fn resolve_torbox(&self, key: &str, magnet: &str) -> Result<DebridResolved> {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", key.trim()))
                .map_err(|_| KinoError::InvalidInput("Invalid key".into()))?,
        );

        let create = self
            .http
            .post("https://api.torbox.app/v1/api/torrents/createtorrent")
            .headers(headers.clone())
            .form(&[("magnet", magnet)])
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await?;

        let torrent_id = create
            .pointer("/data/torrent_id")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| KinoError::NotFound("TorBox did not return torrent_id".into()))?;

        let mut file_id = None;
        let mut filename = "video.mp4".to_string();
        for _ in 0..8 {
            let list = self
                .http
                .get(format!("https://api.torbox.app/v1/api/torrents/mylist?id={torrent_id}&bypass_cache=true"))
                .headers(headers.clone())
                .send()
                .await?
                .json::<serde_json::Value>()
                .await?;
            if let Some(files) = list.pointer("/data/files").and_then(|v| v.as_array()) {
                if let Some(best) = files.iter().max_by_key(|f| f.get("size").and_then(|s| s.as_u64()).unwrap_or(0)) {
                    file_id = best.get("id").and_then(|v| v.as_i64());
                    if let Some(name) = best.get("name").and_then(|v| v.as_str()) {
                        filename = name.to_string();
                    }
                    if file_id.is_some() {
                        break;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(800)).await;
        }

        let fid = file_id.ok_or_else(|| KinoError::NotFound("No files ready on TorBox yet".into()))?;
        let dl = self
            .http
            .get(format!(
                "https://api.torbox.app/v1/api/torrents/requestdl?token={}&torrent_id={torrent_id}&file_id={fid}",
                urlencoding::encode(key.trim())
            ))
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await?;

        let url = dl
            .get("data")
            .and_then(|v| v.as_str())
            .ok_or_else(|| KinoError::NotFound("Missing download URL from TorBox".into()))?;

        Ok(DebridResolved {
            provider: "TorBox".into(),
            filename,
            url: url.to_string(),
        })
    }
}
