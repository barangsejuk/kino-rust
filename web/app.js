const state = {
  view: "discover",
  discover: null,
  addons: [],
  mangadex: [],
  mangadexMode: "popular",
  anime: [],
  animeMode: "popular",
  activeMedia: null,
  reader: {
    series: null,
    chapterIndex: 0,
    pageIndex: 0,
    mode: "vertical",
    remotePages: null,
  },
};

const viewContainer = document.getElementById("view-container");
const heroSection = document.getElementById("hero-section");
const heroBackdrop = document.getElementById("hero-backdrop");
const heroBadge = document.getElementById("hero-badge");
const heroTitle = document.getElementById("hero-title");
const heroDesc = document.getElementById("hero-desc");
const heroOpenBtn = document.getElementById("hero-open-btn");

const detailModal = document.getElementById("detail-modal");
const detailBody = document.getElementById("detail-body");
const detailClose = document.getElementById("detail-close");

const readerOverlay = document.getElementById("reader-overlay");
const readerTitle = document.getElementById("reader-title");
const readerStage = document.getElementById("reader-stage");
const readerChapterSelect = document.getElementById("reader-chapter-select");
const readerModeSelect = document.getElementById("reader-mode-select");
const readerCounter = document.getElementById("reader-counter");

async function api(path, opts = {}) {
  const res = await fetch(`/api${path}`, {
    headers: { "Content-Type": "application/json" },
    ...opts,
  });
  if (!res.ok) {
    const err = await res.json().catch(() => ({ error: res.statusText }));
    throw new Error(err.error || res.statusText);
  }
  const ct = res.headers.get("content-type") || "";
  return ct.includes("application/json") ? res.json() : res.text();
}

function escapeHtml(str) {
  return String(str ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function setActiveNav(nav) {
  state.view = nav;
  document.querySelectorAll(".nav-btn").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.nav === nav);
  });
}

async function loadDiscover() {
  state.discover = await api("/discover");
  renderCurrentView();
}

function renderPosterGrid(items, kindOverride = null) {
  if (!items || items.length === 0) {
    return `<p style="color: var(--text-muted)">Nothing here yet.</p>`;
  }
  return `<div class="poster-grid">${items
    .map((item) => {
      const poster = item.poster || item.cover_url;
      const sub = item.year || (item.chapters ? `${item.chapters.length} ch.` : item.kind);
      const kind = kindOverride || item.kind;
      const isReader = kind === "manga" || kind === "comic";
      return `
        <button class="poster-card" data-open-kind="${escapeHtml(kind)}" data-open-id="${escapeHtml(item.id)}" data-is-reader="${isReader}">
          <div class="poster-thumb">
            ${
              poster
                ? `<img src="${escapeHtml(poster)}" alt="${escapeHtml(item.title)}" loading="lazy" />`
                : `<div class="poster-placeholder">${escapeHtml(item.title)}</div>`
            }
          </div>
          <div class="poster-meta">
            <div class="poster-name">${escapeHtml(item.title)}</div>
            <div class="poster-sub">${escapeHtml(sub)}</div>
          </div>
        </button>`;
    })
    .join("")}</div>`;
}

function renderHero(featured) {
  if (!featured) {
    heroSection.hidden = true;
    return;
  }
  heroSection.hidden = false;
  heroBadge.textContent = `${featured.kind.toUpperCase()} • ${featured.source || "Kino"}`;
  heroTitle.textContent = featured.title;
  heroDesc.textContent = featured.description || "Stream via Stremio addons or read locally in Kino.";
  heroBackdrop.style.backgroundImage = featured.background || featured.poster
    ? `url("${featured.background || featured.poster}")`
    : "none";
  heroOpenBtn.onclick = () => openMediaDetail(featured.kind, featured.id);
}

