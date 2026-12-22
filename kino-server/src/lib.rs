use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use kino_core::{
    debrid::DebridResolved, reader, AnimeClient, DebridClient, FilmSourcesClient, InstalledAddon,
    KinoError, KinoStore, KnabenClient, MangaDexClient, MediaDetails, MediaItem, MediaKind,
    ProgressEntry, ReaderSeries, RegionalClient, StreamOption, StremioClient,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;

#[derive(Clone)]
struct AppState {
    store: Arc<KinoStore>,
    stremio: StremioClient,
    knaben: KnabenClient,
    mangadex: MangaDexClient,
    film_sources: FilmSourcesClient,
    debrid: DebridClient,
    anime: AnimeClient,
    regional: RegionalClient,
    proxy_http: reqwest::Client,
    reader_cache: Arc<RwLock<Vec<ReaderSeries>>>,
}

#[derive(Serialize)]
struct ApiErrorBody {
    error: String,
}

struct ApiError(KinoError);

impl From<KinoError> for ApiError {
    fn from(err: KinoError) -> Self {
        Self(err)
    }
}

impl From<reqwest::Error> for ApiError {
    fn from(err: reqwest::Error) -> Self {
        Self(KinoError::InvalidInput(err.to_string()))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            KinoError::NotFound(_) => StatusCode::NOT_FOUND,
            KinoError::InvalidInput(_) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(ApiErrorBody { error: self.0.to_string() })).into_response()
    }
}

#[derive(Serialize)]
struct DiscoverPayload {
    movies: Vec<MediaItem>,
    series: Vec<MediaItem>,
    manga: Vec<ReaderSeries>,
    comics: Vec<ReaderSeries>,
    progress: Vec<ProgressEntry>,
    offline_fallback: bool,
}

#[derive(Deserialize)]
struct InstallAddonReq {
    url: String,
}

#[derive(Deserialize)]
struct ToggleAddonReq {
    enabled: bool,
}

#[derive(Deserialize)]
struct CatalogQuery {
    search: Option<String>,
    addon_id: Option<String>,
}

#[derive(Deserialize)]
struct ScanReq {
    dir: Option<String>,
}

const EMBED_INDEX_HTML: &str = include_str!("../../web/index.html");
const EMBED_STYLES_CSS: &str = include_str!("../../web/styles.css");
const EMBED_APP_JS: &str = include_str!("../../web/app.js");

async fn serve_index() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        EMBED_INDEX_HTML,
    )
}

async fn serve_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        EMBED_STYLES_CSS,
    )
}

async fn serve_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        EMBED_APP_JS,
    )
}

pub fn spawn_server_blocking(base_dir: PathBuf, port: u16) -> Result<u16, String> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("kino-server".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(Err(format!("Tokio runtime error: {e}")));
                    return;
                }
            };
            rt.block_on(async move {
                match bind_and_serve(base_dir, port).await {
                    Ok((bound_port, handle)) => {
                        let _ = tx.send(Ok(bound_port));
                        let _ = handle.await;
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                    }
                }
            });
        })
        .map_err(|e| format!("Failed to spawn kino-server thread: {e}"))?;

    rx.recv()
        .map_err(|e| format!("Failed to receive server status: {e}"))?
}

pub async fn run_cli() {
    tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "kino_server=info".into()))
        .init();

    let base_dir = resolve_base_dir();
    let port: u16 = std::env::var("KINO_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3030);

    let (bound_port, handle) = bind_and_serve(base_dir, port)
        .await
        .expect("Failed to start Kino server");
    tracing::info!("Kino server listening on http://127.0.0.1:{bound_port}");
    handle.await.expect("Server task failed");
}

