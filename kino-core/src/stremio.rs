use crate::models::{
    Episode, InstalledAddon, KinoError, MediaDetails, MediaItem, MediaKind, Result, StreamOption,
    StremioManifest,
};
use serde::Deserialize;
use std::time::Duration;

/// Client for the Stremio v3 Addon HTTP Protocol.
#[derive(Clone)]
pub struct StremioClient {
    http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
struct StremioCatalogResponse {
    #[serde(default)]
    metas: Vec<StremioMetaStub>,
}

#[derive(Debug, Deserialize)]
struct StremioMetaResponse {
    meta: Option<StremioMetaFull>,
}

#[derive(Debug, Deserialize)]
struct StremioStreamResponse {
    #[serde(default)]
    streams: Vec<StremioRawStream>,
}

#[derive(Debug, Deserialize)]
struct StremioMetaStub {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    name: String,
    #[serde(default)]
    poster: Option<String>,
    #[serde(default)]
    background: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default, rename = "releaseInfo")]
    release_info: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default, rename = "imdbRating")]
    imdb_rating: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct StremioMetaFull {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    name: String,
    #[serde(default)]
    poster: Option<String>,
    #[serde(default)]
    background: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default, rename = "releaseInfo")]
    release_info: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default, rename = "imdbRating")]
    imdb_rating: Option<serde_json::Value>,
    #[serde(default)]
    cast: Vec<String>,
    #[serde(default)]
    director: Vec<String>,
    #[serde(default)]
    runtime: Option<String>,
    #[serde(default)]
    videos: Vec<StremioVideoStub>,
}

#[derive(Debug, Deserialize)]
struct StremioVideoStub {
    id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    season: Option<u32>,
    #[serde(default)]
    episode: Option<u32>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(default)]
    released: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StremioRawStream {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default, rename = "infoHash")]
    info_hash: Option<String>,
    #[serde(default, rename = "fileIdx")]
    file_idx: Option<u32>,
    #[serde(default, rename = "externalUrl")]
    external_url: Option<String>,
}

impl Default for StremioClient {
    fn default() -> Self {
        Self::new()
    }
}

