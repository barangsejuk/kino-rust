use crate::models::{KinoError, MediaKind, ReaderChapter, ReaderMode, ReaderSeries, Result};
use std::cmp::Ordering;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use zip::ZipArchive;

const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "avif", "gif", "svg"];

/// Scans configured library directories for Manga & Comic series (CBZ/ZIP archives and image folders).
pub fn scan_library(dirs: &[String]) -> Vec<ReaderSeries> {
    let mut series_list = Vec::new();

    for dir_str in dirs {
        let root = Path::new(dir_str);
        if !root.exists() {
            continue;
        }
        // Check direct category folders (`manga/`, `comics/`) or treat subdirectories as series
        for (sub_name, kind, default_mode) in [
            ("manga", MediaKind::Manga, ReaderMode::Rtl),
            ("comics", MediaKind::Comic, ReaderMode::Ltr),
        ] {
            let cat_dir = root.join(sub_name);
            if cat_dir.is_dir() {
                collect_series_in_dir(&cat_dir, kind, default_mode, &mut series_list);
            }
        }
        collect_series_in_dir(root, MediaKind::Comic, ReaderMode::Ltr, &mut series_list);
    }

    series_list.sort_by(|a, b| natural_cmp(&a.title, &b.title));
    series_list
}

fn collect_series_in_dir(
    parent: &Path,
    kind: MediaKind,
    default_mode: ReaderMode,
    out: &mut Vec<ReaderSeries>,
) {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.eq_ignore_ascii_case("manga") || name.eq_ignore_ascii_case("comics") {
            continue;
        }

        if path.is_dir() {
            let chapters = scan_series_dir(&path);
            if !chapters.is_empty() {
                let id = slug_id(&path);
                let cover_url = Some(format!("/api/reader/page/{}/{}/0", id, chapters[0].id));
                out.push(ReaderSeries {
                    id,
                    title: name,
                    kind,
                    cover_url,
                    default_mode,
                    chapters,
                });
            }
        } else if is_cbz(&path) {
            if let Ok(pages) = list_cbz_pages(&path) {
                if !pages.is_empty() {
                    let id = slug_id(&path);
                    let title = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| name.clone());
                    let chap_id = "ch-1".to_string();
                    let cover_url = Some(format!("/api/reader/page/{}/{}/0", id, chap_id));
                    out.push(ReaderSeries {
                        id,
                        title: title.clone(),
                        kind,
                        cover_url,
                        default_mode,
                        chapters: vec![ReaderChapter {
                            id: chap_id,
                            title,
                            number: 1.0,
                            page_count: pages.len(),
                            source_path: path.to_string_lossy().to_string(),
                            is_archive: true,
                        }],
                    });
                }
            }
        }
    }
}

fn scan_series_dir(series_dir: &Path) -> Vec<ReaderChapter> {
    let mut chapters = Vec::new();
    let Ok(entries) = std::fs::read_dir(series_dir) else {
        return chapters;
    };

    let mut direct_images = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let imgs = list_dir_images(&path);
            if !imgs.is_empty() {
                let title = entry.file_name().to_string_lossy().to_string();
                let num = extract_number(&title).unwrap_or((chapters.len() + 1) as f32);
                chapters.push(ReaderChapter {
                    id: slug_id(&path),
                    title,
                    number: num,
                    page_count: imgs.len(),
                    source_path: path.to_string_lossy().to_string(),
                    is_archive: false,
                });
            }
        } else if is_cbz(&path) {
            if let Ok(pages) = list_cbz_pages(&path) {
                if !pages.is_empty() {
                    let title = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "Chapter".into());
                    let num = extract_number(&title).unwrap_or((chapters.len() + 1) as f32);
                    chapters.push(ReaderChapter {
                        id: slug_id(&path),
                        title,
                        number: num,
                        page_count: pages.len(),
                        source_path: path.to_string_lossy().to_string(),
                        is_archive: true,
                    });
                }
            }
        } else if is_image(&path) {
            direct_images.push(path);
        }
    }

    if chapters.is_empty() && !direct_images.is_empty() {
        chapters.push(ReaderChapter {
            id: "ch-1".into(),
            title: "Chapter 1".into(),
            number: 1.0,
            page_count: direct_images.len(),
            source_path: series_dir.to_string_lossy().to_string(),
            is_archive: false,
        });
    }

    chapters.sort_by(|a, b| {
        a.number
            .partial_cmp(&b.number)
            .unwrap_or(Ordering::Equal)
            .then_with(|| natural_cmp(&a.title, &b.title))
    });
    chapters
}