function renderCurrentView() {
  const d = state.discover;
  if (!d) return;

  if (state.view === "discover") {
    const featured = d.movies[0] || d.series[0];
    renderHero(featured);
    viewContainer.innerHTML = `
      ${
        d.progress && d.progress.length
          ? `<section class="section-block">
              <div class="section-header"><h2 class="section-title">Continue</h2></div>
              ${renderPosterGrid(
                d.progress.map((p) => ({
                  id: p.media_id,
                  kind: p.kind,
                  title: p.title,
                  poster: p.poster,
                  year: `Page/Pos ${p.position + 1}`,
                }))
              )}
            </section>`
          : ""
      }
      <section class="section-block">
        <div class="section-header">
          <h2 class="section-title">Movies</h2>
          <button class="btn btn-ghost" data-nav-jump="movies">View all</button>
        </div>
        ${renderPosterGrid(d.movies.slice(0, 12))}
      </section>
      <section class="section-block">
        <div class="section-header">
          <h2 class="section-title">Series</h2>
          <button class="btn btn-ghost" data-nav-jump="series">View all</button>
        </div>
        ${renderPosterGrid(d.series.slice(0, 12))}
      </section>
      <section class="section-block">
        <div class="section-header">
          <h2 class="section-title">Manga</h2>
          <button class="btn btn-ghost" data-nav-jump="manga">Open library</button>
        </div>
        ${renderPosterGrid(d.manga, "manga")}
      </section>
      <section class="section-block">
        <div class="section-header">
          <h2 class="section-title">Comics</h2>
          <button class="btn btn-ghost" data-nav-jump="comics">Open library</button>
        </div>
        ${renderPosterGrid(d.comics, "comic")}
      </section>
    `;
  } else if (state.view === "movies") {
    heroSection.hidden = true;
    viewContainer.innerHTML = `
      <section class="section-block">
        <div class="section-header"><h2 class="section-title">Movies</h2></div>
        ${renderPosterGrid(d.movies, "movie")}
      </section>`;
  } else if (state.view === "series") {
    heroSection.hidden = true;
    viewContainer.innerHTML = `
      <section class="section-block">
        <div class="section-header"><h2 class="section-title">Series</h2></div>
        ${renderPosterGrid(d.series, "series")}
      </section>`;
  } else if (state.view === "anime") {
    heroSection.hidden = true;
    viewContainer.innerHTML = `
      <section class="section-block">
        <div class="section-header">
          <h2 class="section-title">Anime (AniList + Aniflix / ReCloud)</h2>
          <div style="display:flex;gap:8px;flex-wrap:wrap">
            <button class="btn btn-ghost" data-anime-mode="popular">Popular</button>
            <button class="btn btn-ghost" data-anime-mode="trending">Trending</button>
            <button class="btn btn-ghost" data-anime-mode="airing">Airing</button>
          </div>
        </div>
        <div id="anime-slot">${renderPosterGrid(state.anime, "anime")}</div>
      </section>`;
    if (!state.anime.length) {
      loadAnime("popular");
    }
  } else if (state.view === "manga" || state.view === "comics") {
    heroSection.hidden = true;
    const isManga = state.view === "manga";
    const list = isManga ? d.manga : d.comics;
    viewContainer.innerHTML = `
      <section class="panel">
        <div class="section-header">
          <h2 class="section-title">${isManga ? "Manga Library" : "Comics Library"}</h2>
          <button class="btn btn-ghost" id="rescan-lib-btn">Rescan Library</button>
        </div>
        <form class="inline-form" id="add-folder-form">
          <input class="text-input" id="add-folder-input" placeholder="Add local folder path with .cbz or image chapters..." />
          <button class="btn btn-primary" type="submit">Add &amp; Scan</button>
        </form>
      </section>
      <section class="section-block">
        <div class="section-header"><h3 class="section-title">Local Library</h3></div>
        ${renderPosterGrid(list, isManga ? "manga" : "comic")}
      </section>
      ${
        isManga
          ? `<section class="section-block">
              <div class="section-header">
                <h3 class="section-title">MangaDex (VyseTV Source)</h3>
                <div style="display:flex;gap:8px;flex-wrap:wrap">
                  <button class="btn btn-ghost" data-md-mode="popular">Popular</button>
                  <button class="btn btn-ghost" data-md-mode="latest">Latest</button>
                  <button class="btn btn-ghost" data-md-mode="new">New</button>
                </div>
              </div>
              <div id="mangadex-slot">${renderPosterGrid(state.mangadex, "manga")}</div>
            </section>`
          : ""
      }`;
    if (isManga && !state.mangadex.length) {
      loadMangaDex("popular");
    }
  } else if (state.view === "addons") {
    heroSection.hidden = true;
    renderAddonsView();
  }
}

