use crate::models::{Episode, MediaDetails, MediaItem, MediaKind, Result, StreamOption, SubtitleTrack};
use crate::stremio::score_stream_quality;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ORIGIN, REFERER, USER_AGENT};
use serde::Deserialize;
use std::time::Duration;

const ANILIST_URL: &str = "https://graphql.anilist.co";
const ANIFLIX_API: &str = "https://api.aniflix.uno";
const ANIFLIX_ORIGIN: &str = "https://aniflix.uno";
const RECLOUD_BASE: &str = "https://cdn.4animo.xyz";

/// Anime catalog & streaming client ported from VyseTV (`anilist.dart` & `anime_sources.dart`).
#[derive(Clone)]
pub struct AnimeClient {
    http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
struct AniListGqlResponse {
    data: Option<AniListData>,
}

#[derive(Debug, Deserialize)]
struct AniListData {
    #[serde(rename = "Page")]
    page: Option<AniListPage>,
    #[serde(rename = "Media")]
    media: Option<AniListMedia>,
}

#[derive(Debug, Deserialize)]
struct AniListPage {
    #[serde(default)]
    media: Vec<AniListMedia>,
}

#[derive(Debug, Deserialize)]
struct AniListMedia {
    id: u64,
    title: AniListTitle,
    #[serde(default)]
    description: Option<String>,
    #[serde(default, rename = "seasonYear")]
    season_year: Option<u32>,
    #[serde(default)]
    episodes: Option<u32>,
    #[serde(default, rename = "averageScore")]
    average_score: Option<u32>,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default, rename = "coverImage")]
    cover_image: Option<AniListCover>,
    #[serde(default, rename = "bannerImage")]
    banner_image: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AniListTitle {
    #[serde(default)]
    english: Option<String>,
    #[serde(default)]
    romaji: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AniListCover {
    #[serde(default, rename = "extraLarge")]
    extra_large: Option<String>,
    #[serde(default)]
    large: Option<String>,
}

impl Default for AnimeClient {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimeClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }

    pub async fn list(&self, mode: &str, page: usize) -> Result<Vec<MediaItem>> {
        let sort = match mode {
            "trending" => "TRENDING_DESC",
            "airing" => "UPDATED_AT_DESC",
            _ => "POPULARITY_DESC",
        };
        let query = format!(
            "query ($page: Int) {{ Page(page: $page, perPage: 24) {{ media(type: ANIME, isAdult: false, sort: [{sort}]) {{ id title {{ english romaji }} description(asHtml: false) seasonYear episodes averageScore genres coverImage {{ extraLarge large }} bannerImage }} }} }}"
        );
        let body = serde_json::json!({ "query": query, "variables": { "page": page.max(1) } });
        let resp: AniListGqlResponse = self
            .http
            .post(ANILIST_URL)
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let items = resp
            .data
            .and_then(|d| d.page)
            .map(|p| p.media.into_iter().map(Self::to_media_item).collect())
            .unwrap_or_default();
        Ok(items)
    }

    pub async fn search(&self, q: &str, page: usize) -> Result<Vec<MediaItem>> {
        let query = "query ($page: Int, $search: String) { Page(page: $page, perPage: 24) { media(type: ANIME, isAdult: false, search: $search, sort: [SEARCH_MATCH]) { id title { english romaji } description(asHtml: false) seasonYear episodes averageScore genres coverImage { extraLarge large } bannerImage } } }";
        let body = serde_json::json!({
            "query": query,
            "variables": { "page": page.max(1), "search": q.trim() }
        });
        let resp: AniListGqlResponse = self
            .http
            .post(ANILIST_URL)
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let items = resp
            .data
            .and_then(|d| d.page)
            .map(|p| p.media.into_iter().map(Self::to_media_item).collect())
            .unwrap_or_default();
        Ok(items)
    }

    pub async fn details(&self, anilist_id: u64) -> Result<Option<MediaDetails>> {
        let query = "query ($id: Int) { Media(id: $id, type: ANIME) { id title { english romaji } description(asHtml: false) seasonYear episodes averageScore genres coverImage { extraLarge large } bannerImage } }";
        let body = serde_json::json!({ "query": query, "variables": { "id": anilist_id } });
        let resp: AniListGqlResponse = self
            .http
            .post(ANILIST_URL)
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let Some(m) = resp.data.and_then(|d| d.media) else {
            return Ok(None);
        };
        let total_eps = m.episodes.unwrap_or(12).min(200);
        let item = Self::to_media_item(m);
        let videos = (1..=total_eps)
            .map(|ep| Episode {
                id: format!("al:{anilist_id}:{ep}"),
                title: format!("Episode {ep}"),
                season: 1,
                episode: ep,
                overview: None,
                thumbnail: item.poster.clone(),
                released: None,
            })
            .collect();

        Ok(Some(MediaDetails {
            item,
            cast: Vec::new(),
            director: Vec::new(),
            runtime: Some("24 min".into()),
            videos,
        }))
    }

    /// Fetches Subbed & Dubbed HLS streams from Aniflix & ReCloud in parallel.
    pub async fn fetch_streams(&self, anilist_id: u64, episode: u32) -> Vec<StreamOption> {
        let (sub_af, dub_af, sub_rc, dub_rc) = tokio::join!(
            self.fetch_aniflix(anilist_id, episode, false),
            self.fetch_aniflix(anilist_id, episode, true),
            self.fetch_recloud(anilist_id, episode, false),
            self.fetch_recloud(anilist_id, episode, true),
        );
        let mut all = Vec::new();
        all.extend(sub_af);
        all.extend(dub_af);
        all.extend(sub_rc);
        all.extend(dub_rc);
        all.sort_by(|a, b| b.quality_score.cmp(&a.quality_score));
        all
    }

    async fn fetch_aniflix(&self, id: u64, episode: u32, dub: bool) -> Vec<StreamOption> {
        let cat = if dub { "dub" } else { "sub" };
        let site = if dub { "anipm" } else { "anikoto" };
        let url = format!(
            "{ANIFLIX_API}/api/anime/sources?provider=anivexa&episodeId=watch/{site}/{id}/{cat}/{site}-{episode}&anilistId={id}&category={cat}&sourceVersion=4"
        );
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(ORIGIN, HeaderValue::from_static(ANIFLIX_ORIGIN));
        headers.insert(REFERER, HeaderValue::from_static("https://aniflix.uno/"));

        let Ok(resp) = self.http.get(&url).headers(headers).send().await else {
            return Vec::new();
        };
        let Ok(json) = resp.json::<serde_json::Value>().await else {
            return Vec::new();
        };
        if json.get("available").and_then(|v| v.as_bool()) != Some(true) {
            return Vec::new();
        }
        let lang_key = if dub { "eng" } else { "jap" };
        let Some(sources) = json.pointer(&format!("/sources/{lang_key}")).and_then(|v| v.as_array()) else {
            return Vec::new();
        };

        let subtitles: Vec<SubtitleTrack> = json
            .get("subtitles")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| {
                        let raw = t.get("url")?.as_str()?;
                        if raw.is_empty() {
                            return None;
                        }
                        let full = if raw.starts_with("http") {
                            raw.to_string()
                        } else {
                            format!("{ANIFLIX_API}{raw}")
                        };
                        let lang = t.get("label").and_then(|v| v.as_str()).unwrap_or("English").to_string();
                        Some(SubtitleTrack { lang, url: full })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut out = Vec::new();
        for s in sources {
            let stream_url = s
                .get("rawUrl")
                .or_else(|| s.get("fallbackUrl"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !stream_url.starts_with("http") {
                continue;
            }
            let referer = s
                .get("referer")
                .and_then(|v| v.as_str())
                .filter(|r| r.starts_with("http"))
                .unwrap_or("https://aniflix.uno/");
            let label = if dub { "Aniflix Dub" } else { "Aniflix Sub" };
            out.push(StreamOption {
                addon_id: format!("kino.anime.aniflix.{cat}"),
                addon_name: format!("{label} (VyseTV Anime)"),
                title: format!("{label} — Episode {episode}"),
                name: Some(label.into()),
                url: Some(stream_url.to_string()),
                info_hash: None,
                file_idx: None,
                external_url: Some(referer.to_string()),
                quality_score: score_stream_quality("1080p", None) + if dub { 90 } else { 100 },
                subtitles: subtitles.clone(),
            });
            break;
        }
        out
    }

    async fn fetch_recloud(&self, id: u64, episode: u32, dub: bool) -> Vec<StreamOption> {
        let mode = if dub { "dub" } else { "sub" };
        let embed_url = format!("{RECLOUD_BASE}/embed/ani/{id}/{episode}/{mode}?k=1");
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36"));
        headers.insert(REFERER, HeaderValue::from_static("https://google.com/"));

        let Ok(page_res) = self.http.get(&embed_url).headers(headers).send().await else {
            return Vec::new();
        };
        let Ok(html) = page_res.text().await else {
            return Vec::new();
        };
        let Some(sources_path) = extract_sources_url(&html) else {
            return Vec::new();
        };
        let sources_url = if sources_path.starts_with("http") {
            sources_path
        } else {
            format!("{RECLOUD_BASE}{sources_path}")
        };

        let mut api_headers = HeaderMap::new();
        api_headers.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
        if let Ok(ref_val) = HeaderValue::from_str(&embed_url) {
            api_headers.insert(REFERER, ref_val);
        }
        let Ok(data_res) = self.http.get(&sources_url).headers(api_headers).send().await else {
            return Vec::new();
        };
        let Ok(data) = data_res.json::<serde_json::Value>().await else {
            return Vec::new();
        };
        let Some(file) = data.pointer("/sources/0/file").and_then(|v| v.as_str()) else {
            return Vec::new();
        };
        if file.is_empty() {
            return Vec::new();
        }
        let full_file = if file.starts_with("http") {
            file.to_string()
        } else {
            format!("{RECLOUD_BASE}{file}")
        };
        let label = if dub { "ReCloud Dub" } else { "ReCloud Sub" };
        vec![StreamOption {
            addon_id: format!("kino.anime.recloud.{mode}"),
            addon_name: format!("{label} (VyseTV Anime)"),
            title: format!("{label} — Episode {episode}"),
            name: Some(label.into()),
            url: Some(full_file),
            info_hash: None,
            file_idx: None,
            external_url: Some(format!("{RECLOUD_BASE}/")),
            quality_score: 380 + if dub { 0 } else { 10 },
            subtitles: Vec::new(),
        }]
    }

    fn to_media_item(m: AniListMedia) -> MediaItem {
        let title = m
            .title
            .english
            .filter(|s| !s.is_empty())
            .or(m.title.romaji)
            .unwrap_or_else(|| "Untitled Anime".into());
        let poster = m
            .cover_image
            .and_then(|c| c.extra_large.or(c.large));
        let desc = m.description.map(|d| d.replace("<br>", " ").replace("<i>", "").replace("</i>", ""));
        MediaItem {
            id: format!("al:{}", m.id),
            kind: MediaKind::Series,
            title,
            year: m.season_year.map(|y| y.to_string()),
            poster,
            background: m.banner_image,
            description: desc,
            genres: m.genres,
            rating: m.average_score.map(|s| format!("{:.1}", s as f32 / 10.0)),
            source: "AniList (VyseTV)".into(),
        }
    }
}

fn extract_sources_url(html: &str) -> Option<String> {
    let idx = html.find("sourcesUrl")?;
    let rest = &html[idx..];
    let eq = rest.find('=')?;
    let after_eq = rest[eq + 1..].trim_start();
    let quote = after_eq.chars().next()?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    let inner = &after_eq[1..];
    let end = inner.find(quote)?;
    Some(inner[..end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_recloud_sources_url() {
        let html = r#"<script>var sourcesUrl = '/api/source/abc123?k=1';</script>"#;
        assert_eq!(
            extract_sources_url(html).as_deref(),
            Some("/api/source/abc123?k=1")
        );
    }

    #[tokio::test]
    async fn fetches_anilist_popular_catalog() {
        let client = AnimeClient::new();
        let items = client.list("popular", 1).await.expect("anilist list");
        assert!(!items.is_empty(), "expected popular anime items from AniList");
        assert!(items[0].id.starts_with("al:"));
    }
}