pub async fn bind_and_serve(
    base_dir: PathBuf,
    port: u16,
) -> Result<(u16, tokio::task::JoinHandle<()>), String> {
    let data_dir = base_dir.join("data");
    let lib_dir = base_dir.join("library");
    let web_dir = base_dir.join("web");

    seed_demo_library(&lib_dir);

    let store = Arc::new(
        KinoStore::load_or_init(&data_dir, &lib_dir)
            .await
            .map_err(|e| format!("Failed to initialize KinoStore: {e}"))?,
    );

    if store.snapshot().await.addons.is_empty() {
        let _ = store
            .upsert_addon(StremioClient::default_cinemeta_addon())
            .await;
    }

    let cfg = store.snapshot().await;
    let initial_reader = reader::scan_library(&cfg.library_dirs);

    let state = AppState {
        store,
        stremio: StremioClient::new(),
        knaben: KnabenClient::new(),
        mangadex: MangaDexClient::new(),
        film_sources: FilmSourcesClient::new(),
        debrid: DebridClient::new(),
        anime: AnimeClient::new(),
        regional: RegionalClient::new(),
        proxy_http: reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new()),
        reader_cache: Arc::new(RwLock::new(initial_reader)),
    };

    let api = Router::new()
        .route("/health", get(health))
        .route("/discover", get(discover))
        .route("/addons", get(list_addons))
        .route("/addons/install", post(install_addon))
        .route("/addons/{id}/toggle", post(toggle_addon))
        .route("/addons/{id}", delete(remove_addon))
        .route("/catalog/{kind}/{catalog_id}", get(get_catalog))
        .route("/meta/{kind}/{id}", get(get_meta))
        .route("/streams/{kind}/{id}", get(get_streams))
        .route("/reader/library", get(get_reader_library))
        .route("/reader/scan", post(scan_reader_library))
        .route("/reader/page/{series_id}/{chapter_id}/{page}", get(get_reader_page))
        .route("/mangadex/list", get(mangadex_list))
        .route("/mangadex/search", get(mangadex_search))
        .route("/mangadex/series/{id}", get(mangadex_series))
        .route("/mangadex/pages/{chapter_id}", get(mangadex_pages))
        .route("/anime/list", get(anime_list))
        .route("/anime/search", get(anime_search))
        .route("/anime/details/{id}", get(anime_details))
        .route("/anime/streams/{id}/{ep}", get(anime_streams))
        .route("/proxy", get(proxy_stream))
        .route("/debrid", get(get_debrid_status).post(save_debrid_keys))
        .route("/debrid/resolve", post(resolve_debrid_magnet))
        .route("/progress", get(get_progress).post(save_progress));

    let mut app = Router::new()
        .nest("/api", api)
        .route("/", get(serve_index))
        .route("/index.html", get(serve_index))
        .route("/styles.css", get(serve_css))
        .route("/app.js", get(serve_js));

    if web_dir.exists() {
        app = app.fallback_service(ServeDir::new(&web_dir).append_index_html_on_directories(true));
    }

    let app = app.layer(CorsLayer::permissive()).with_state(state);

    let addr = format!("127.0.0.1:{port}");
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("Failed to bind {addr}: {e}"))?;
    let bound_port = listener
        .local_addr()
        .map_err(|e| format!("Failed to read local addr: {e}"))?
        .port();

    let handle = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!("Kino server error: {e}");
        }
    });

    Ok((bound_port, handle))
}

fn resolve_base_dir() -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("web").exists() {
        cwd
    } else if cwd.join("kino").join("web").exists() {
        cwd.join("kino")
    } else {
        cwd
    }
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok", "app": "Kino", "version": "0.1.0" }))
}

async fn discover(State(state): State<AppState>) -> Result<Json<DiscoverPayload>, ApiError> {
    let cfg = state.store.snapshot().await;
    let enabled_addons: Vec<InstalledAddon> = cfg.addons.into_iter().filter(|a| a.enabled).collect();

    let mut movies = Vec::new();
    let mut series = Vec::new();
    let mut offline_fallback = false;

    for addon in &enabled_addons {
        if movies.is_empty() {
            if let Some(cat) = addon.manifest.catalogs.iter().find(|c| c.kind == "movie") {
                if let Ok(items) = state.stremio.fetch_catalog(addon, "movie", &cat.id, None).await {
                    movies.extend(items.into_iter().take(18));
                }
            }
        }
        if series.is_empty() {
            if let Some(cat) = addon.manifest.catalogs.iter().find(|c| c.kind == "series") {
                if let Ok(items) = state.stremio.fetch_catalog(addon, "series", &cat.id, None).await {
                    series.extend(items.into_iter().take(18));
                }
            }
        }
    }

    if movies.is_empty() && series.is_empty() {
        offline_fallback = true;
        movies = fallback_movies();
        series = fallback_series();
    }

    let reader_items = state.reader_cache.read().await.clone();
    let manga: Vec<ReaderSeries> = reader_items
        .iter()
        .filter(|s| s.kind == MediaKind::Manga)
        .cloned()
        .collect();
    let comics: Vec<ReaderSeries> = reader_items
        .iter()
        .filter(|s| s.kind == MediaKind::Comic)
        .cloned()
        .collect();

    Ok(Json(DiscoverPayload {
        movies,
        series,
        manga,
        comics,
        progress: cfg.progress,
        offline_fallback,
    }))
}