async function renderAddonsView() {
  const [addons, debrid] = await Promise.all([api("/addons"), api("/debrid")]);
  state.addons = addons;
  state.debrid = debrid;
  viewContainer.innerHTML = `
    <section class="panel">
      <h2 class="section-title" style="margin-bottom: 10px">Debrid Streaming (Real-Debrid / TorBox)</h2>
      <form class="inline-form" id="debrid-form">
        <input class="text-input" id="rd-key-input" type="password" placeholder="${debrid.real_debrid ? "Real-Debrid: Connected (paste to update)" : "Real-Debrid API Token"}" />
        <input class="text-input" id="tb-key-input" type="password" placeholder="${debrid.torbox ? "TorBox: Connected (paste to update)" : "TorBox API Key"}" />
        <button class="btn btn-primary" type="submit">Save &amp; Verify</button>
      </form>
      <p id="debrid-status-msg" style="color: var(--text-muted); font-size: 0.86rem; margin: 8px 0 0">
        Connected: ${debrid.real_debrid ? "Real-Debrid" : "None"}${debrid.torbox ? " + TorBox" : ""}. Enables instant 4K playback for Knaben torrents.
      </p>
    </section>
    <section class="panel">
      <h2 class="section-title" style="margin-bottom: 10px">Install Stremio Addon</h2>
      <form class="inline-form" id="install-addon-form">
        <input class="text-input" id="addon-url-input" placeholder="https://v3-cinemeta.strem.io/manifest.json" required />
        <button class="btn btn-primary" type="submit">Install Addon</button>
      </form>
      <p style="color: var(--text-muted); font-size: 0.88rem; margin: 10px 0 0">
        Supports any Stremio v3 Addon manifest URL (catalog, meta, stream, subtitles).
      </p>
    </section>
    <section class="panel">
      <h2 class="section-title" style="margin-bottom: 8px">Installed Addons (${state.addons.length})</h2>
      ${state.addons
        .map(
          (a) => `
        <div class="addon-row">
          <div>
            <strong>${escapeHtml(a.manifest.name)}</strong>
            <span class="pill" style="margin-left: 8px">v${escapeHtml(a.manifest.version)}</span>
            <div style="color: var(--text-muted); font-size: 0.85rem; margin-top: 4px">
              ${escapeHtml(a.manifest.description || a.manifest_url)}
            </div>
          </div>
          <div style="display: flex; gap: 8px;">
            <button class="btn btn-ghost" data-toggle-addon="${escapeHtml(a.manifest.id)}" data-enabled="${!a.enabled}">
              ${a.enabled ? "Disable" : "Enable"}
            </button>
            <button class="btn btn-ghost" data-remove-addon="${escapeHtml(a.manifest.id)}">Remove</button>
          </div>
        </div>`
        )
        .join("")}
    </section>
  `;
}

async function loadAnime(mode = "popular") {
  state.animeMode = mode;
  const slot = document.getElementById("anime-slot");
  if (slot) slot.innerHTML = `<p style="color: var(--text-muted)">Loading AniList Anime...</p>`;
  try {
    state.anime = await api(`/anime/list?mode=${encodeURIComponent(mode)}`);
    if (slot) slot.innerHTML = renderPosterGrid(state.anime, "anime");
  } catch (err) {
    if (slot) slot.innerHTML = `<p style="color: #fda4af">Anime unavailable: ${escapeHtml(err.message)}</p>`;
  }
}

