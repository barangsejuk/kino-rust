use crate::models::{StreamOption, SubtitleTrack};
use crate::stremio::score_stream_quality;
use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyInit};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use hmac::{Hmac, Mac};
use md5::{Digest, Md5};
use num_bigint::BigUint;
use rand::Rng;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, CONTENT_TYPE, REFERER, USER_AGENT};
use sha2::Sha256;
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const BAOLUO_BASE: &str = "https://mapi.baoluo.org/";
const ORIG_BAOLUO_N_HEX: &str = "8e801c07fc41e997d2f74ab69936a9879925e4b7416637a97f6d918b805a669a\
0f0c3dc594b98fa354aeff3b0e5cc38be98cc90b12d55649c96692aba0fd37ff\
8632b2f45b471a8c0c784aef4e7f8b9883081c51d8b8882af9267291f02dbe32\
b3db3f2818951546621a101f1cb4a86371575ad049680330e572469309d67e97";
const DIDE_UUID: &str = "A1B2C3D4-E5F6-4789-ABCD-0123456789AB";

const PENCURI_ENTRY: &str = "https://pencurimovie.baby/";
const PENCURI_FALLBACK: &str = "https://ww44.pencurimovie.baby";
const MOBILE_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1";

type Aes128EcbEnc = ecb::Encryptor<aes::Aes128>;
type Aes128EcbDec = ecb::Decryptor<aes::Aes128>;

/// Regional streaming client integrating Loklok (`baoluo.org`) and SubMalay (`pencurimovie.baby`).
#[derive(Clone)]
pub struct RegionalClient {
    http: reqwest::Client,
}

impl Default for RegionalClient {
    fn default() -> Self {
        Self::new()
    }
}

