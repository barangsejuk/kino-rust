use crate::models::{StreamOption, SubtitleTrack};
use crate::stremio::score_stream_quality;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ORIGIN, REFERER, USER_AGENT};
use serde::Deserialize;
use std::collections::HashSet;
use std::time::Duration;

const SDK_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.0.0 Safari/537.36";
const TMDB_API_KEY: &str = "b3556f3b206e16f82df4d1f6fd4545e6";

/// Direct HTTP/HLS Film & Series scrapers ported from VyseTV (`film_sources/scrapers.dart`).
#[derive(Clone)]
pub struct FilmSourcesClient {
    http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
struct TmdbFindResponse {
    #[serde(default)]
    movie_results: Vec<TmdbIdHit>,
    #[serde(default)]
    tv_results: Vec<TmdbIdHit>,
}

#[derive(Debug, Deserialize)]
struct TmdbIdHit {
    id: u64,
}

impl Default for FilmSourcesClient {
    fn default() -> Self {
        Self::new()
    }
}

impl FilmSourcesClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(SDK_UA)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }

    /// Queries VyseTV's top direct HTTP/HLS scrapers in parallel.
    pub async fn fetch_direct_streams(
        &self,
        id: &str,
        is_series: bool,
        season: Option<u32>,
        episode: Option<u32>,
    ) -> Vec<StreamOption> {
        let base_id = id.split(':').next().unwrap_or(id);
        let imdb_id = if base_id.starts_with("tt") {
            Some(base_id.to_string())
        } else {
            None
        };

        let tmdb_id = if let Some(rest) = base_id.strip_prefix("tmdb:") {
            Some(rest.to_string())
        } else if base_id.chars().all(|c| c.is_ascii_digit()) {
            Some(base_id.to_string())
        } else if let Some(ref imdb) = imdb_id {
            self.resolve_tmdb_from_imdb(imdb, is_series).await
        } else {
            None
        };

        let s = season.unwrap_or(1);
        let e = episode.unwrap_or(1);

        let (r_111477, r_vidlink, r_vidzee, r_cno) = tokio::join!(
            self.scrape_111477(imdb_id.as_deref(), tmdb_id.as_deref(), is_series, s, e),
            self.scrape_vidlink(tmdb_id.as_deref(), is_series, s, e),
            self.scrape_vidzee(tmdb_id.as_deref(), is_series, s, e),
            self.scrape_cno(tmdb_id.as_deref(), is_series, s, e),
        );

        let mut seen = HashSet::new();
        let mut all = Vec::new();
        for item in r_111477
            .into_iter()
            .chain(r_vidlink)
            .chain(r_vidzee)
            .chain(r_cno)
        {
            if let Some(ref u) = item.url {
                if seen.insert(u.clone()) {
                    all.push(item);
                }
            }
        }
        all.sort_by(|a, b| b.quality_score.cmp(&a.quality_score));
        all
    }

    async fn resolve_tmdb_from_imdb(&self, imdb: &str, is_series: bool) -> Option<String> {
        let url = format!(
            "https://api.themoviedb.org/3/find/{}?api_key={TMDB_API_KEY}&external_source=imdb_id",
            urlencoding::encode(imdb)
        );
        let resp: TmdbFindResponse = self.http.get(&url).send().await.ok()?.json().await.ok()?;
        let hit = if is_series {
            resp.tv_results.first().or_else(|| resp.movie_results.first())
        } else {
            resp.movie_results.first().or_else(|| resp.tv_results.first())
        };
        hit.map(|h| h.id.to_string())
    }

    /// Port of `s111477` from VyseTV `scrapers.dart`: returns direct 4K/1080p video files.
    async fn scrape_111477(
        &self,
        imdb_id: Option<&str>,
        tmdb_id: Option<&str>,
        is_series: bool,
        season: u32,
        episode: u32,
    ) -> Vec<StreamOption> {
        let config = "https://a.111477.xyz/::sort=file-desc::limit=3";
        let b64 = URL_SAFE_NO_PAD.encode(config.as_bytes());
        let addon_base = format!("https://st.111477.xyz/config/{b64}");

        let mut targets = Vec::new();
        if let Some(imdb) = imdb_id {
            targets.push(imdb.to_string());
        }
        if let Some(tmdb) = tmdb_id {
            targets.push(format!("tmdb:{tmdb}"));
        }

        let mut out = Vec::new();
        for target in targets {
            let endpoint = if is_series {
                format!("{addon_base}/stream/series/{target}:{season}:{episode}.json")
            } else {
                format!("{addon_base}/stream/movie/{target}.json")
            };
            let Ok(resp) = self.http.get(&endpoint).send().await else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(json) = resp.json::<serde_json::Value>().await else {
                continue;
            };
            let Some(streams) = json.get("streams").and_then(|v| v.as_array()) else {
                continue;
            };
            for item in streams {
                let Some(url) = item.get("url").and_then(|v| v.as_str()).map(str::trim) else {
                    continue;
                };
                if !url.starts_with("http") {
                    continue;
                }
                let title = item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .or_else(|| item.get("name").and_then(|v| v.as_str()))
                    .unwrap_or("111477 Direct")
                    .trim()
                    .to_string();
                let score = score_stream_quality(&title, Some("111477")) + 150;
                out.push(StreamOption {
                    addon_id: "kino.vyse.111477".into(),
                    addon_name: "111477 (VyseTV Direct)".into(),
                    title,
                    name: Some("111477".into()),
                    url: Some(url.to_string()),
                    info_hash: None,
                    file_idx: None,
                    external_url: None,
                    quality_score: score,
                    subtitles: Vec::new(),
                });
            }
            if !out.is_empty() {
                break;
            }
        }
        out
    }

    /// Port of `vidlink` from VyseTV `scrapers.dart`: HLS playlists + multi-quality MP4 files.
    async fn scrape_vidlink(
        &self,
        tmdb_id: Option<&str>,
        is_series: bool,
        season: u32,
        episode: u32,
    ) -> Vec<StreamOption> {
        let Some(tmdb) = tmdb_id else {
            return Vec::new();
        };
        let enc_url = format!("https://enc-dec.app/api/enc-vidlink?text={tmdb}");
        let Ok(enc_resp) = self.http.get(&enc_url).send().await else {
            return Vec::new();
        };
        let Ok(enc_json) = enc_resp.json::<serde_json::Value>().await else {
            return Vec::new();
        };
        let Some(token) = enc_json.get("result").and_then(|v| v.as_str()) else {
            return Vec::new();
        };

        let base = "https://vidlink.pro";
        let api_url = if is_series {
            format!("{base}/api/b/tv/{token}/{season}/{episode}")
        } else {
            format!("{base}/api/b/movie/{token}")
        };

        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(SDK_UA));
        headers.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
        headers.insert(ORIGIN, HeaderValue::from_static(base));
        headers.insert(REFERER, HeaderValue::from_static("https://vidlink.pro/"));

        let Ok(resp) = self.http.get(&api_url).headers(headers).send().await else {
            return Vec::new();
        };
        if !resp.status().is_success() {
            return Vec::new();
        }
        let Ok(json) = resp.json::<serde_json::Value>().await else {
            return Vec::new();
        };
        let Some(stream) = json.get("stream") else {
            return Vec::new();
        };

        let subtitles: Vec<SubtitleTrack> = stream
            .get("captions")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| {
                        let url = c.get("url")?.as_str()?.to_string();
                        let lang = c.get("language").and_then(|v| v.as_str()).unwrap_or("Sub").to_string();
                        Some(SubtitleTrack { lang, url })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut out = Vec::new();
        if let Some(playlist) = stream.get("playlist").and_then(|v| v.as_str()) {
            if !playlist.is_empty() {
                out.push(StreamOption {
                    addon_id: "kino.vyse.vidlink".into(),
                    addon_name: "VidLink (VyseTV Direct)".into(),
                    title: "VidLink Auto HLS".into(),
                    name: Some("VidLink HLS".into()),
                    url: Some(playlist.to_string()),
                    info_hash: None,
                    file_idx: None,
                    external_url: Some("https://vidlink.pro/".into()),
                    quality_score: 420,
                    subtitles: subtitles.clone(),
                });
            }
        }

        if let Some(qualities) = stream.get("qualities").and_then(|v| v.as_object()) {
            for (q_key, q_val) in qualities {
                if let Some(url) = q_val.get("url").and_then(|v| v.as_str()) {
                    if !url.is_empty() {
                        let label = format!("VidLink {q_key}p MP4");
                        let score = score_stream_quality(&label, None) + 180;
                        out.push(StreamOption {
                            addon_id: "kino.vyse.vidlink".into(),
                            addon_name: "VidLink (VyseTV Direct)".into(),
                            title: label,
                            name: Some(format!("VidLink {q_key}p")),
                            url: Some(url.to_string()),
                            info_hash: None,
                            file_idx: None,
                            external_url: None,
                            quality_score: score,
                            subtitles: subtitles.clone(),
                        });
                    }
                }
            }
        }

        out
    }

    /// Port of `vidzee` from VyseTV `scrapers.dart`.
    async fn scrape_vidzee(
        &self,
        tmdb_id: Option<&str>,
        is_series: bool,
        season: u32,
        episode: u32,
    ) -> Vec<StreamOption> {
        let Some(tmdb) = tmdb_id else {
            return Vec::new();
        };
        let (a, b, c) = tokio::join!(
            self.scrape_vidzee_one(tmdb, is_series, season, episode, "dcloud"),
            self.scrape_vidzee_one(tmdb, is_series, season, episode, "ipcloud"),
            self.scrape_vidzee_one(tmdb, is_series, season, episode, "tik"),
        );
        [a, b, c].into_iter().flatten().collect()
    }

    async fn scrape_vidzee_one(
        &self,
        tmdb: &str,
        is_series: bool,
        season: u32,
        episode: u32,
        svc: &str,
    ) -> Option<StreamOption> {
        let url = if is_series {
            format!("https://core.vidzee.wtf/streams/tv/{tmdb}/{season}/{episode}?s={svc}")
        } else {
            format!("https://core.vidzee.wtf/streams/movie/{tmdb}?s={svc}")
        };
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(SDK_UA));
        headers.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
        headers.insert(ORIGIN, HeaderValue::from_static("https://player.vidzee.wtf"));
        headers.insert(REFERER, HeaderValue::from_static("https://player.vidzee.wtf/"));

        let resp = self.http.get(&url).headers(headers).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let json = resp.json::<serde_json::Value>().await.ok()?;
        let stream_url = json.get("url").and_then(|v| v.as_str())?;
        if !stream_url.starts_with("http") {
            return None;
        }
        Some(StreamOption {
            addon_id: "kino.vyse.vidzee".into(),
            addon_name: "VidZee (VyseTV Direct)".into(),
            title: format!("VidZee ({svc})"),
            name: Some(format!("VidZee {svc}")),
            url: Some(stream_url.to_string()),
            info_hash: None,
            file_idx: None,
            external_url: Some("https://player.vidzee.wtf/".into()),
            quality_score: 360,
            subtitles: Vec::new(),
        })
    }

    /// Port of `cno` from VyseTV `scrapers.dart`.
    async fn scrape_cno(
        &self,
        tmdb_id: Option<&str>,
        is_series: bool,
        season: u32,
        episode: u32,
    ) -> Vec<StreamOption> {
        let Some(tmdb) = tmdb_id else {
            return Vec::new();
        };
        let base = "https://cno.to";
        let meta_url = if is_series {
            format!("{base}/api/tv/{tmdb}/episode/{season}/{episode}")
        } else {
            format!("{base}/api/movie/{tmdb}")
        };
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(SDK_UA));
        headers.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
        headers.insert(ORIGIN, HeaderValue::from_static(base));
        headers.insert(REFERER, HeaderValue::from_static("https://cno.to/"));

        let Ok(resp) = self.http.get(&meta_url).headers(headers.clone()).send().await else {
            return Vec::new();
        };
        if !resp.status().is_success() {
            return Vec::new();
        }
        let Ok(json) = resp.json::<serde_json::Value>().await else {
            return Vec::new();
        };
        let Some(sources) = json.get("sources").and_then(|v| v.as_array()) else {
            return Vec::new();
        };

        let mut out = Vec::new();
        for (idx, item) in sources.iter().take(4).enumerate() {
            if item.get("kind").and_then(|v| v.as_str()) == Some("embed")
                || item.get("sealed").and_then(|v| v.as_bool()) == Some(true)
            {
                continue;
            }
            let Some(raw_url) = item.get("url").and_then(|v| v.as_str()) else {
                continue;
            };
            let target = if raw_url.starts_with("http") {
                raw_url.to_string()
            } else if raw_url.starts_with('/') {
                format!("{base}{raw_url}")
            } else {
                format!("{base}/{raw_url}")
            };
            if target.contains("/api/s/21/") {
                continue;
            }
            let label = item
                .get("label")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Server {}", idx + 1));
            let Ok(res) = self.http.get(&target).headers(headers.clone()).send().await else {
                continue;
            };
            if !res.status().is_success() {
                continue;
            }
            let Ok(body) = res.text().await else {
                continue;
            };
            if body.contains("#EXTM3U") {
                out.push(StreamOption {
                    addon_id: "kino.vyse.cno".into(),
                    addon_name: "CNO (VyseTV Direct)".into(),
                    title: format!("CNO - {label} (HLS)"),
                    name: Some(format!("CNO {label}")),
                    url: Some(target),
                    info_hash: None,
                    file_idx: None,
                    external_url: Some("https://cno.to/".into()),
                    quality_score: 390,
                    subtitles: Vec::new(),
                });
            } else if let Ok(js) = serde_json::from_str::<serde_json::Value>(&body) {
                let u = js
                    .get("url")
                    .or_else(|| js.get("file"))
                    .or_else(|| js.get("stream"))
                    .and_then(|v| v.as_str());
                if let Some(stream_url) = u.filter(|s| s.starts_with("http")) {
                    let qy = js.get("quality").and_then(|v| v.as_str()).unwrap_or("Auto");
                    let score = score_stream_quality(qy, Some("CNO")) + 150;
                    out.push(StreamOption {
                        addon_id: "kino.vyse.cno".into(),
                        addon_name: "CNO (VyseTV Direct)".into(),
                        title: format!("CNO - {label} ({qy})"),
                        name: Some(format!("CNO {label}")),
                        url: Some(stream_url.to_string()),
                        info_hash: None,
                        file_idx: None,
                        external_url: Some("https://cno.to/".into()),
                        quality_score: score,
                        subtitles: Vec::new(),
                    });
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fetches_direct_streams_for_matrix() {
        let client = FilmSourcesClient::new();
        let streams = client.fetch_direct_streams("tt0133093", false, None, None).await;
        println!("Direct streams found: {}", streams.len());
        for s in &streams {
            println!(" - {} | {} | {:?}", s.addon_name, s.title, s.url);
        }
        assert!(!streams.is_empty(), "Expected at least one direct stream from VyseTV scrapers");
    }
}