async function loadMangaDex(mode = "popular") {
  state.mangadexMode = mode;
  const slot = document.getElementById("mangadex-slot");
  if (slot) slot.innerHTML = `<p style="color: var(--text-muted)">Loading MangaDex...</p>`;
  try {
    state.mangadex = await api(`/mangadex/list?mode=${encodeURIComponent(mode)}`);
    if (slot) slot.innerHTML = renderPosterGrid(state.mangadex, "manga");
  } catch (err) {
    if (slot) slot.innerHTML = `<p style="color: #fda4af">MangaDex unavailable: ${escapeHtml(err.message)}</p>`;
  }
}

async function openMediaDetail(kind, id) {
  detailBody.innerHTML = `<p>Loading details...</p>`;
  detailModal.showModal();
  try {
    const isAnime = kind === "anime" || id.startsWith("al:");
    const meta = isAnime
      ? await api(`/anime/details/${encodeURIComponent(id)}`)
      : await api(`/meta/${encodeURIComponent(kind)}/${encodeURIComponent(id)}`);
    const item = meta.item;
    state.activeMedia = item;
    const episodesHtml =
      meta.videos && meta.videos.length
        ? `<h3 style="margin-top: 20px">Episodes</h3>
           <div class="episode-list">
             ${meta.videos
               .slice(0, 24)
               .map(
                 (ep) => `
               <div class="episode-item">
                 <div>
                   <strong>S${ep.season}E${ep.episode}</strong> — ${escapeHtml(ep.title)}
                 </div>
                 <button class="btn btn-primary" data-load-streams="${escapeHtml(kind)}" data-stream-id="${escapeHtml(ep.id)}" data-stream-title="${escapeHtml(item.title)}" data-stream-year="${escapeHtml(item.year || "")}" data-stream-season="${ep.season}" data-stream-episode="${ep.episode}">
                   Streams
                 </button>
               </div>`
               )
               .join("")}
           </div>`
        : `<div style="margin-top: 16px">
             <button class="btn btn-primary" data-load-streams="${escapeHtml(kind)}" data-stream-id="${escapeHtml(item.id)}" data-stream-title="${escapeHtml(item.title)}" data-stream-year="${escapeHtml(item.year || "")}">
               Find Streams (Stremio + Knaben)
             </button>
           </div>`;

    detailBody.innerHTML = `
      <h2 id="modal-title" style="margin-top: 0">${escapeHtml(item.title)}</h2>
      <p style="color: var(--text-muted)">
        ${escapeHtml(item.year || "")} ${item.rating ? `• IMDb ${escapeHtml(item.rating)}` : ""} ${meta.runtime ? `• ${escapeHtml(meta.runtime)}` : ""}
      </p>
      <p>${escapeHtml(item.description || "")}</p>
      ${episodesHtml}
      <div id="streams-slot" style="margin-top: 16px"></div>
    `;
  } catch (err) {
    detailBody.innerHTML = `<p style="color: #fda4af">Could not load metadata: ${escapeHtml(err.message)}</p>`;
  }
}

