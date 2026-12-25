//! Exporting pages as pictures (PNG or JPEG), the document's text as plain
//! text (PRD 5.8), or flowing documents as Word (.docx), HTML, RTF or Markdown
//! through `edits-craft` (`pdfcraft-export`, M21).
//!
//! Pages are rendered or extracted as they are shown (edits included), one at a
//! time; the front end hears of progress through `export-progress` events and
//! can stop the run.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use edits_core::DocId;
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};

/// Page renders for export: above OCR, below what the reader sees.
const PRIORITY: u32 = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Png,
    Jpeg,
    Txt,
    Docx,
    Html,
    Rtf,
    #[serde(alias = "markdown")]
    Md,
}

impl Format {
    fn craft_format(self) -> Option<(edits_craft::export::ExportFormat, &'static str)> {
        use edits_craft::export::ExportFormat;
        match self {
            Format::Docx => Some((ExportFormat::Docx, "docx")),
            Format::Html => Some((ExportFormat::Html, "html")),
            Format::Rtf => Some((ExportFormat::Rtf, "rtf")),
            Format::Md => Some((ExportFormat::Markdown, "md")),
            Format::Png | Format::Jpeg | Format::Txt => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct ExportOptions {
    pub format: Format,
    /// Page indexes, in order; empty for every page.
    #[serde(default)]
    pub pages: Vec<u32>,
    /// Pictures: dots per inch.
    #[serde(default = "default_dpi")]
    pub dpi: u32,
    /// JPEG quality, 1-100.
    #[serde(default = "default_quality")]
    pub quality: u8,
}

fn default_dpi() -> u32 {
    150
}

fn default_quality() -> u8 {
    85
}

/// Runs in progress, by document; set to stop one.
#[derive(Clone, Default)]
pub struct ExportState(Arc<Mutex<HashMap<DocId, Arc<AtomicBool>>>>);

impl ExportState {
    /// Stops the document's export, if one is running.
    pub fn cancel(&self, doc: DocId) {
        if let Some(stop) = self.0.lock().unwrap_or_else(|e| e.into_inner()).get(&doc) {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
impl ExportState {
    /// An export running on `doc`: its stop flag.
    pub fn track(&self, doc: DocId) -> Arc<AtomicBool> {
        let stop = Arc::new(AtomicBool::new(false));
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(doc, stop.clone());
        stop
    }
}

impl crate::docs::PerDoc for ExportState {
    fn closed(&self, doc: DocId) {
        self.cancel(doc);
    }
}

#[derive(Clone, Serialize)]
struct Progress {
    doc: DocId,
    done: u32,
    total: u32,
}

#[derive(Serialize)]
pub struct Exported {
    /// Files written.
    pub files: Vec<String>,
    /// False when the run was stopped.
    pub complete: bool,
}

/// The file for page `i` of `n`: `dir/stem-007.png`.
pub(crate) fn page_file(dir: &Path, stem: &str, i: u32, n: u32, ext: &str) -> PathBuf {
    let width = n.to_string().len().max(1);
    dir.join(format!("{stem}-{:0width$}.{ext}", i + 1))
}

/// Largest picture side, and pixels in all, exported (memory per page).
const MAX_SIDE: f32 = 16_000.0;
const MAX_PIXELS: f32 = 100e6;

/// Pixel size of a page `w` x `h` points at `dpi`, less for huge pages.
pub fn picture_size(w: f32, h: f32, dpi: u32) -> (u32, u32) {
    let (w, h) = (w.max(1.0), h.max(1.0));
    let scale = (dpi as f32 / 72.0).min(MAX_SIDE / w.max(h)).min((MAX_PIXELS / (w * h)).sqrt());
    (((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1))
}

/// Encodes RGBA pixels as PNG or JPEG (on white: pages have no transparency).
pub fn encode(rgba: &[u8], w: u32, h: u32, format: Format, quality: u8, out: &mut dyn Write) -> Result<(), String> {
    use image::ImageEncoder;
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = p[3] as u32;
            let mix = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
            [mix(p[0]), mix(p[1]), mix(p[2])]
        })
        .collect();
    let mut w8 = std::io::BufWriter::new(out);
    match format {
        Format::Png => image::codecs::png::PngEncoder::new(&mut w8)
            .write_image(&rgb, w, h, image::ExtendedColorType::Rgb8)
            .map_err(|e| e.to_string())?,
        Format::Jpeg => image::codecs::jpeg::JpegEncoder::new_with_quality(&mut w8, quality.clamp(1, 100))
            .write_image(&rgb, w, h, image::ExtendedColorType::Rgb8)
            .map_err(|e| e.to_string())?,
        Format::Txt | Format::Docx | Format::Html | Format::Rtf | Format::Md => {
            return Err("not a picture format".into());
        }
    }
    w8.flush().map_err(|e| e.to_string())
}

/// Exports `doc` as `options` say. Pictures go to `target` as a folder (one
/// file per page, named after `stem`); text goes to `target` as a file.
#[tauri::command]
pub async fn export_doc(
    app: tauri::AppHandle,
    doc: DocId,
    target: String,
    stem: String,
    options: ExportOptions,
) -> Result<Exported, String> {
    let events = app.clone();
    run_export(&app, doc, target, stem, options, move |done, total| {
        let _ = events.emit("export-progress", Progress { doc, done, total });
    })
    .await
}

/// [`export_doc`] for the reader and agents: `on_progress` hears pages done
/// and the total. `ExportState` can stop it (`export_cancel`, a close).
pub(crate) async fn run_export(
    app: &tauri::AppHandle,
    doc: DocId,
    target: String,
    stem: String,
    options: ExportOptions,
    on_progress: impl Fn(u32, u32) + Send + 'static,
) -> Result<Exported, String> {
    // Never pictures or text of a page with a paragraph's hole in it.
    let _reading = crate::textedit::begin_reading(app, doc).await?;
    let stop = Arc::new(AtomicBool::new(false));
    app.state::<ExportState>().0.lock().unwrap_or_else(|e| e.into_inner()).insert(doc, stop.clone());
    let app2 = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let state = app2.state::<crate::AppState>();
        let engine = &state.engine;
        let info = engine.info(doc).map_err(|e| e.to_string())?;
        let pages: Vec<u32> = if options.pages.is_empty() {
            (0..info.page_count).collect()
        } else {
            options.pages.iter().copied().filter(|p| *p < info.page_count).collect()
        };
        let total = pages.len() as u32;
        let progress = |done: u32| on_progress(done, total);
        let target = PathBuf::from(&target);
        let mut files = Vec::new();
        if let Some((fmt, ext)) = options.format.craft_format() {
            let snap = app2.state::<crate::edit::EditState>().export_snapshot(doc)?;
            let src = edits_craft::export::ExportSource {
                path: &snap.path,
                tail: snap.tail,
                password: &snap.password,
                title: &snap.title,
            };
            let Some(bytes) = edits_craft::export::export_source(&src, &pages, fmt, Some(stop.as_ref()), progress)
                .map_err(|e| e.to_string())?
            else {
                return Ok(Exported { files, complete: false });
            };
            let part = target.with_extension(format!("{ext}.part"));
            let written = (|| -> Result<(), String> {
                let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
                f.write_all(&bytes).map_err(|e| e.to_string())?;
                f.sync_all().map_err(|e| e.to_string())?;
                drop(f);
                std::fs::rename(&part, &target).map_err(|e| e.to_string())?;
                Ok(())
            })();
            if written.is_err() {
                let _ = std::fs::remove_file(&part);
            }
            written?;
            files.push(target.display().to_string());
            return Ok(Exported { files, complete: true });
        }
        if options.format == Format::Txt {
            // Written beside the target and renamed over it once complete.
            let part = target.with_extension("txt.part");
            let mut f = std::io::BufWriter::new(std::fs::File::create(&part).map_err(|e| e.to_string())?);
            for (k, &p) in pages.iter().enumerate() {
                if stop.load(Ordering::Relaxed) {
                    drop(f);
                    let _ = std::fs::remove_file(&part);
                    return Ok(Exported { files, complete: false });
                }
                let t = engine.page_text(doc, p, PRIORITY).map(|t| t.text).unwrap_or_default();
                if k > 0 {
                    // A form feed between pages, as other text exporters do.
                    f.write_all(b"\n\x0c\n").map_err(|e| e.to_string())?;
                }
                f.write_all(t.replace("\r\n", "\n").replace('\r', "\n").as_bytes()).map_err(|e| e.to_string())?;
                progress(k as u32 + 1);
            }
            f.write_all(b"\n").map_err(|e| e.to_string())?;
            f.into_inner().map_err(|e| e.to_string())?.sync_all().map_err(|e| e.to_string())?;
            std::fs::rename(&part, &target).map_err(|e| e.to_string())?;
            files.push(target.display().to_string());
            return Ok(Exported { files, complete: true });
        }
        std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        let ext = if options.format == Format::Png { "png" } else { "jpg" };
        let n = info.page_count;
        for (k, &p) in pages.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                return Ok(Exported { files, complete: false });
            }
            let size = info.pages[p as usize];
            let (w, h) = picture_size(size.w, size.h, options.dpi.clamp(36, 1200));
            let rgba = engine.render_page(doc, p, w, h, PRIORITY).map_err(|e| e.to_string())?;
            let file = page_file(&target, &stem, p, n, ext);
            let mut f = std::fs::File::create(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            encode(&rgba, w, h, options.format, options.quality, &mut f)?;
            files.push(file.display().to_string());
            progress(k as u32 + 1);
        }
        Ok(Exported { files, complete: true })
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    app.state::<ExportState>().0.lock().unwrap_or_else(|e| e.into_inner()).remove(&doc);
    result
}

/// Stops the document's export, if one is running.
#[tauri::command]
pub fn export_cancel(state: tauri::State<'_, ExportState>, doc: DocId) {
    state.cancel(doc);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docs::PerDoc;

    #[test]
    fn export_state_per_doc_closed_sets_stop_flag() {
        let st = ExportState::default();
        let (a, b) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        st.0.lock().unwrap().insert(1, a.clone());
        st.0.lock().unwrap().insert(2, b.clone());
        PerDoc::closed(&st, 1);
        assert!(a.load(Ordering::Relaxed));
        assert!(!b.load(Ordering::Relaxed));
    }

    #[test]
    fn names_and_sizes() {
        assert_eq!(page_file(Path::new("d"), "a", 6, 120, "png"), Path::new("d").join("a-007.png"));
        assert_eq!(page_file(Path::new("d"), "a", 0, 9, "jpg"), Path::new("d").join("a-1.jpg"));
        assert_eq!(picture_size(612.0, 792.0, 150), (1275, 1650));
        let (w, h) = picture_size(14400.0, 100.0, 300);
        assert!(w <= 16_000 && h >= 1);
        let (w, h) = picture_size(5000.0, 5000.0, 600);
        assert!(w as f32 * h as f32 <= MAX_PIXELS);
    }

    #[test]
    fn pictures_are_encoded() {
        let rgba = [255u8, 0, 0, 255, 0, 0, 0, 0].repeat(8);
        for f in [Format::Png, Format::Jpeg] {
            let mut out = Vec::new();
            encode(&rgba, 4, 4, f, 80, &mut out).unwrap();
            let img = image::load_from_memory(&out).unwrap().to_rgb8();
            assert_eq!(img.dimensions(), (4, 4));
            // Transparent pixels come out white.
            assert!(img.get_pixel(1, 0).0.iter().all(|c| *c > 200), "{f:?}");
        }
    }
}