async fn list_addons(State(state): State<AppState>) -> Json<Vec<InstalledAddon>> {
    Json(state.store.snapshot().await.addons)
}

async fn install_addon(
    State(state): State<AppState>,
    Json(req): Json<InstallAddonReq>,
) -> Result<Json<InstalledAddon>, ApiError> {
    let addon = state.stremio.fetch_manifest(&req.url).await?;
    state.store.upsert_addon(addon.clone()).await?;
    Ok(Json(addon))
}

async fn toggle_addon(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ToggleAddonReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let ok = state.store.toggle_addon(&id, req.enabled).await?;
    if !ok {
        return Err(KinoError::NotFound(format!("Addon {id} not found")).into());
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn remove_addon(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let ok = state.store.remove_addon(&id).await?;
    if !ok {
        return Err(KinoError::NotFound(format!("Addon {id} not found")).into());
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn get_catalog(
    State(state): State<AppState>,
    AxumPath((kind, catalog_id)): AxumPath<(String, String)>,
    Query(query): Query<CatalogQuery>,
) -> Result<Json<Vec<MediaItem>>, ApiError> {
    let cfg = state.store.snapshot().await;
    let addons: Vec<InstalledAddon> = cfg
        .addons
        .into_iter()
        .filter(|a| a.enabled)
        .filter(|a| query.addon_id.as_ref().map(|id| id == &a.manifest.id).unwrap_or(true))
        .collect();

    for addon in &addons {
        if let Ok(items) = state
            .stremio
            .fetch_catalog(addon, &kind, &catalog_id, query.search.as_deref())
            .await
        {
            if !items.is_empty() {
                return Ok(Json(items));
            }
        }
    }

    // Fallback search across local demo items if offline
    let mut pool = if kind == "series" {
        fallback_series()
    } else {
        fallback_movies()
    };
    if let Some(q) = query.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let ql = q.to_lowercase();
        pool.retain(|m| m.title.to_lowercase().contains(&ql));
    }
    Ok(Json(pool))
}

async fn get_meta(
    State(state): State<AppState>,
    AxumPath((kind, id)): AxumPath<(String, String)>,
) -> Result<Json<MediaDetails>, ApiError> {
    let cfg = state.store.snapshot().await;
    for addon in cfg.addons.into_iter().filter(|a| a.enabled) {
        if let Ok(Some(details)) = state.stremio.fetch_meta(&addon, &kind, &id).await {
            return Ok(Json(details));
        }
    }

    // Fallback for offline demo IDs
    let pool = [fallback_movies(), fallback_series()].concat();
    if let Some(item) = pool.into_iter().find(|m| m.id == id) {
        let videos = if item.kind == MediaKind::Series {
            vec![
                kino_core::Episode {
                    id: format!("{id}:1:1"),
                    title: "Pilot".into(),
                    season: 1,
                    episode: 1,
                    overview: Some("Opening chapter in the Kino showcase.".into()),
                    thumbnail: item.background.clone(),
                    released: None,
                },
                kino_core::Episode {
                    id: format!("{id}:1:2"),
                    title: "Second Act".into(),
                    season: 1,
                    episode: 2,
                    overview: Some("The story deepens.".into()),
                    thumbnail: item.background.clone(),
                    released: None,
                },
            ]
        } else {
            Vec::new()
        };
        return Ok(Json(MediaDetails {
            item,
            cast: vec!["Kino Cast".into()],
            director: vec!["Kino Studio".into()],
            runtime: Some("118 min".into()),
            videos,
        }));
    }

    Err(KinoError::NotFound(format!("Metadata not found for {kind}/{id}")).into())
}

#[derive(Deserialize)]
struct StreamQuery {
    title: Option<String>,
    year: Option<String>,
    season: Option<u32>,
    episode: Option<u32>,
}

#[derive(Deserialize)]
struct MangaDexQuery {
    mode: Option<String>,
    q: Option<String>,
    page: Option<usize>,
}

#[derive(Deserialize)]
struct ProxyQuery {
    url: String,
    referer: Option<String>,
}

async fn get_streams(
    State(state): State<AppState>,
    AxumPath((kind, id)): AxumPath<(String, String)>,
    Query(query): Query<StreamQuery>,
) -> Result<Json<Vec<StreamOption>>, ApiError> {
    let cfg = state.store.snapshot().await;
    let is_series = kind == "series";

    let direct_fut = state
        .film_sources
        .fetch_direct_streams(&id, is_series, query.season, query.episode);

    let addons_fut = async {
        let mut out = Vec::new();
        for addon in cfg.addons.into_iter().filter(|a| a.enabled) {
            if let Ok(streams) = state.stremio.fetch_streams(&addon, &kind, &id).await {
                out.extend(streams);
            }
        }
        out
    };

    let knaben_fut = async {
        if let Some(title) = query.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            state
                .knaben
                .search_streams(title, is_series, query.year.as_deref(), query.season, query.episode)
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    };

    let regional_fut = async {
        if let Some(title) = query.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            state
                .regional
                .fetch_streams(title, is_series, query.episode)
                .await
        } else {
            Vec::new()
        }
    };

    let (direct, addons, knaben, regional) =
        tokio::join!(direct_fut, addons_fut, knaben_fut, regional_fut);
    let mut all_streams = Vec::new();
    all_streams.extend(direct);
    all_streams.extend(regional);
    all_streams.extend(addons);
    all_streams.extend(knaben);
    // Keep zero-setup direct/HTTP streams at the top by default, then torrents by quality.
    all_streams.sort_by(|a, b| {
        b.url
            .is_some()
            .cmp(&a.url.is_some())
            .then_with(|| b.quality_score.cmp(&a.quality_score))
    });
    Ok(Json(all_streams))
}

async fn proxy_stream(
    State(state): State<AppState>,
    Query(q): Query<ProxyQuery>,
    req_headers: HeaderMap,
) -> Result<Response, ApiError> {
    if !q.url.starts_with("http://") && !q.url.starts_with("https://") {
        return Err(KinoError::InvalidInput("Invalid proxy URL".into()).into());
    }
    let mut builder = state.proxy_http.get(&q.url);
    if let Some(ref ref_url) = q.referer {
        if !ref_url.is_empty() {
            builder = builder.header(header::REFERER, ref_url);
        }
    }
    if let Some(range) = req_headers.get(header::RANGE) {
        builder = builder.header(header::RANGE, range);
    }

    let upstream = builder.send().await?;
    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
    let content_type = upstream
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();

    if content_type.contains("mpegurl") || q.url.contains(".m3u8") {
        let text = upstream.text().await?;
        let base_url = q.url.rsplit_once('/').map(|(b, _)| b).unwrap_or(&q.url);
        let ref_q = q
            .referer
            .as_deref()
            .map(|r| format!("&referer={}", urlencoding::encode(r)))
            .unwrap_or_default();
        let rewritten: String = text
            .lines()
            .map(|line| {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    line.to_string()
                } else {
                    let abs = if trimmed.starts_with("http") {
                        trimmed.to_string()
                    } else if trimmed.starts_with('/') {
                        let origin = q.url.split('/').take(3).collect::<Vec<_>>().join("/");
                        format!("{origin}{trimmed}")
                    } else {
                        format!("{base_url}/{trimmed}")
                    };
                    format!("/api/proxy?url={}{ref_q}", urlencoding::encode(&abs))
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Ok((
            status,
            [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl".to_string())],
            rewritten,
        )
            .into_response());
    }

    let mut resp_builder = Response::builder().status(status);
    for h_name in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
    ] {
        if let Some(val) = upstream.headers().get(&h_name) {
            resp_builder = resp_builder.header(h_name, val);
        }
    }
    let body = Body::from_stream(upstream.bytes_stream());
    Ok(resp_builder.body(body).unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response()))
}

async fn mangadex_list(
    State(state): State<AppState>,
    Query(q): Query<MangaDexQuery>,
) -> Result<Json<Vec<ReaderSeries>>, ApiError> {
    let mode = q.mode.as_deref().unwrap_or("popular");
    let page = q.page.unwrap_or(1).max(1);
    Ok(Json(state.mangadex.list(mode, page).await?))
}

async fn mangadex_search(
    State(state): State<AppState>,
    Query(q): Query<MangaDexQuery>,
) -> Result<Json<Vec<ReaderSeries>>, ApiError> {
    let query = q.q.as_deref().unwrap_or("");
    let page = q.page.unwrap_or(1).max(1);
    if query.trim().is_empty() {
        return Ok(Json(Vec::new()));
    }
    Ok(Json(state.mangadex.search(query, page).await?))
}

async fn mangadex_series(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<ReaderSeries>, ApiError> {
    let clean = id.strip_prefix("md:").unwrap_or(&id);
    Ok(Json(state.mangadex.series_with_chapters(clean).await?))
}

async fn mangadex_pages(
    State(state): State<AppState>,
    AxumPath(chapter_id): AxumPath<String>,
) -> Result<Json<Vec<String>>, ApiError> {
    Ok(Json(state.mangadex.chapter_pages(&chapter_id).await?))
}

async fn get_reader_library(State(state): State<AppState>) -> Json<Vec<ReaderSeries>> {
    Json(state.reader_cache.read().await.clone())
}

async fn scan_reader_library(
    State(state): State<AppState>,
    req: Option<Json<ScanReq>>,
) -> Result<Json<Vec<ReaderSeries>>, ApiError> {
    if let Some(Json(body)) = req {
        if let Some(dir) = body.dir.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()) {
            state.store.add_library_dir(dir).await?;
        }
    }
    let cfg = state.store.snapshot().await;
    let scanned = reader::scan_library(&cfg.library_dirs);
    *state.reader_cache.write().await = scanned.clone();
    Ok(Json(scanned))
}

async fn get_reader_page(
    State(state): State<AppState>,
    AxumPath((series_id, chapter_id, page)): AxumPath<(String, String, usize)>,
) -> Result<Response, ApiError> {
    let cache = state.reader_cache.read().await;
    let series = cache
        .iter()
        .find(|s| s.id == series_id)
        .ok_or_else(|| KinoError::NotFound(format!("Series {series_id} not found")))?;
    let chapter = series
        .chapters
        .iter()
        .find(|c| c.id == chapter_id)
        .ok_or_else(|| KinoError::NotFound(format!("Chapter {chapter_id} not found")))?
        .clone();
    drop(cache);

    let (bytes, mime) = reader::read_chapter_page(&chapter, page)?;
    Ok(([(header::CONTENT_TYPE, mime)], bytes).into_response())
}

#[derive(Deserialize)]
struct DebridSaveReq {
    real_debrid: Option<String>,
    torbox: Option<String>,
}

#[derive(Deserialize)]
struct DebridResolveReq {
    info_hash: Option<String>,
    magnet: Option<String>,
}

#[derive(Deserialize)]
struct AnimeListQuery {
    mode: Option<String>,
    q: Option<String>,
    page: Option<usize>,
}

async fn anime_list(
    State(state): State<AppState>,
    Query(q): Query<AnimeListQuery>,
) -> Result<Json<Vec<MediaItem>>, ApiError> {
    let mode = q.mode.as_deref().unwrap_or("popular");
    let page = q.page.unwrap_or(1).max(1);
    Ok(Json(state.anime.list(mode, page).await?))
}

async fn anime_search(
    State(state): State<AppState>,
    Query(q): Query<AnimeListQuery>,
) -> Result<Json<Vec<MediaItem>>, ApiError> {
    let query = q.q.as_deref().unwrap_or("");
    let page = q.page.unwrap_or(1).max(1);
    if query.trim().is_empty() {
        return Ok(Json(Vec::new()));
    }
    Ok(Json(state.anime.search(query, page).await?))
}

async fn anime_details(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<MediaDetails>, ApiError> {
    let num_id: u64 = id
        .strip_prefix("al:")
        .unwrap_or(&id)
        .parse()
        .map_err(|_| KinoError::InvalidInput("Invalid AniList ID".into()))?;
    let details = state
        .anime
        .details(num_id)
        .await?
        .ok_or_else(|| KinoError::NotFound("Anime not found".into()))?;
    Ok(Json(details))
}

async fn anime_streams(
    State(state): State<AppState>,
    AxumPath((id, ep)): AxumPath<(String, u32)>,
) -> Result<Json<Vec<StreamOption>>, ApiError> {
    let num_id: u64 = id
        .strip_prefix("al:")
        .unwrap_or(&id)
        .parse()
        .map_err(|_| KinoError::InvalidInput("Invalid AniList ID".into()))?;
    Ok(Json(state.anime.fetch_streams(num_id, ep).await))
}

async fn get_debrid_status(State(state): State<AppState>) -> Json<serde_json::Value> {
    let cfg = state.store.snapshot().await;
    Json(serde_json::json!({
        "real_debrid": cfg.debrid.real_debrid.as_deref().map(|s| !s.is_empty()).unwrap_or(false),
        "torbox": cfg.debrid.torbox.as_deref().map(|s| !s.is_empty()).unwrap_or(false),
    }))
}

async fn save_debrid_keys(
    State(state): State<AppState>,
    Json(req): Json<DebridSaveReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut keys = state.store.snapshot().await.debrid;
    let mut rd_user = None;
    let mut tb_user = None;

    if let Some(rd) = req.real_debrid.map(|s| s.trim().to_string()) {
        if rd.is_empty() {
            keys.real_debrid = None;
        } else {
            rd_user = Some(state.debrid.verify_real_debrid(&rd).await?);
            keys.real_debrid = Some(rd);
        }
    }
    if let Some(tb) = req.torbox.map(|s| s.trim().to_string()) {
        if tb.is_empty() {
            keys.torbox = None;
        } else {
            tb_user = Some(state.debrid.verify_torbox(&tb).await?);
            keys.torbox = Some(tb);
        }
    }

    state.store.set_debrid_keys(keys).await?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "real_debrid_user": rd_user,
        "torbox_user": tb_user,
    })))
}