async function loadStreamsIntoModal(kind, id, meta = {}) {
  const slot = document.getElementById("streams-slot");
  slot.innerHTML = `<p style="color: var(--text-muted)">Querying streams...</p>`;
  try {
    let streams;
    if (id.startsWith("al:")) {
      const parts = id.split(":");
      const alId = parts[1];
      const ep = parts[2] || meta.episode || 1;
      streams = await api(`/anime/streams/${encodeURIComponent(alId)}/${encodeURIComponent(ep)}`);
    } else {
      const params = new URLSearchParams();
      if (meta.title) params.set("title", meta.title);
      if (meta.year) params.set("year", meta.year);
      if (meta.season) params.set("season", meta.season);
      if (meta.episode) params.set("episode", meta.episode);
      const qs = params.toString() ? `?${params.toString()}` : "";
      streams = await api(`/streams/${encodeURIComponent(kind)}/${encodeURIComponent(id)}${qs}`);
    }
    if (!state.debrid) {
      try {
        state.debrid = await api("/debrid");
      } catch {
        state.debrid = { real_debrid: false, torbox: false };
      }
    }
    const hasDebrid = Boolean(state.debrid.real_debrid || state.debrid.torbox);
    const hasTorrents = streams.some((s) => Boolean(s.info_hash));

    if (!streams.length) {
      slot.innerHTML = `<p style="color: var(--text-muted)">No streams returned by installed addons. Install a stream addon in Stremio Addons.</p>`;
      return;
    }
    const debridUpgradeHtml =
      hasTorrents && !hasDebrid
        ? `<form class="inline-form" id="quick-debrid-form" style="margin: 10px 0 14px; padding: 10px 12px; border-radius: 10px; background: rgba(255,255,255,0.04); border: 1px solid rgba(255,255,255,0.08)">
            <select class="text-input" id="quick-debrid-provider" style="max-width: 145px">
              <option value="real_debrid">Real-Debrid</option>
              <option value="torbox">TorBox</option>
            </select>
            <input class="text-input" id="quick-debrid-key" type="password" placeholder="Optional: paste API key for instant 4K torrent playback" required />
            <button class="btn btn-primary" type="submit">Unlock 4K</button>
          </form>
          <p id="quick-debrid-msg" style="color: var(--text-muted); font-size: 0.82rem; margin: -6px 0 10px"></p>`
        : "";

    slot.innerHTML = `
      <h3>Available Streams (${streams.length})</h3>
      ${debridUpgradeHtml}
      <div class="stream-list">
        ${streams
          .slice(0, 20)
          .map((s) => {
            const badge = s.url
              ? (s.url.includes(".m3u8") ? "HLS" : "Direct")
              : s.info_hash
              ? "Torrent"
              : "Link";
            const action = s.url
              ? `<button class="btn btn-primary" data-play-url="${escapeHtml(s.url)}" data-play-ref="${escapeHtml(s.external_url || "")}" data-play-subs="${escapeHtml(JSON.stringify(s.subtitles || []))}">Play</button>`
              : s.info_hash
              ? `<div style="display:flex;gap:6px">
                   <button class="btn btn-primary" data-debrid-hash="${escapeHtml(s.info_hash)}">${hasDebrid ? "⚡ Debrid Play" : "Debrid Play"}</button>
                   <a class="btn btn-ghost" href="magnet:?xt=urn:btih:${escapeHtml(s.info_hash)}">Magnet</a>
                 </div>`
              : s.external_url
              ? `<a class="btn btn-ghost" href="${escapeHtml(s.external_url)}" target="_blank" rel="noreferrer">Open</a>`
              : "";
            return `
              <div class="stream-item">
                <div>
                  <strong>${escapeHtml(s.name || s.addon_name)}</strong>
                  <span class="pill" style="margin-left: 8px">${badge}</span>
                  <div style="color: var(--text-muted); font-size: 0.85rem">${escapeHtml(s.title)}</div>
                </div>
                ${action}
              </div>`;
          })
          .join("")}
      </div>
      <div id="player-slot"></div>
    `;

    const quickForm = document.getElementById("quick-debrid-form");
    if (quickForm) {
      quickForm.addEventListener("submit", async (ev) => {
        ev.preventDefault();
        const provider = document.getElementById("quick-debrid-provider").value;
        const key = document.getElementById("quick-debrid-key").value.trim();
        const msgEl = document.getElementById("quick-debrid-msg");
        if (!key) return;
        msgEl.textContent = "Verifying key...";
        try {
          const payload = provider === "torbox" ? { torbox: key } : { real_debrid: key };
          await api("/debrid", { method: "POST", body: JSON.stringify(payload) });
          state.debrid = await api("/debrid");
          loadStreamsIntoModal(kind, id, meta);
        } catch (e) {
          msgEl.textContent = `Key error: ${e.message}`;
        }
      });
    }
  } catch (err) {
    slot.innerHTML = `<p style="color: #fda4af">Stream error: ${escapeHtml(err.message)}</p>`;
  }
}