impl StremioClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("Kino/0.1.0 (Rust)")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }

    pub fn normalize_manifest_url(input: &str) -> Result<(String, String)> {
        let trimmed = input.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return Err(KinoError::InvalidInput("Addon URL cannot be empty".into()));
        }
        let manifest_url = if trimmed.ends_with("/manifest.json") {
            trimmed.to_string()
        } else {
            format!("{trimmed}/manifest.json")
        };
        let base_url = manifest_url
            .strip_suffix("/manifest.json")
            .unwrap_or(&manifest_url)
            .to_string();
        Ok((manifest_url, base_url))
    }

    pub async fn fetch_manifest(&self, input_url: &str) -> Result<InstalledAddon> {
        let (manifest_url, base_url) = Self::normalize_manifest_url(input_url)?;
        let manifest: StremioManifest = self.http.get(&manifest_url).send().await?.error_for_status()?.json().await?;
        Ok(InstalledAddon {
            manifest_url,
            base_url,
            enabled: true,
            manifest,
        })
    }

    pub async fn fetch_catalog(
        &self,
        addon: &InstalledAddon,
        kind: &str,
        catalog_id: &str,
        search: Option<&str>,
    ) -> Result<Vec<MediaItem>> {
        let url = match search.map(str::trim).filter(|s| !s.is_empty()) {
            Some(q) => format!(
                "{}/catalog/{}/{}/search={}.json",
                addon.base_url,
                urlencoding::encode(kind),
                urlencoding::encode(catalog_id),
                urlencoding::encode(q)
            ),
            None => format!(
                "{}/catalog/{}/{}.json",
                addon.base_url,
                urlencoding::encode(kind),
                urlencoding::encode(catalog_id)
            ),
        };

        let resp: StremioCatalogResponse = self.http.get(&url).send().await?.error_for_status()?.json().await?;
        Ok(resp
            .metas
            .into_iter()
            .map(|m| MediaItem {
                id: m.id,
                kind: parse_kind(&m.kind),
                title: m.name,
                year: m.release_info,
                poster: m.poster,
                background: m.background,
                description: m.description,
                genres: m.genres,
                rating: rating_to_string(m.imdb_rating),
                source: addon.manifest.name.clone(),
            })
            .collect())
    }

    pub async fn fetch_meta(
        &self,
        addon: &InstalledAddon,
        kind: &str,
        id: &str,
    ) -> Result<Option<MediaDetails>> {
        let url = format!(
            "{}/meta/{}/{}.json",
            addon.base_url,
            urlencoding::encode(kind),
            urlencoding::encode(id)
        );
        let resp: StremioMetaResponse = self.http.get(&url).send().await?.error_for_status()?.json().await?;
        let Some(m) = resp.meta else {
            return Ok(None);
        };

        let videos = m
            .videos
            .into_iter()
            .map(|v| Episode {
                id: v.id,
                title: v.title.or(v.name).unwrap_or_else(|| "Episode".into()),
                season: v.season.unwrap_or(1),
                episode: v.episode.unwrap_or(0),
                overview: v.overview,
                thumbnail: v.thumbnail,
                released: v.released,
            })
            .collect();

        Ok(Some(MediaDetails {
            item: MediaItem {
                id: m.id,
                kind: parse_kind(&m.kind),
                title: m.name,
                year: m.release_info,
                poster: m.poster,
                background: m.background,
                description: m.description,
                genres: m.genres,
                rating: rating_to_string(m.imdb_rating),
                source: addon.manifest.name.clone(),
            },
            cast: m.cast,
            director: m.director,
            runtime: m.runtime,
            videos,
        }))
    }

    pub async fn fetch_streams(
        &self,
        addon: &InstalledAddon,
        kind: &str,
        id: &str,
    ) -> Result<Vec<StreamOption>> {
        let url = format!(
            "{}/stream/{}/{}.json",
            addon.base_url,
            urlencoding::encode(kind),
            urlencoding::encode(id)
        );
        let resp: StremioStreamResponse = self.http.get(&url).send().await?.error_for_status()?.json().await?;
        let mut out: Vec<StreamOption> = resp
            .streams
            .into_iter()
            .map(|s| {
                let title = s
                    .title
                    .or(s.description)
                    .or_else(|| s.name.clone())
                    .unwrap_or_else(|| "Stream".into());
                let quality_score = score_stream_quality(&title, s.name.as_deref());
                StreamOption {
                    addon_id: addon.manifest.id.clone(),
                    addon_name: addon.manifest.name.clone(),
                    title,
                    name: s.name,
                    url: s.url,
                    info_hash: s.info_hash,
                    file_idx: s.file_idx,
                    external_url: s.external_url,
                    quality_score,
                    subtitles: Vec::new(),
                }
            })
            .collect();
        out.sort_by(|a, b| b.quality_score.cmp(&a.quality_score));
        Ok(out)
    }

    /// Built-in default Cinemeta addon metadata for instant movie/series discovery.
    pub fn default_cinemeta_addon() -> InstalledAddon {
        InstalledAddon {
            manifest_url: "https://v3-cinemeta.strem.io/manifest.json".into(),
            base_url: "https://v3-cinemeta.strem.io".into(),
            enabled: true,
            manifest: StremioManifest {
                id: "com.linvo.cinemeta".into(),
                version: "3.0.13".into(),
                name: "Cinemeta".into(),
                description: Some("Official Stremio catalog for Movies & Series".into()),
                logo: None,
                types: vec!["movie".into(), "series".into()],
                resources: vec![
                    serde_json::json!("catalog"),
                    serde_json::json!("meta"),
                ],
                catalogs: vec![
                    crate::models::StremioCatalogRef {
                        kind: "movie".into(),
                        id: "top".into(),
                        name: Some("Popular Movies".into()),
                    },
                    crate::models::StremioCatalogRef {
                        kind: "series".into(),
                        id: "top".into(),
                        name: Some("Popular Series".into()),
                    },
                ],
            },
        }
    }
}

fn parse_kind(kind: &str) -> MediaKind {
    match kind.to_lowercase().as_str() {
        "series" => MediaKind::Series,
        "manga" => MediaKind::Manga,
        "comic" => MediaKind::Comic,
        _ => MediaKind::Movie,
    }
}

fn rating_to_string(val: Option<serde_json::Value>) -> Option<String> {
    match val? {
        serde_json::Value::String(s) if !s.is_empty() => Some(s),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Scores stream quality for ranking (4K/2160p > 1080p > 720p, HDR/DV bonus).
pub fn score_stream_quality(title: &str, name: Option<&str>) -> i32 {
    let hay = format!("{} {}", name.unwrap_or(""), title).to_lowercase();
    let mut score = 0;
    if hay.contains("2160p") || hay.contains("4k") || hay.contains("uhd") {
        score += 400;
    } else if hay.contains("1080p") {
        score += 300;
    } else if hay.contains("720p") {
        score += 200;
    } else if hay.contains("480p") {
        score += 100;
    }
    if hay.contains("dolby") || hay.contains("dv") || hay.contains("hdr") {
        score += 40;
    }
    if hay.contains("remux") || hay.contains("bluray") {
        score += 25;
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_manifest_urls() {
        let (m, b) = StremioClient::normalize_manifest_url("https://v3-cinemeta.strem.io/").unwrap();
        assert_eq!(m, "https://v3-cinemeta.strem.io/manifest.json");
        assert_eq!(b, "https://v3-cinemeta.strem.io");

        let (m2, b2) = StremioClient::normalize_manifest_url("https://addon.example/manifest.json").unwrap();
        assert_eq!(m2, "https://addon.example/manifest.json");
        assert_eq!(b2, "https://addon.example");
    }

    #[test]
    fn ranks_stream_quality() {
        assert!(score_stream_quality("Movie 2160p HDR10+", None) > score_stream_quality("Movie 1080p WEB-DL", None));
        assert!(score_stream_quality("Movie 1080p", None) > score_stream_quality("Movie 720p", None));
    }
}
