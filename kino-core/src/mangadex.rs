use crate::models::{MediaKind, ReaderChapter, ReaderMode, ReaderSeries, Result};
use serde::Deserialize;
use std::time::Duration;

const MANGADEX_API: &str = "https://api.mangadex.org";

/// MangaDex client ported from VyseTV (`lib/data/manga/sites/mangadex.dart`).
#[derive(Clone)]
pub struct MangaDexClient {
    http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
struct MdListResponse {
    #[serde(default)]
    data: Vec<MdManga>,
}

#[derive(Debug, Deserialize)]
struct MdSingleResponse {
    data: MdManga,
}

#[derive(Debug, Deserialize)]
struct MdFeedResponse {
    #[serde(default)]
    data: Vec<MdChapter>,
}

#[derive(Debug, Deserialize)]
struct MdAtHomeResponse {
    #[serde(rename = "baseUrl")]
    base_url: String,
    chapter: MdAtHomeChapter,
}

#[derive(Debug, Deserialize)]
struct MdAtHomeChapter {
    hash: String,
    #[serde(default)]
    data: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct MdManga {
    id: String,
    attributes: MdMangaAttr,
    #[serde(default)]
    relationships: Vec<MdRel>,
}

#[derive(Debug, Deserialize)]
struct MdMangaAttr {
    #[serde(default)]
    title: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    description: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    year: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct MdRel {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    attributes: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Debug, Deserialize)]
struct MdChapter {
    id: String,
    attributes: MdChapterAttr,
}

#[derive(Debug, Deserialize)]
struct MdChapterAttr {
    #[serde(default)]
    chapter: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    pages: u32,
}

impl Default for MangaDexClient {
    fn default() -> Self {
        Self::new()
    }
}

impl MangaDexClient {
    pub fn new() -> Self {
        // Note from VyseTV: non-browser UA avoids proof-of-work challenges on MangaDex API.
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent("Kino/0.1.0")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }

    pub async fn list(&self, mode: &str, page: usize) -> Result<Vec<ReaderSeries>> {
        let order = match mode {
            "popular" => "order[followedCount]=desc",
            "new" => "order[createdAt]=desc",
            _ => "order[latestUploadedChapter]=desc",
        };
        let offset = page.saturating_sub(1) * 24;
        let url = format!(
            "{MANGADEX_API}/manga?availableTranslatedLanguage[]=en&contentRating[]=safe&contentRating[]=suggestive&hasAvailableChapters=true&includes[]=cover_art&limit=24&{order}&offset={offset}"
        );
        let resp: MdListResponse = self.http.get(&url).send().await?.error_for_status()?.json().await?;
        Ok(resp.data.into_iter().map(Self::to_series).collect())
    }

    pub async fn search(&self, query: &str, page: usize) -> Result<Vec<ReaderSeries>> {
        let offset = page.saturating_sub(1) * 24;
        let url = format!(
            "{MANGADEX_API}/manga?availableTranslatedLanguage[]=en&contentRating[]=safe&contentRating[]=suggestive&hasAvailableChapters=true&includes[]=cover_art&limit=24&order[relevance]=desc&title={}&offset={offset}",
            urlencoding::encode(query.trim())
        );
        let resp: MdListResponse = self.http.get(&url).send().await?.error_for_status()?.json().await?;
        Ok(resp.data.into_iter().map(Self::to_series).collect())
    }

    pub async fn series_with_chapters(&self, manga_id: &str) -> Result<ReaderSeries> {
        let info_url = format!("{MANGADEX_API}/manga/{manga_id}?includes[]=cover_art");
        let single: MdSingleResponse = self.http.get(&info_url).send().await?.error_for_status()?.json().await?;
        let mut series = Self::to_series(single.data);

        let feed_url = format!(
            "{MANGADEX_API}/manga/{manga_id}/feed?limit=200&translatedLanguage[]=en&order[volume]=asc&order[chapter]=asc&contentRating[]=safe&contentRating[]=suggestive&includeExternalUrl=0"
        );
        let feed: MdFeedResponse = self.http.get(&feed_url).send().await?.error_for_status()?.json().await?;
        series.chapters = feed
            .data
            .into_iter()
            .filter(|c| c.attributes.pages > 0)
            .enumerate()
            .map(|(idx, c)| {
                let num = c
                    .attributes
                    .chapter
                    .as_deref()
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or((idx + 1) as f32);
                let label = match (&c.attributes.chapter, &c.attributes.title) {
                    (Some(ch), Some(t)) if !t.trim().is_empty() => format!("Ch. {ch} — {}", t.trim()),
                    (Some(ch), _) => format!("Chapter {ch}"),
                    (None, Some(t)) if !t.trim().is_empty() => t.trim().to_string(),
                    _ => format!("Chapter {}", idx + 1),
                };
                ReaderChapter {
                    id: c.id,
                    title: label,
                    number: num,
                    page_count: c.attributes.pages as usize,
                    source_path: "mangadex".into(),
                    is_archive: false,
                }
            })
            .collect();

        Ok(series)
    }

    pub async fn chapter_pages(&self, chapter_id: &str) -> Result<Vec<String>> {
        let url = format!("{MANGADEX_API}/at-home/server/{chapter_id}");
        let resp: MdAtHomeResponse = self.http.get(&url).send().await?.error_for_status()?.json().await?;
        Ok(resp
            .chapter
            .data
            .into_iter()
            .map(|file| format!("{}/data/{}/{}", resp.base_url, resp.chapter.hash, file))
            .collect())
    }

    fn to_series(m: MdManga) -> ReaderSeries {
        let title = pick_title(&m.attributes.title);
        let cover_url = m.relationships.iter().find_map(|r| {
            if r.kind == "cover_art" {
                r.attributes
                    .as_ref()
                    .and_then(|a| a.get("fileName"))
                    .and_then(|v| v.as_str())
                    .map(|f| format!("https://uploads.mangadex.org/covers/{}/{}.512.jpg", m.id, f))
            } else {
                None
            }
        });
        let _ = (m.attributes.description, m.attributes.year);
        ReaderSeries {
            id: format!("md:{}", m.id),
            title,
            kind: MediaKind::Manga,
            cover_url,
            default_mode: ReaderMode::Rtl,
            chapters: Vec::new(),
        }
    }
}

fn pick_title(map: &serde_json::Map<String, serde_json::Value>) -> String {
    for key in ["en", "ja-ro", "ko-ro", "zh-ro"] {
        if let Some(s) = map.get(key).and_then(|v| v.as_str()) {
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    map.values()
        .find_map(|v| v.as_str())
        .unwrap_or("Untitled")
        .to_string()
}