async function openReader(seriesId) {
  if (seriesId.startsWith("md:")) {
    readerOverlay.hidden = false;
    readerTitle.textContent = "Loading MangaDex...";
    readerStage.innerHTML = `<p style="color: var(--text-muted)">Fetching chapters...</p>`;
    try {
      const series = await api(`/mangadex/series/${encodeURIComponent(seriesId)}`);
      if (!series.chapters.length) {
        readerStage.innerHTML = `<p style="color: #fda4af">No English chapters found.</p>`;
        return;
      }
      state.reader.series = series;
      state.reader.chapterIndex = 0;
      state.reader.pageIndex = 0;
      state.reader.mode = series.default_mode || "rtl";
      state.reader.remotePages = null;
      readerModeSelect.value = state.reader.mode;
      readerChapterSelect.innerHTML = series.chapters
        .map((c, idx) => `<option value="${idx}">${escapeHtml(c.title)} (${c.page_count}p)</option>`)
        .join("");
      await loadRemoteChapterPages();
      renderReader();
      readerStage.focus();
    } catch (err) {
      readerStage.innerHTML = `<p style="color: #fda4af">Error: ${escapeHtml(err.message)}</p>`;
    }
    return;
  }

  const all = [...(state.discover?.manga || []), ...(state.discover?.comics || [])];
  const series = all.find((s) => s.id === seriesId);
  if (!series || !series.chapters.length) return;

  state.reader.series = series;
  state.reader.chapterIndex = 0;
  state.reader.pageIndex = 0;
  state.reader.mode = series.default_mode || "vertical";
  state.reader.remotePages = null;

  readerModeSelect.value = state.reader.mode;
  readerChapterSelect.innerHTML = series.chapters
    .map((c, idx) => `<option value="${idx}">${escapeHtml(c.title)} (${c.page_count}p)</option>`)
    .join("");
  readerOverlay.hidden = false;
  renderReader();
  readerStage.focus();
}

async function loadRemoteChapterPages() {
  const { series, chapterIndex } = state.reader;
  if (!series || !series.id.startsWith("md:")) {
    state.reader.remotePages = null;
    return;
  }
  const chapter = series.chapters[chapterIndex];
  if (!chapter) return;
  state.reader.remotePages = await api(`/mangadex/pages/${encodeURIComponent(chapter.id)}`);
}

function renderReader() {
  const { series, chapterIndex, pageIndex, mode, remotePages } = state.reader;
  if (!series) return;
  const chapter = series.chapters[chapterIndex];
  if (!chapter) return;

  const pageUrls = remotePages || Array.from({ length: chapter.page_count }, (_, i) => `/api/reader/page/${series.id}/${chapter.id}/${i}`);
  readerTitle.textContent = `${series.title} — ${chapter.title}`;
  readerCounter.textContent = `${pageIndex + 1} / ${pageUrls.length}`;

  if (mode === "vertical") {
    readerStage.innerHTML = pageUrls
      .map((url, i) => `<img class="reader-page-img" src="${escapeHtml(url)}" alt="Page ${i + 1}" loading="lazy" />`)
      .join("");
  } else {
    const url = pageUrls[pageIndex] || pageUrls[0];
    readerStage.innerHTML = `<img class="reader-page-img" src="${escapeHtml(url)}" alt="Page ${pageIndex + 1}" />`;
  }

  api("/progress", {
    method: "POST",
    body: JSON.stringify({
      media_id: series.id,
      kind: series.kind,
      title: series.title,
      poster: series.cover_url,
      sub_id: chapter.id,
      position: pageIndex,
      total: chapter.page_count,
      updated_at: "",
    }),
  }).catch(() => {});
}

function stepReaderPage(delta) {
  const { series, chapterIndex, pageIndex, mode } = state.reader;
  if (!series) return;
  const chapter = series.chapters[chapterIndex];
  const effectiveDelta = mode === "rtl" ? -delta : delta;
  const next = Math.max(0, Math.min(chapter.page_count - 1, pageIndex + effectiveDelta));
  if (next !== pageIndex) {
    state.reader.pageIndex = next;
    renderReader();
  }
}