pub fn read_chapter_page(chapter: &ReaderChapter, page_index: usize) -> Result<(Vec<u8>, &'static str)> {
    let source = Path::new(&chapter.source_path);
    if chapter.is_archive {
        let pages = list_cbz_pages(source)?;
        let entry_name = pages
            .get(page_index)
            .ok_or_else(|| KinoError::NotFound(format!("Page {page_index} out of range")))?;
        let file = File::open(source)?;
        let mut archive = ZipArchive::new(file)?;
        let mut item = archive.by_name(entry_name)?;
        let mut buf = Vec::new();
        item.read_to_end(&mut buf)?;
        Ok((buf, mime_for_name(entry_name)))
    } else {
        let imgs = list_dir_images(source);
        let img_path = imgs
            .get(page_index)
            .ok_or_else(|| KinoError::NotFound(format!("Page {page_index} out of range")))?;
        let bytes = std::fs::read(img_path)?;
        let name = img_path.to_string_lossy();
        Ok((bytes, mime_for_name(&name)))
    }
}

pub fn list_cbz_pages(path: &Path) -> Result<Vec<String>> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut names = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        if !name.contains("__MACOSX") && is_image_name(&name) {
            names.push(name);
        }
    }
    names.sort_by(|a, b| natural_cmp(a, b));
    Ok(names)
}

fn list_dir_images(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut imgs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_image(p))
        .collect();
    imgs.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    imgs
}

fn is_cbz(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "cbz" | "zip"))
        .unwrap_or(false)
}

fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn is_image_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn mime_for_name(name: &str) -> &'static str {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        _ => "image/jpeg",
    }
}

fn slug_id(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut hash: u64 = 14695981039346656037;
    for b in raw.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    format!("{:016x}", hash)
}

fn extract_number(s: &str) -> Option<f32> {
    let mut buf = String::new();
    let mut seen_digit = false;
    for ch in s.chars() {
        if ch.is_ascii_digit() || (ch == '.' && seen_digit && !buf.contains('.')) {
            buf.push(ch);
            seen_digit = true;
        } else if seen_digit {
            break;
        }
    }
    buf.parse::<f32>().ok()
}

/// Natural human sort so `page_2.jpg` comes before `page_10.jpg`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ia = a.chars().peekable();
    let mut ib = b.chars().peekable();

    while let (Some(&ca), Some(&cb)) = (ia.peek(), ib.peek()) {
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let mut na = String::new();
            while let Some(&c) = ia.peek() {
                if c.is_ascii_digit() {
                    na.push(c);
                    ia.next();
                } else {
                    break;
                }
            }
            let mut nb = String::new();
            while let Some(&c) = ib.peek() {
                if c.is_ascii_digit() {
                    nb.push(c);
                    ib.next();
                } else {
                    break;
                }
            }
            let va = na.parse::<u64>().unwrap_or(0);
            let vb = nb.parse::<u64>().unwrap_or(0);
            match va.cmp(&vb) {
                Ordering::Equal => continue,
                non_eq => return non_eq,
            }
        } else {
            let la = ca.to_ascii_lowercase();
            let lb = cb.to_ascii_lowercase();
            ia.next();
            ib.next();
            match la.cmp(&lb) {
                Ordering::Equal => continue,
                non_eq => return non_eq,
            }
        }
    }

    a.len().cmp(&b.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn natural_sorting_orders_pages_correctly() {
        let mut pages = vec!["page_10.jpg", "page_2.jpg", "page_1.jpg", "cover.jpg"];
        pages.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(pages, vec!["cover.jpg", "page_1.jpg", "page_2.jpg", "page_10.jpg"]);
    }

    #[test]
    fn reads_cbz_archive_pages() {
        let temp_dir = std::env::temp_dir().join("kino_cbz_test");
        let _ = std::fs::create_dir_all(&temp_dir);
        let cbz_path = temp_dir.join("test_issue.cbz");

        {
            let f = File::create(&cbz_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("002.png", SimpleFileOptions::default()).unwrap();
            zw.write_all(b"PNGDATA2").unwrap();
            zw.start_file("001.png", SimpleFileOptions::default()).unwrap();
            zw.write_all(b"PNGDATA1").unwrap();
            zw.finish().unwrap();
        }

        let pages = list_cbz_pages(&cbz_path).unwrap();
        assert_eq!(pages, vec!["001.png", "002.png"]);

        let chap = ReaderChapter {
            id: "ch1".into(),
            title: "Test".into(),
            number: 1.0,
            page_count: 2,
            source_path: cbz_path.to_string_lossy().to_string(),
            is_archive: true,
        };
        let (bytes, mime) = read_chapter_page(&chap, 0).unwrap();
        assert_eq!(bytes, b"PNGDATA1");
        assert_eq!(mime, "image/png");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