async fn resolve_debrid_magnet(
    State(state): State<AppState>,
    Json(req): Json<DebridResolveReq>,
) -> Result<Json<DebridResolved>, ApiError> {
    let magnet = if let Some(m) = req.magnet.filter(|s| !s.trim().is_empty()) {
        m
    } else if let Some(hash) = req.info_hash.filter(|s| !s.trim().is_empty()) {
        format!("magnet:?xt=urn:btih:{hash}")
    } else {
        return Err(KinoError::InvalidInput("Provide magnet or info_hash".into()).into());
    };

    let cfg = state.store.snapshot().await;
    if let Some(rd) = cfg.debrid.real_debrid.as_deref().filter(|s| !s.is_empty()) {
        return Ok(Json(state.debrid.resolve_real_debrid(rd, &magnet).await?));
    }
    if let Some(tb) = cfg.debrid.torbox.as_deref().filter(|s| !s.is_empty()) {
        return Ok(Json(state.debrid.resolve_torbox(tb, &magnet).await?));
    }
    Err(KinoError::InvalidInput("No Debrid API key configured in Addons & Debrid settings".into()).into())
}

async fn get_progress(State(state): State<AppState>) -> Json<Vec<ProgressEntry>> {
    Json(state.store.snapshot().await.progress)
}