document.addEventListener("click", async (e) => {
  const navBtn = e.target.closest("[data-nav]");
  if (navBtn) {
    e.preventDefault();
    setActiveNav(navBtn.dataset.nav);
    renderCurrentView();
    return;
  }

  const jumpBtn = e.target.closest("[data-nav-jump]");
  if (jumpBtn) {
    setActiveNav(jumpBtn.dataset.navJump);
    renderCurrentView();
    return;
  }

  const card = e.target.closest("[data-open-id]");
  if (card) {
    const isReader = card.dataset.isReader === "true";
    if (isReader) {
      openReader(card.dataset.openId);
    } else {
      openMediaDetail(card.dataset.openKind, card.dataset.openId);
    }
    return;
  }

  const streamBtn = e.target.closest("[data-load-streams]");
  if (streamBtn) {
    loadStreamsIntoModal(streamBtn.dataset.loadStreams, streamBtn.dataset.streamId, {
      title: streamBtn.dataset.streamTitle,
      year: streamBtn.dataset.streamYear,
      season: streamBtn.dataset.streamSeason,
      episode: streamBtn.dataset.streamEpisode,
    });
    return;
  }

  const mdModeBtn = e.target.closest("[data-md-mode]");
  if (mdModeBtn) {
    loadMangaDex(mdModeBtn.dataset.mdMode);
    return;
  }

  const animeModeBtn = e.target.closest("[data-anime-mode]");
  if (animeModeBtn) {
    loadAnime(animeModeBtn.dataset.animeMode);
    return;
  }

  const playBtn = e.target.closest("[data-play-url]");
  if (playBtn) {
    const rawUrl = playBtn.dataset.playUrl;
    const refUrl = playBtn.dataset.playRef || "";
    const subs = JSON.parse(playBtn.dataset.playSubs || "[]");
    const proxied = `/api/proxy?url=${encodeURIComponent(rawUrl)}${refUrl ? `&referer=${encodeURIComponent(refUrl)}` : ""}`;
    const playerSlot = document.getElementById("player-slot");
    const subLinks = subs.length
      ? `<p style="color: var(--text-muted); font-size: 0.85rem; margin-top: 8px">Subtitles: ${subs
          .slice(0, 6)
          .map((sub) => `<a href="${escapeHtml(sub.url)}" target="_blank" rel="noreferrer" style="color: #fda4af; margin-right: 10px">${escapeHtml(sub.lang)}</a>`)
          .join("")}</p>`
      : "";
    playerSlot.innerHTML = `<video id="kino-video" class="video-player" controls autoplay></video>${subLinks}`;
    const video = document.getElementById("kino-video");
    if ((rawUrl.includes(".m3u8") || rawUrl.includes("playlist")) && window.Hls && window.Hls.isSupported()) {
      const hls = new window.Hls();
      hls.loadSource(proxied);
      hls.attachMedia(video);
    } else {
      video.src = proxied;
    }
    if (state.activeMedia) {
      api("/progress", {
        method: "POST",
        body: JSON.stringify({
          media_id: state.activeMedia.id,
          kind: state.activeMedia.kind,
          title: state.activeMedia.title,
          poster: state.activeMedia.poster,
          sub_id: null,
          position: 0,
          total: 100,
          updated_at: "",
        }),
      }).catch(() => {});
    }
    return;
  }

  const debridBtn = e.target.closest("[data-debrid-hash]");
  if (debridBtn) {
    const hash = debridBtn.dataset.debridHash;
    const orig = debridBtn.textContent;
    debridBtn.textContent = "Resolving...";
    try {
      const res = await api("/debrid/resolve", {
        method: "POST",
        body: JSON.stringify({ info_hash: hash }),
      });
      const playerSlot = document.getElementById("player-slot");
      const proxied = `/api/proxy?url=${encodeURIComponent(res.url)}`;
      playerSlot.innerHTML = `<p style="color: var(--text-muted); font-size: 0.85rem">Playing via ${escapeHtml(res.provider)}: ${escapeHtml(res.filename)}</p><video class="video-player" controls autoplay src="${proxied}"></video>`;
    } catch (err) {
      alert(err.message);
    } finally {
      debridBtn.textContent = orig;
    }
    return;
  }

  const toggleBtn = e.target.closest("[data-toggle-addon]");
  if (toggleBtn) {
    await api(`/addons/${encodeURIComponent(toggleBtn.dataset.toggleAddon)}/toggle`, {
      method: "POST",
      body: JSON.stringify({ enabled: toggleBtn.dataset.enabled === "true" }),
    });
    renderAddonsView();
    return;
  }

  const removeBtn = e.target.closest("[data-remove-addon]");
  if (removeBtn) {
    await api(`/addons/${encodeURIComponent(removeBtn.dataset.removeAddon)}`, {
      method: "DELETE",
    });
    renderAddonsView();
    return;
  }

  if (e.target.id === "rescan-lib-btn") {
    await api("/reader/scan", { method: "POST", body: JSON.stringify({}) });
    await loadDiscover();
  }
});