impl RegionalClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(MOBILE_UA)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }

    /// Fetches Loklok and SubMalay streams in parallel for a movie or episode.
    pub async fn fetch_streams(
        &self,
        title: &str,
        is_series: bool,
        episode: Option<u32>,
    ) -> Vec<StreamOption> {
        let clean = title.trim();
        if clean.is_empty() {
            return Vec::new();
        }
        let ep = episode.unwrap_or(1).max(1);
        let (loklok, submalay) = tokio::join!(
            self.fetch_loklok_streams(clean, is_series, ep),
            self.fetch_submalay_streams(clean, is_series, ep),
        );
        let mut out = Vec::new();
        out.extend(loklok);
        out.extend(submalay);
        out
    }

    // ───────── Loklok (Baoluo) ─────────

    async fn fetch_loklok_streams(
        &self,
        title: &str,
        is_series: bool,
        ep: u32,
    ) -> Vec<StreamOption> {
        let body = serde_json::json!({
            "lexeme": title,
            "storageAmount": 10,
            "orderDetails": "",
            "rightsTagIdentifiers": []
        });
        let Ok(res) = self.call_baoluo("media/lookup", None, Some(body)).await else {
            return Vec::new();
        };
        let Some(hits) = res.as_array() else {
            return Vec::new();
        };
        let norm_target = normalize_title(title);
        let mut best: Option<(String, u8)> = None;
        let want_cat: u8 = if is_series { 1 } else { 0 };

        for h in hits {
            let raw_id = h.get("contentId4").and_then(|v| v.as_str()).unwrap_or("");
            if raw_id.is_empty() {
                continue;
            }
            let cat = if h.get("mediaType1").and_then(|v| v.as_u64()).unwrap_or(0) == 1 {
                1
            } else {
                0
            };
            let h_title = h.get("title2").and_then(|v| v.as_str()).unwrap_or("");
            if cat == want_cat && normalize_title(h_title) == norm_target {
                best = Some((raw_id.to_string(), cat));
                break;
            }
            if best.is_none() && cat == want_cat {
                best = Some((raw_id.to_string(), cat));
            }
        }
        if best.is_none() {
            if let Some(first) = hits.first() {
                if let Some(raw_id) = first.get("contentId4").and_then(|v| v.as_str()) {
                    let cat = if first.get("mediaType1").and_then(|v| v.as_u64()).unwrap_or(0) == 1
                    {
                        1
                    } else {
                        0
                    };
                    best = Some((raw_id.to_string(), cat));
                }
            }
        }
        let Some((raw_id, cat)) = best else {
            return Vec::new();
        };

        let mut det_params = BTreeMap::new();
        det_params.insert("category".into(), cat.to_string());
        det_params.insert("movieId".into(), raw_id.clone());
        let Ok(det) = self
            .call_baoluo("media/dramaFetch", Some(&det_params), None)
            .await
        else {
            return Vec::new();
        };

        let fmt = det.get("format").and_then(|v| v.as_u64()).unwrap_or(cat as u64);
        let eps = det.get("broadcastInfo").and_then(|v| v.as_array());
        let ep_entry = eps.and_then(|arr| {
            arr.get((ep as usize).saturating_sub(1))
                .or_else(|| arr.first())
        });
        let ep_num = ep_entry
            .and_then(|e| e.get("episodeNumber").and_then(|v| v.as_u64()))
            .unwrap_or(ep as u64);

        let subs: Vec<SubtitleTrack> = ep_entry
            .and_then(|e| e.get("captions").and_then(|v| v.as_array()))
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| {
                        let url = c.get("subtitleUrl").or_else(|| c.get("url"))?.as_str()?;
                        if !url.starts_with("http") {
                            return None;
                        }
                        let lang = c
                            .get("language")
                            .or_else(|| c.get("lang"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("Subtitle")
                            .to_string();
                        Some(SubtitleTrack {
                            lang,
                            url: url.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        for (tier, label) in [
            ("GROOT_FD", "1080p"),
            ("GROOT_HD", "720p"),
            ("GROOT_SD", "480p"),
        ] {
            let mut pd_params = BTreeMap::new();
            pd_params.insert("contentIdentifier".into(), raw_id.clone());
            pd_params.insert("contentType".into(), fmt.to_string());
            pd_params.insert("resolutionLevel".into(), tier.into());
            pd_params.insert("mainVideoId".into(), ep_num.to_string());

            if let Ok(pd) = self
                .call_baoluo("media/playData", Some(&pd_params), None)
                .await
            {
                if let Some(url) = pd.get("audioSource").and_then(|v| v.as_str()) {
                    if url.starts_with("http") {
                        return vec![StreamOption {
                            addon_id: "kino.regional.loklok".into(),
                            addon_name: "Loklok (Baoluo)".into(),
                            title: format!("{title} — Loklok {label}"),
                            name: Some(format!("Loklok {label}")),
                            url: Some(url.to_string()),
                            info_hash: None,
                            file_idx: None,
                            external_url: Some("https://mapi.baoluo.org/".into()),
                            quality_score: score_stream_quality(label, None) + 80,
                            subtitles: subs,
                        }];
                    }
                }
            }
        }
        Vec::new()
    }

    async fn call_baoluo(
        &self,
        endpoint: &str,
        params: Option<&BTreeMap<String, String>>,
        body: Option<serde_json::Value>,
    ) -> std::result::Result<serde_json::Value, ()> {
        let aes_key = random_aes_key16();
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis().to_string())
            .unwrap_or_else(|_| "0".into());

        let raw_vals = if let Some(ref b) = body {
            canonical_json_values(b)
        } else if let Some(p) = params {
            p.iter()
                .filter(|(_, v)| !v.is_empty())
                .map(|(_, v)| v.as_str())
                .collect::<Vec<_>>()
                .join("")
        } else {
            String::new()
        };

        let sn_plain = pct_encode_zeto(&format!("{raw_vals}{ts}"));
        let sn_enc = aes128_ecb_encrypt_b64(&sn_plain, &aes_key).ok_or(())?;
        let sn = format!("{:x}", Md5::digest(sn_enc.as_bytes()));
        let akys = rsa_encrypt_pkcs1_mod_hex(&aes_key, ORIG_BAOLUO_N_HEX).ok_or(())?;
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(DIDE_UUID.as_bytes()).map_err(|_| ())?;
        mac.update(aes_key.as_bytes());
        let uter = mac
            .finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();

        let mut url = format!("{BAOLUO_BASE}{}", endpoint.trim_start_matches('/'));
        if let Some(p) = params {
            if !p.is_empty() {
                let qs = p
                    .iter()
                    .map(|(k, v)| format!("{}={}", urlencoding::encode(k), urlencoding::encode(v)))
                    .collect::<Vec<_>>()
                    .join("&");
                url.push('?');
                url.push_str(&qs);
            }
        }

        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("*/*"));
        headers.insert("vcen", HeaderValue::from_static("163"));
        headers.insert("ctet", HeaderValue::from_static("ios_baoluo"));
        headers.insert("dide", HeaderValue::from_static(DIDE_UUID));
        headers.insert("lag", HeaderValue::from_static("en-US"));
        headers.insert("cmc", HeaderValue::from_static("0001"));
        headers.insert("kke", HeaderValue::from_static("false"));
        headers.insert("timezone", HeaderValue::from_static("Asia/Kuala_Lumpur"));
        headers.insert("token", HeaderValue::from_static(""));
        headers.insert("sn", HeaderValue::from_str(&sn).map_err(|_| ())?);
        headers.insert("akys", HeaderValue::from_str(&akys).map_err(|_| ())?);
        headers.insert("time", HeaderValue::from_str(&ts).map_err(|_| ())?);
        headers.insert("uter", HeaderValue::from_str(&uter).map_err(|_| ())?);
        headers.insert(
            USER_AGENT,
            HeaderValue::from_static("ZETO/1.3.2 (com.baoluo.reelvo; build:163; iOS 17.5.0) Alamofire/5.8.0"),
        );

        let req = if let Some(b) = body {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            self.http.post(&url).headers(headers).json(&b)
        } else {
            self.http.get(&url).headers(headers)
        };

        let resp = req.send().await.map_err(|_| ())?;
        if !resp.status().is_success() {
            return Err(());
        }
        let wire: serde_json::Value = resp.json().await.map_err(|_| ())?;
        if wire.get("code").and_then(|v| v.as_str()) != Some("00000") {
            return Err(());
        }
        if let Some(enc) = wire.get("data").and_then(|v| v.as_str()) {
            let dec = aes128_ecb_decrypt_b64(enc, &aes_key).ok_or(())?;
            serde_json::from_str(&dec).map_err(|_| ())
        } else {
            Ok(wire.get("data").cloned().unwrap_or(wire))
        }
    }

    // ───────── SubMalay (PencuriMovie) ─────────

    async fn fetch_submalay_streams(
        &self,
        title: &str,
        is_series: bool,
        ep: u32,
    ) -> Vec<StreamOption> {
        let base = self.resolve_pencuri_base().await;
        let search_url = format!("{base}/?s={}", urlencoding::encode(title));
        let Ok(resp) = self
            .http
            .get(&search_url)
            .header(REFERER, format!("{base}/"))
            .send()
            .await
        else {
            return Vec::new();
        };
        let Ok(html) = resp.text().await else {
            return Vec::new();
        };
        let Some(page_url) = find_best_pencuri_link(&html, &base, title, is_series) else {
            return Vec::new();
        };

        let Ok(page_res) = self
            .http
            .get(&page_url)
            .header(REFERER, format!("{base}/"))
            .send()
            .await
        else {
            return Vec::new();
        };
        let Ok(mut page_html) = page_res.text().await else {
            return Vec::new();
        };
        let mut target_url = page_url.clone();

        if is_series {
            if let Some(ep_url) = find_pencuri_episode(&page_html, &base, ep) {
                if let Ok(ep_res) = self.http.get(&ep_url).header(REFERER, &page_url).send().await {
                    if let Ok(ep_html) = ep_res.text().await {
                        target_url = ep_url;
                        page_html = ep_html;
                    }
                }
            }
        }

        let embeds = collect_iframes(&page_html, &base);
        let mut out = Vec::new();
        for emb in embeds.into_iter().take(4) {
            if let Some(direct) = self.extract_embed_stream(&emb, &target_url).await {
                out.push(StreamOption {
                    addon_id: "kino.regional.submalay".into(),
                    addon_name: "SubMalay (PencuriMovie)".into(),
                    title: format!("{title} — SubMalay"),
                    name: Some("SubMalay".into()),
                    url: Some(direct),
                    info_hash: None,
                    file_idx: None,
                    external_url: Some(emb),
                    quality_score: score_stream_quality("720p", None) + 75,
                    subtitles: Vec::new(),
                });
                break;
            }
        }
        out
    }

    async fn resolve_pencuri_base(&self) -> String {
        if let Ok(r) = self.http.get(PENCURI_ENTRY).send().await {
            let final_url = r.url().as_str().to_string();
            if let Some(idx) = final_url.find("://") {
                if let Some(slash) = final_url[idx + 3..].find('/') {
                    let origin = &final_url[..idx + 3 + slash];
                    if origin.contains("pencurimovie") {
                        return origin.to_string();
                    }
                }
            }
        }
        PENCURI_FALLBACK.into()
    }

    async fn extract_embed_stream(&self, embed_url: &str, referer: &str) -> Option<String> {
        let resp = self
            .http
            .get(embed_url)
            .header(REFERER, referer)
            .send()
            .await
            .ok()?;
        let body = resp.text().await.ok()?;
        for pattern in [".m3u8", ".mp4"] {
            if let Some(url) = find_media_url(&body, pattern) {
                return Some(url);
            }
        }
        None
    }
}

fn random_aes_key16() -> String {
    const ALPHA: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut rng = rand::thread_rng();
    (0..16)
        .map(|_| ALPHA[rng.gen_range(0..ALPHA.len())] as char)
        .collect()
}

fn pct_encode_zeto(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        let c = *b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '*' | '!') {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn canonical_json_values(val: &serde_json::Value) -> String {
    let Some(obj) = val.as_object() else {
        return String::new();
    };
    let mut keys: Vec<&String> = obj.keys().collect();
    keys.sort();
    let mut out = String::new();
    for k in keys {
        match &obj[k] {
            serde_json::Value::Null => {}
            serde_json::Value::String(s) if s.is_empty() => {}
            serde_json::Value::String(s) => out.push_str(s),
            serde_json::Value::Array(a) if a.is_empty() => {}
            other => out.push_str(&other.to_string()),
        }
    }
    out
}

fn aes128_ecb_encrypt_b64(plain: &str, key: &str) -> Option<String> {
    let key_bytes = key.as_bytes();
    if key_bytes.len() != 16 {
        return None;
    }
    let enc = Aes128EcbEnc::new_from_slice(key_bytes).ok()?;
    let mut buf = vec![0u8; plain.len() + 16];
    buf[..plain.len()].copy_from_slice(plain.as_bytes());
    let out = enc.encrypt_padded_mut::<Pkcs7>(&mut buf, plain.len()).ok()?;
    Some(B64.encode(out))
}

fn aes128_ecb_decrypt_b64(b64_str: &str, key: &str) -> Option<String> {
    let key_bytes = key.as_bytes();
    if key_bytes.len() != 16 {
        return None;
    }
    let mut data = B64.decode(b64_str).ok()?;
    let dec = Aes128EcbDec::new_from_slice(key_bytes).ok()?;
    let out = dec.decrypt_padded_mut::<Pkcs7>(&mut data).ok()?;
    String::from_utf8(out.to_vec()).ok()
}

fn rsa_encrypt_pkcs1_mod_hex(plain: &str, n_hex: &str) -> Option<String> {
    let n = BigUint::parse_bytes(n_hex.as_bytes(), 16)?;
    let e = BigUint::from(65537u32);
    let k = n_hex.len() / 2;
    let m_bytes = plain.as_bytes();
    if m_bytes.len() + 11 > k {
        return None;
    }
    let ps_len = k - m_bytes.len() - 3;
    let mut padded = Vec::with_capacity(k);
    padded.push(0x00);
    padded.push(0x02);
    let mut rng = rand::thread_rng();
    for _ in 0..ps_len {
        padded.push(rng.gen_range(1..=255u8));
    }
    padded.push(0x00);
    padded.extend_from_slice(m_bytes);

    let m = BigUint::from_bytes_be(&padded);
    let c = m.modpow(&e, &n);
    Some(B64.encode(c.to_bytes_be()))
}

fn normalize_title(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn find_best_pencuri_link(html: &str, base: &str, title: &str, is_series: bool) -> Option<String> {
    let norm_target = normalize_title(title);
    let mut fallback = None;
    for chunk in html.split("class=\"ml-item").skip(1) {
        let slice = &chunk[..chunk.len().min(3500)];
        let Some(href_pos) = slice.find("href=\"") else {
            continue;
        };
        let rest = &slice[href_pos + 6..];
        let Some(end_q) = rest.find('"') else {
            continue;
        };
        let href = &rest[..end_q];
        if href.contains("/genre/") || href.contains("/tag/") || href.contains("/page/") {
            continue;
        }
        let full = if href.starts_with("http") {
            href.to_string()
        } else {
            format!("{base}{href}")
        };
        let matches_kind = if is_series {
            full.contains("/series/") || full.contains("/tv/")
        } else {
            !full.contains("/series/")
        };
        if normalize_title(slice).contains(&norm_target) && matches_kind {
            return Some(full);
        }
        if fallback.is_none() && matches_kind {
            fallback = Some(full);
        }
    }
    fallback
}

fn find_pencuri_episode(html: &str, base: &str, ep: u32) -> Option<String> {
    let mut eps = Vec::new();
    for part in html.split("href=\"").skip(1) {
        let Some(end_q) = part.find('"') else {
            continue;
        };
        let href = &part[..end_q];
        if href.contains("episode") || href.contains("-ep-") {
            let full = if href.starts_with("http") {
                href.to_string()
            } else {
                format!("{base}{href}")
            };
            if !eps.contains(&full) {
                eps.push(full);
            }
        }
    }
    eps.get((ep as usize).saturating_sub(1))
        .or_else(|| eps.first())
        .cloned()
}

fn collect_iframes(html: &str, base: &str) -> Vec<String> {
    let mut out = Vec::new();
    for chunk in html.split("<iframe").skip(1) {
        let tag = &chunk[..chunk.len().min(600)];
        for attr in ["data-src=\"", "src=\"", "data-src='", "src='"] {
            if let Some(pos) = tag.find(attr) {
                let q = attr.chars().last().unwrap_or('"');
                let rest = &tag[pos + attr.len()..];
                if let Some(end) = rest.find(q) {
                    let raw = rest[..end].trim();
                    if raw.is_empty()
                        || raw.contains("youtube.com")
                        || raw.contains("youtu.be")
                        || raw.contains("googletagmanager")
                    {
                        continue;
                    }
                    let abs = if raw.starts_with("//") {
                        format!("https:{raw}")
                    } else if raw.starts_with("http") {
                        raw.to_string()
                    } else {
                        format!("{base}{raw}")
                    };
                    if !out.contains(&abs) {
                        out.push(abs);
                    }
                }
            }
        }
    }
    out
}

fn find_media_url(body: &str, ext: &str) -> Option<String> {
    let idx = body.find(ext)?;
    let prefix = &body[..idx];
    let start = prefix.rfind("http")?;
    let suffix = &body[idx + ext.len()..];
    let end_rel = suffix
        .find(|c: char| matches!(c, '"' | '\'' | '\\' | '<' | '>' | ' ' | '\n' | '\r'))
        .unwrap_or(suffix.len().min(200));
    let candidate = format!("{}{}", &body[start..idx + ext.len()], &suffix[..end_rel]);
    if candidate.starts_with("http") {
        Some(candidate)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zeto_pct_encoding_matches_spec() {
        assert_eq!(pct_encode_zeto("hello world:123"), "hello%20world%3A123");
    }

    #[test]
    fn aes128_ecb_round_trip() {
        let key = "1234567890123456";
        let enc = aes128_ecb_encrypt_b64("kino-loklok-test", key).expect("encrypt");
        let dec = aes128_ecb_decrypt_b64(&enc, key).expect("decrypt");
        assert_eq!(dec, "kino-loklok-test");
    }

    #[test]
    fn rsa_pkcs1_produces_base64() {
        let b64 = rsa_encrypt_pkcs1_mod_hex("1234567890123456", ORIG_BAOLUO_N_HEX).expect("rsa");
        assert!(!b64.is_empty());
    }
}