async fn save_progress(
    State(state): State<AppState>,
    Json(entry): Json<ProgressEntry>,
) -> Result<Json<serde_json::Value>, ApiError> {
    state.store.upsert_progress(entry).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

fn seed_demo_library(lib_dir: &Path) {
    let manga_dir = lib_dir.join("manga").join("Kino Zero").join("Chapter 01");
    let comic_dir = lib_dir.join("comics").join("Crimson Reel").join("Issue 01");

    if !manga_dir.exists() && std::fs::create_dir_all(&manga_dir).is_ok() {
        for i in 1..=4 {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="1200" viewBox="0 0 800 1200">
  <rect width="800" height="1200" fill="#111114"/>
  <rect x="44" y="44" width="712" height="520" rx="8" fill="#1b1b22" stroke="#e8e6e1" stroke-width="4"/>
  <rect x="44" y="592" width="340" height="564" rx="8" fill="#18181f" stroke="#e8e6e1" stroke-width="4"/>
  <rect x="416" y="592" width="340" height="564" rx="8" fill="#22191c" stroke="#e11d48" stroke-width="4"/>
  <text x="400" y="310" text-anchor="middle" fill="#e8e6e1" font-family="sans-serif" font-size="42" font-weight="700">KINO ZERO — CH. 01</text>
  <text x="400" y="365" text-anchor="middle" fill="#a1a1aa" font-family="sans-serif" font-size="24">Manga Reader Sample • Page {i} of 4</text>
  <text x="586" y="880" text-anchor="middle" fill="#fb7185" font-family="sans-serif" font-size="28" font-weight="700">RTL / Webtoon</text>
</svg>"##
            );
            let _ = std::fs::write(manga_dir.join(format!("page_{i:02}.svg")), svg);
        }
    }

    if !comic_dir.exists() && std::fs::create_dir_all(&comic_dir).is_ok() {
        for i in 1..=4 {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="840" height="1200" viewBox="0 0 840 1200">
  <rect width="840" height="1200" fill="#f5f1e8"/>
  <rect x="40" y="40" width="760" height="360" fill="#18181b" stroke="#18181b" stroke-width="5"/>
  <rect x="40" y="428" width="760" height="732" fill="#e11d48" stroke="#18181b" stroke-width="5"/>
  <text x="420" y="210" text-anchor="middle" fill="#f5f1e8" font-family="sans-serif" font-size="44" font-weight="800">CRIMSON REEL #1</text>
  <text x="420" y="265" text-anchor="middle" fill="#fda4af" font-family="sans-serif" font-size="22">Comic Reader Sample • Page {i} of 4</text>
  <text x="420" y="800" text-anchor="middle" fill="#fff1f2" font-family="sans-serif" font-size="34" font-weight="700">LTR Panel Layout</text>
</svg>"##
            );
            let _ = std::fs::write(comic_dir.join(format!("page_{i:02}.svg")), svg);
        }
    }
}

