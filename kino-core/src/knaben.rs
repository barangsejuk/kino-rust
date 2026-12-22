use crate::models::{Result, StreamOption};
use crate::stremio::score_stream_quality;
use serde::Deserialize;
use std::collections::HashSet;
use std::time::Duration;

const KNABEN_API: &str = "https://api.knaben.org/v1";

/// Built-in torrent source ported from VyseTV (`lib/data/sources/knaben.dart`).
#[derive(Clone)]
pub struct KnabenClient {
    http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
struct KnabenApiResponse {
    #[serde(default)]
    hits: Vec<KnabenRawHit>,
}

#[derive(Debug, Deserialize)]
struct KnabenRawHit {
    #[serde(default)]
    title: String,
    #[serde(default)]
    hash: Option<String>,
    #[serde(default, rename = "magnetUrl")]
    magnet_url: Option<String>,
    #[serde(default)]
    bytes: Option<u64>,
    #[serde(default)]
    seeders: u32,
    #[serde(default, rename = "categoryId")]
    category_id: Vec<i64>,
}

impl Default for KnabenClient {
    fn default() -> Self {
        Self::new()
    }
}

impl KnabenClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }

    pub async fn search_streams(
        &self,
        title: &str,
        is_series: bool,
        year: Option<&str>,
        season: Option<u32>,
        episode: Option<u32>,
    ) -> Result<Vec<StreamOption>> {
        let clean = title.trim();
        if clean.is_empty() {
            return Ok(Vec::new());
        }

        let mut queries = Vec::new();
        if !is_series {
            if let Some(y) = year.map(str::trim).filter(|s| !s.is_empty()) {
                queries.push(format!("{clean} {y}"));
            } else {
                queries.push(clean.to_string());
            }
        } else {
            if let (Some(s), Some(e)) = (season, episode) {
                queries.push(format!("{clean} s{s:02}e{e:02}"));
            }
            if let Some(s) = season {
                queries.push(format!("{clean} s{s:02}"));
            } else {
                queries.push(clean.to_string());
            }
        }

        let mut seen = HashSet::new();
        let mut streams = Vec::new();

        for q in queries {
            if let Ok(hits) = self.query_api(&q).await {
                for h in hits {
                    let Some(hash) = extract_info_hash(h.hash.as_deref(), h.magnet_url.as_deref()) else {
                        continue;
                    };
                    if !seen.insert(hash.clone()) {
                        continue;
                    }
                    let size_label = h.bytes.map(format_bytes).unwrap_or_default();
                    let label = if size_label.is_empty() {
                        format!("{} • {} seeders", h.title, h.seeders)
                    } else {
                        format!("{} • {} • {} seeders", h.title, size_label, h.seeders)
                    };
                    let quality_score = score_stream_quality(&h.title, None) + (h.seeders.min(200) as i32);
                    streams.push(StreamOption {
                        addon_id: "kino.knaben".into(),
                        addon_name: "Knaben (VyseTV Source)".into(),
                        title: label,
                        name: Some(format!("Knaben • {}S", h.seeders)),
                        url: None,
                        info_hash: Some(hash),
                        file_idx: None,
                        external_url: h.magnet_url,
                        quality_score,
                        subtitles: Vec::new(),
                    });
                }
            }
        }

        streams.sort_by(|a, b| b.quality_score.cmp(&a.quality_score));
        Ok(streams)
    }

    async fn query_api(&self, query: &str) -> Result<Vec<KnabenRawHit>> {
        let body = serde_json::json!({
            "query": query,
            "search_field": "title",
            "order_by": "seeders",
            "order_direction": "desc",
            "size": 30,
            "categories": [2000000, 3000000, 6000000],
            "hide_unsafe": true,
            "hide_xxx": true
        });
        let resp: KnabenApiResponse = self
            .http
            .post(KNABEN_API)
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        Ok(resp
            .hits
            .into_iter()
            .filter(|h| {
                h.category_id.is_empty()
                    || h.category_id
                        .iter()
                        .any(|c| matches!(c - (c % 1_000_000), 2_000_000 | 3_000_000 | 6_000_000))
            })
            .collect())
    }
}

fn extract_info_hash(hash: Option<&str>, magnet: Option<&str>) -> Option<String> {
    if let Some(h) = hash.map(str::trim).filter(|s| s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit())) {
        return Some(h.to_ascii_lowercase());
    }
    if let Some(m) = magnet {
        if let Some(idx) = m.to_ascii_lowercase().find("urn:btih:") {
            let rest = &m[idx + 9..];
            let candidate: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if candidate.len() == 40 {
                return Some(candidate.to_ascii_lowercase());
            }
        }
    }
    None
}

fn format_bytes(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else {
        format!("{:.0} MB", b / MB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_info_hash_from_magnet() {
        let magnet = "magnet:?xt=urn:btih:ABCDEF0123456789ABCDEF0123456789ABCDEF01&dn=Test";
        assert_eq!(
            extract_info_hash(None, Some(magnet)).as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef01")
        );
    }
}