document.addEventListener("submit", async (e) => {
  if (e.target.id === "global-search-form") {
    e.preventDefault();
    const q = document.getElementById("global-search-input").value.trim();
    if (!q) return loadDiscover();
    const kind = state.view === "series" ? "series" : "movie";
    const results = await api(`/catalog/${kind}/top?search=${encodeURIComponent(q)}`);
    heroSection.hidden = true;
    viewContainer.innerHTML = `
      <section class="section-block">
        <div class="section-header"><h2 class="section-title">Search: ${escapeHtml(q)}</h2></div>
        ${renderPosterGrid(results, kind)}
      </section>`;
  } else if (e.target.id === "install-addon-form") {
    e.preventDefault();
    const url = document.getElementById("addon-url-input").value.trim();
    await api("/addons/install", { method: "POST", body: JSON.stringify({ url }) });
    renderAddonsView();
  } else if (e.target.id === "debrid-form") {
    e.preventDefault();
    const rd = document.getElementById("rd-key-input").value.trim();
    const tb = document.getElementById("tb-key-input").value.trim();
    const msg = document.getElementById("debrid-status-msg");
    try {
      const res = await api("/debrid", {
        method: "POST",
        body: JSON.stringify({
          real_debrid: rd || undefined,
          torbox: tb || undefined,
        }),
      });
      msg.textContent = `Saved! ${res.real_debrid_user ? `Real-Debrid: ${res.real_debrid_user}` : ""} ${res.torbox_user ? `TorBox: ${res.torbox_user}` : ""}`;
    } catch (err) {
      msg.textContent = `Error: ${err.message}`;
    }
  } else if (e.target.id === "add-folder-form") {
    e.preventDefault();
    const dir = document.getElementById("add-folder-input").value.trim();
    await api("/reader/scan", { method: "POST", body: JSON.stringify({ dir }) });
    await loadDiscover();
  }
});

detailClose.onclick = () => detailModal.close();
document.getElementById("reader-exit").onclick = () => (readerOverlay.hidden = true);
document.getElementById("reader-prev").onclick = () => stepReaderPage(-1);
document.getElementById("reader-next").onclick = () => stepReaderPage(1);
readerModeSelect.onchange = () => {
  state.reader.mode = readerModeSelect.value;
  renderReader();
};
readerChapterSelect.onchange = async () => {
  state.reader.chapterIndex = Number(readerChapterSelect.value) || 0;
  state.reader.pageIndex = 0;
  await loadRemoteChapterPages();
  renderReader();
};
readerStage.addEventListener("keydown", (e) => {
  if (e.key === "ArrowLeft") stepReaderPage(-1);
  if (e.key === "ArrowRight") stepReaderPage(1);
  if (e.key === "Escape") readerOverlay.hidden = true;
});

loadDiscover();