fn fallback_movies() -> Vec<MediaItem> {
    vec![
        MediaItem {
            id: "tt0133093".into(),
            kind: MediaKind::Movie,
            title: "The Matrix".into(),
            year: Some("1999".into()),
            poster: None,
            background: None,
            description: Some("A computer hacker learns from mysterious rebels about the true nature of his reality.".into()),
            genres: vec!["Sci-Fi".into(), "Action".into()],
            rating: Some("8.7".into()),
            source: "Kino Offline Showcase".into(),
        },
        MediaItem {
            id: "tt0816692".into(),
            kind: MediaKind::Movie,
            title: "Interstellar".into(),
            year: Some("2014".into()),
            poster: None,
            background: None,
            description: Some("A team of explorers travel through a wormhole in space in an attempt to ensure humanity's survival.".into()),
            genres: vec!["Sci-Fi".into(), "Drama".into()],
            rating: Some("8.7".into()),
            source: "Kino Offline Showcase".into(),
        },
    ]
}

fn fallback_series() -> Vec<MediaItem> {
    vec![
        MediaItem {
            id: "tt0903747".into(),
            kind: MediaKind::Series,
            title: "Breaking Bad".into(),
            year: Some("2008-2013".into()),
            poster: None,
            background: None,
            description: Some("A chemistry teacher diagnosed with inoperable lung cancer turns to manufacturing and selling methamphetamine.".into()),
            genres: vec!["Crime".into(), "Drama".into()],
            rating: Some("9.5".into()),
            source: "Kino Offline Showcase".into(),
        },
        MediaItem {
            id: "tt2560140".into(),
            kind: MediaKind::Series,
            title: "Attack on Titan".into(),
            year: Some("2013-2023".into()),
            poster: None,
            background: None,
            description: Some("After his hometown is destroyed, young Eren Jaeger vows to cleanse the earth of the giant humanoid Titans.".into()),
            genres: vec!["Animation".into(), "Action".into()],
            rating: Some("9.1".into()),
            source: "Kino Offline Showcase".into(),
        },
    ]
}
