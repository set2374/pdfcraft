//! Compare files: the text differences between two open documents, a report, and the
//! differences marked as comments in the newer one.

use std::collections::HashMap;
use std::sync::Arc;

use pdfcraft_cos::ObjRef;
use pdfcraft_ocr::{Line, Rect, Region, RegionKind, RowMeasure, Word, analyze_page, synthesize_with_edges};

pub use pdfcraft_compare::{Change, Comparison, Kind, Side};
// How far Office export reads into form XObjects; `OfficeExport::truncated_pages` lists the pages
// that draw more.
pub use pdfcraft_edit::{MAX_FORM_DEPTH, MAX_FORM_VISITS};

use crate::{DocId, Edit, EditError, Markup, NewAnnotation, NoteIcon, Session, Shape};

/// Most bytes of encoded pictures one Office export prepares, counting each image object once
/// (the Word and PowerPoint writers keep at most 512 MiB of them as well).
pub const MAX_EXPORT_IMAGE_BYTES: usize = 512 << 20;

/// Acrobat's compare colours: replaced blue, inserted green, deleted red.
pub fn colour(kind: Kind) -> crate::Rgb {
    match kind {
        Kind::Replaced => [0.2, 0.45, 0.95],
        Kind::Inserted => [0.2, 0.75, 0.3],
        Kind::Deleted => [0.9, 0.25, 0.25],
    }
}

impl crate::Document {
    /// Standards ▸ Verify PDF/A: the rules the document breaks for `level`.
    pub fn pdfa_verify(&self, level: pdfcraft_preflight::Level) -> Vec<pdfcraft_preflight::Issue> {
        self.editor.as_ref().map(|e| pdfcraft_preflight::verify(&e.cos, level)).unwrap_or_default()
    }

    /// The standards the document declares (Standards panel).
    pub fn standards(&self) -> pdfcraft_preflight::Declared {
        self.editor.as_ref().map(|e| pdfcraft_preflight::declared(&e.cos)).unwrap_or_default()
    }

    /// Every word of the document in reading order, with page and box.
    pub fn words(&self) -> Vec<pdfcraft_compare::Word> {
        let config = pdfcraft_render::RenderConfig { password: self.password.as_deref().map(Arc::from), ..Default::default() };
        let mut r = pdfcraft_render::PageRenderer::new(self.bytes.clone(), config);
        let mut out = Vec::new();
        for (page, info) in self.info.pages.iter().enumerate() {
            let res = r.render(pdfcraft_render::RenderRequest { page, kind: pdfcraft_render::RequestKind::Text, scale: 1.0, ..Default::default() });
            if let Some(t) = res.text {
                out.extend(crate::js::page_words(&t, info).into_iter().map(|(text, rect)| pdfcraft_compare::Word { text, page, rect }));
            }
        }
        out
    }
}

impl Session {
    /// Compare files: the text differences from document `old` to document `new`. The result
    /// carries both documents' text, so both must allow copying it.
    pub fn compare(&self, old: DocId, new: DocId) -> Result<Comparison, EditError> {
        let a = self.get(old).ok_or(EditError::NoDocument)?;
        let b = self.get(new).ok_or(EditError::NoDocument)?;
        a.check_copying()?;
        b.check_copying()?;
        Ok(pdfcraft_compare::compare(&a.words(), &b.words()))
    }

    /// [`Session::compare`], keeping the changes on `pages` of `new` (0-based; empty: every page).
    pub fn compare_pages(&self, old: DocId, new: DocId, pages: &[usize]) -> Result<Comparison, EditError> {
        let mut c = self.compare(old, new)?;
        if !pages.is_empty() {
            c.changes.retain(|ch| pages.iter().any(|page| (ch.new.page..=ch.new.last_page).contains(page)));
        }
        Ok(c)
    }

    /// Visual compare: regions where page n of `new` looks different from page n of `old`
    /// (rendered at `dpi`), as (page, user-space box in `new`).
    pub fn compare_visual(&self, old: DocId, new: DocId, dpi: f32) -> Result<Vec<(usize, [f64; 4])>, EditError> {
        let a = self.get(old).ok_or(EditError::NoDocument)?;
        let b = self.get(new).ok_or(EditError::NoDocument)?;
        let renderer = |d: &crate::Document| {
            pdfcraft_render::PageRenderer::new(
                d.bytes.clone(),
                pdfcraft_render::RenderConfig { password: d.password.as_deref().map(Arc::from), ..Default::default() },
            )
        };
        let (mut ra, mut rb) = (renderer(a), renderer(b));
        let scale = dpi.clamp(18.0, 150.0) / 72.0;
        let mut out = Vec::new();
        for (page, info) in b.info.pages.iter().enumerate().take(a.info.pages.len()) {
            let req = pdfcraft_render::RenderRequest { page, scale, ..Default::default() };
            let (x, y) = (ra.render(req), rb.render(req));
            if x.error.is_some() || y.error.is_some() {
                continue;
            }
            let s = y.width as f32 / info.width.max(1e-3);
            for r in pdfcraft_compare::visual_regions((&y.rgba, y.width, y.height), (&x.rgba, x.width, x.height), 24) {
                let p = info.view_to_user(r[0] as f32 / s, r[1] as f32 / s);
                let q = info.view_to_user(r[2] as f32 / s, r[3] as f32 / s);
                out.push((page, [p[0].min(q[0]) as f64, p[1].min(q[1]) as f64, p[0].max(q[0]) as f64, p[1].max(q[1]) as f64]));
            }
        }
        Ok(out)
    }

    /// The compare report as a new PDF (not opened).
    pub fn compare_report(&self, old: DocId, new: DocId) -> Result<Arc<Vec<u8>>, EditError> {
        self.compare_report_of(old, new, &[])
    }

    /// [`Session::compare_report`] of the changes on `pages` ([`Session::compare_pages`]).
    pub fn compare_report_of(&self, old: DocId, new: DocId, pages: &[usize]) -> Result<Arc<Vec<u8>>, EditError> {
        let c = self.compare_pages(old, new, pages)?;
        let name = |id| self.get(id).map(|d| d.name.clone()).unwrap_or_default();
        self.create_report("Compare Report", &pdfcraft_compare::report(&c, &name(old), &name(new)))
    }

    /// Mark the differences in `new` as comments: highlights over replaced and inserted text
    /// (blue, green) and a note where text was deleted (red), authored "Compare". One undoable
    /// step; returns how many comments were added.
    pub fn mark_differences(&mut self, old: DocId, new: DocId) -> Result<usize, EditError> {
        self.mark_differences_of(old, new, &[])
    }

    /// [`Session::mark_differences`] of the changes on `pages` ([`Session::compare_pages`]).
    pub fn mark_differences_of(&mut self, old: DocId, new: DocId, pages: &[usize]) -> Result<usize, EditError> {
        let c = self.compare_pages(old, new, pages)?;
        let mut edits = Vec::new();
        for ch in &c.changes {
            let color = colour(ch.kind);
            let contents = match ch.kind {
                Kind::Replaced => format!("Replaced: \"{}\" with \"{}\"", ch.old.text, ch.new.text),
                Kind::Inserted => format!("Inserted: \"{}\"", ch.new.text),
                Kind::Deleted => format!("Deleted: \"{}\"", ch.old.text),
            };
            let shape = if ch.new.rects.is_empty() {
                let Some(r) = ch.new.near else { continue };
                Shape::Note { at: [r[0], r[3]], icon: NoteIcon::Note }
            } else {
                Shape::TextMarkup {
                    kind: Markup::Highlight,
                    quads: ch.new.rects.iter().map(|r| [r[0], r[3], r[2], r[3], r[0], r[1], r[2], r[1]]).collect(),
                }
            };
            let mut style = crate::Style::default_for(&shape);
            style.color = color;
            edits.push(Edit::AddAnnotation(NewAnnotation { page: ch.new.page, shape, style, contents, author: "Compare".into() }));
        }
        let n = edits.len();
        if n > 0 {
            self.apply(new, Edit::Batch { label: "Mark differences".into(), edits })?;
        }
        Ok(n)
    }
}

/// Export a PDF ▸ Word, PowerPoint, HTML or RTF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfficeFormat {
    Docx,
    Pptx,
    Html,
    /// CSS-free HTML that preserves text and inline images but drops colours and layout styling.
    HtmlSimple,
    Rtf,
    Markdown,
}

impl OfficeFormat {
    pub fn extension(self) -> &'static str {
        match self {
            OfficeFormat::Docx => "docx",
            OfficeFormat::Pptx => "pptx",
            OfficeFormat::Html => "html",
            OfficeFormat::HtmlSimple => "html",
            OfficeFormat::Rtf => "rtf",
            OfficeFormat::Markdown => "md",
        }
    }

    pub fn from_extension(ext: &str) -> Option<OfficeFormat> {
        match ext.to_ascii_lowercase().as_str() {
            "docx" => Some(OfficeFormat::Docx),
            "pptx" => Some(OfficeFormat::Pptx),
            "html" | "htm" => Some(OfficeFormat::Html),
            "rtf" => Some(OfficeFormat::Rtf),
            "md" | "markdown" => Some(OfficeFormat::Markdown),
            _ => None,
        }
    }
}

/// A Word, PowerPoint, HTML, RTF or Markdown export ([`crate::Document::export_office_checked`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfficeExport {
    /// The exported file.
    pub bytes: Vec<u8>,
    /// Pages (0-based) that draw forms nested deeper than [`MAX_FORM_DEPTH`] or more of them
    /// than [`MAX_FORM_VISITS`], or pictures past [`MAX_EXPORT_IMAGE_BYTES`] or past what one export
    /// may decode: export stops reading there to stay bounded on hostile files, so the text and images of those forms, or
    /// those pictures, are missing from `bytes`. RTF also lists the pages that lost a picture to
    /// its own limits (it repeats a picture's data at every placement) or one whose rotation it
    /// couldn't bake in; their other content is kept. A picture no format can encode (a JPX image,
    /// say) is left out of every format without being listed.
    pub truncated_pages: Vec<usize>,
}

/// An image object prepared for Office export: its file extension and encoded bytes, or why it is
/// left out (`Err(true)`: past [`MAX_EXPORT_IMAGE_BYTES`], or what the export may decode;
/// `Err(false)`: it can't be encoded).
type PreparedImage = Result<(&'static str, Arc<[u8]>), bool>;

/// Displayed points per user-space unit on `info`'s page (`/UserUnit`), 1 when the page has no
/// usable size.
pub(crate) fn display_unit(info: &pdfcraft_render::PageInfo) -> f64 {
    let crop_width = f64::from(info.crop[2] - info.crop[0]);
    let display_width = f64::from(if info.rotation.is_multiple_of(180) { info.width } else { info.height });
    if crop_width > 0.0 && crop_width.is_finite() && display_width.is_finite() { display_width / crop_width } else { 1.0 }
}

/// Bold and italic as a font's name says them (`Arial-BoldItalicMT`).
pub(crate) fn weight_and_slant(base_font: &str) -> (bool, bool) {
    let f = base_font.to_ascii_lowercase();
    (f.contains("bold") || f.contains("black") || f.contains("heavy"), f.contains("italic") || f.contains("oblique"))
}

/// What the synthesizer reads as one word: some text in a box (an OCR word's, or a row of a text
/// PDF's).
struct Piece {
    text: String,
    /// [x0, y0, x1, y1] in the page's user space.
    rect: [f64; 4],
    /// The box of what the text draws, which the reading measures: `rect` where nothing says.
    ink: [f64; 4],
    /// Whether the source had a space just before and just after `text`, which leaves them out.
    spaced: [bool; 2],
    /// Whether the text is set in a bold face; `false` where the source has no face to say (a
    /// recognised page).
    bold: bool,
    /// The first words of the text's first row, measured from its glyphs ([`pdfcraft_edit::RowWords`]).
    words: Option<pdfcraft_edit::RowWords>,
}

/// Whether the synthesizer can read `piece`: it has text, in a box that is a box.
fn usable(piece: &Piece) -> bool {
    let r = piece.rect;
    !piece.text.trim().is_empty() && r.iter().all(|v| v.is_finite()) && r[2] > r[0] && r[3] > r[1]
}

/// What the synthesizer made of one page's pieces: its paragraphs (each with its region's box and
/// the boxes of the lines it was made from), and which paragraph each piece's line belongs to.
struct Reading {
    page_height: f64,
    paragraphs: Vec<(pdfcraft_ocr::Paragraph, Rect, Vec<Rect>)>,
    /// Per piece: the index of its paragraph, and whether the piece is on that paragraph's first
    /// line. `None` for a piece the synthesizer left out.
    placed: Vec<Option<(usize, bool)>>,
}

/// One page's pieces read as the OCR reading does: each is a word, classified by `analyze_page`,
/// put into lines in the engine's own order, marked as a caption's columns where two stand side
/// by side, and synthesized into paragraphs. Geometry is read in display coordinates
/// (`visible_rect`), so cropped or rotated pages synthesize against the page as shown.
fn read_pieces(pieces: &[Piece], info: &pdfcraft_render::PageInfo, visible_rect: &dyn Fn([f64; 4]) -> [f64; 4], document_edges: &[f32]) -> Reading {
    // The engine's own reading order is kept, not re-derived: layout re-sorts words by their
    // boxes, which interleaves justified lines and caption columns. analyze_page is used for
    // CLASSIFICATION only (which region kind each word belongs to).
    let page_height = f64::from(info.height);
    let usable_at: Vec<usize> = pieces.iter().enumerate().filter(|(_, p)| usable(p)).map(|(i, _)| i).collect();
    let words: Vec<Word> = usable_at
        .iter()
        .filter_map(|i| pieces.get(*i))
        .map(|p| {
            // The page layout and the synthesizer read a page from its top left, y down; the
            // visible rect is y up (the export's own convention), so it is turned over here and
            // the paragraphs are turned back by the caller. Left as it came, every line stood above the
            // one before it and none was close to it, so each line was a paragraph.
            let r = visible_rect(p.ink);
            Word::new(p.text.clone(), [r[0] as f32, (page_height - r[3]) as f32, r[2] as f32, (page_height - r[1]) as f32], "text layer")
                .with_bold(p.bold)
                .with_measure(p.words.map(|words| {
                    let first = visible_rect(words.first);
                    let space = words.second.map(|second| (visible_rect(second)[0] - first[2]) as f32).filter(|space| *space > 0.0);
                    RowMeasure { first_word: (first[2] - first[0]) as f32, word_space: space }
                }))
        })
        .collect();
    let mut reading = Reading { page_height, paragraphs: Vec::new(), placed: vec![None; pieces.len()] };
    if words.is_empty() {
        return reading;
    }
    let classified = analyze_page(&words, (info.width, info.height), None);
    let mut kind = vec![RegionKind::Text; words.len()];
    let mut free: Vec<usize> = (0..words.len()).rev().collect();
    for region in &classified {
        for line in &region.lines {
            for word in &line.words {
                if let Some(at) = free.iter().position(|i| words.get(*i) == Some(word)) {
                    let i = free.remove(at);
                    if let Some(slot) = kind.get_mut(i) {
                        *slot = region.kind;
                    }
                }
            }
        }
    }
    // Lines are formed in the ORIGINAL block order (not when layout feels like re-ordering the page).
    // First the rows: a new one starts when the next word's baseline leaves the one before it (a
    // skewed scan's baseline drifts along a line, a word at a time).
    let centre = |r: [f32; 4]| (r[1] + r[3]) / 2.0;
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for (i, word) in words.iter().enumerate() {
        let on_row = rows.last().and_then(|row| row.last()).and_then(|before| words.get(*before)).is_some_and(|before| {
            let height = (word.rect[3] - word.rect[1]).max(1.0);
            (centre(word.rect) - centre(before.rect)).abs() <= 0.6 * height
        });
        match rows.last_mut() {
            Some(row) if on_row => row.push(i),
            _ => rows.push(vec![i]),
        }
    }
    let word_rect = |i: usize| words.get(i).map_or(Rect::new(0.0, 0.0, 0.0, 0.0), |w| Rect::new(w.rect[0], w.rect[1], w.rect[2], w.rect[3]));
    let extents: Vec<Rect> =
        rows.iter().map(|row| row.iter().map(|i| word_rect(*i)).reduce(Rect::union).unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0))).collect();
    // A row is cut into lines where its words stand a gutter apart: a gap wider than the layout
    // analysis's own row gap (`within_row_gap`) that no neighbouring row crosses, as the lines on
    // either side of a caption's columns do not. A blank filled in on one line of a sentence is as
    // wide, but the rows above and below run straight across it.
    let gutter = |row: usize, line: Rect, word: Rect| {
        if pdfcraft_ocr::within_row_gap(line, word) {
            return false;
        }
        let cut = if word.left >= line.right { (line.right + word.left) / 2.0 } else { (word.right + line.left) / 2.0 };
        let slack = 0.5 * line.height().min(word.height());
        let crossed = |neighbour: Option<&Rect>| neighbour.is_some_and(|n| n.left < cut - slack && n.right > cut + slack);
        !crossed(row.checked_sub(1).and_then(|before| extents.get(before))) && !crossed(extents.get(row.saturating_add(1)))
    };
    let mut lines: Vec<Line> = Vec::new();
    let mut kinds: Vec<RegionKind> = Vec::new();
    let mut line_of_word: Vec<usize> = vec![0; words.len()];
    for (r, row) in rows.iter().enumerate() {
        let mut extent: Option<Rect> = None;
        for &i in row {
            let (rect, Some(word)) = (word_rect(i), words.get(i)) else { continue };
            let apart = extent.is_some_and(|line| gutter(r, line, rect));
            match lines.last_mut().zip(extent) {
                Some((line, line_extent)) if !apart => {
                    line.words.push(word.clone());
                    extent = Some(line_extent.union(rect));
                }
                _ => {
                    lines.push(Line { words: vec![word.clone()] });
                    kinds.push(kind[i]);
                    extent = Some(rect);
                }
            }
            if let Some(slot) = line_of_word.get_mut(i) {
                *slot = lines.len().saturating_sub(1);
            }
        }
    }
    // A caption set in two columns is a table's two cells: the lines of both columns are marked
    // so the writer can make it one.
    for index in pdfcraft_ocr::caption_columns(&lines, &kinds, info.height) {
        if let Some(kind) = kinds.get_mut(index) {
            *kind = RegionKind::CaptionColumn;
        }
    }
    // Consecutive lines of one kind form a region, in that same original order.
    let line_rects: Vec<Rect> = lines.iter().map(line_rect).collect();
    let mut regions: Vec<Region> = Vec::new();
    for (line, kind) in lines.into_iter().zip(kinds) {
        let rect = line_rect(&line);
        match regions.last_mut() {
            Some(region) if region.kind == kind => {
                region.rect = region.rect.union(rect);
                region.lines.push(line);
            }
            _ => {
                let order = regions.len();
                regions.push(Region { kind, rect, lines: vec![line], order });
            }
        }
    }
    reading.paragraphs = synthesize_with_edges(&regions, document_edges);
    // A line's box is the one the synthesizer measured it by (the same words, the same min and
    // max), so it names the paragraph the line went into.
    let key = |r: &Rect| [r.left.to_bits(), r.top.to_bits(), r.right.to_bits(), r.bottom.to_bits()];
    let mut owner: HashMap<[u32; 4], usize> = HashMap::new();
    for (p, (_, _, members)) in reading.paragraphs.iter().enumerate() {
        for r in members {
            owner.entry(key(r)).or_insert(p);
        }
    }
    let line_owner: Vec<Option<usize>> = line_rects.iter().map(|r| owner.get(&key(r)).copied()).collect();
    let mut first_line = vec![usize::MAX; reading.paragraphs.len()];
    for (line, owner) in line_owner.iter().enumerate() {
        if let Some(p) = *owner
            && let Some(first) = first_line.get_mut(p)
        {
            *first = (*first).min(line);
        }
    }
    for (w, bi) in usable_at.iter().enumerate() {
        let Some(line) = line_of_word.get(w).copied() else { continue };
        let Some(p) = line_owner.get(line).copied().flatten() else { continue };
        if let Some(slot) = reading.placed.get_mut(*bi) {
            *slot = Some((p, first_line.get(p) == Some(&line)));
        }
    }
    reading
}

/// One OCR page's reading as exported paragraphs: the recognized words go through page layout
/// and synthesis ([`read_pieces`]), and the **synthesized paragraphs themselves** are the page's
/// blocks — the paragraph model, not the per-word text-layer boxes. Paragraph boxes come from
/// their regions where the two line up; a paragraph whose regions merged keeps the first
/// region's box rather than the page losing its synthesis.
fn synthesized_page(
    blocks: &[pdfcraft_edit::TextBlock],
    info: &pdfcraft_render::PageInfo,
    visible_rect: &dyn Fn([f64; 4]) -> [f64; 4],
    unit: f64,
) -> Vec<pdfcraft_export::Block> {
    let pieces: Vec<Piece> = blocks
        .iter()
        .map(|b| Piece { text: b.text.clone(), rect: b.rect, ink: b.rect, spaced: [false; 2], bold: false, words: first_words(b) })
        .collect();
    let reading = read_pieces(&pieces, info, visible_rect, &[]);
    let page_height = reading.page_height;
    let mut sizes: Vec<f64> = blocks.iter().zip(&pieces).filter(|(_, p)| usable(p)).map(|(b, _)| b.size * unit).collect();
    sizes.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let body = sizes.get(sizes.len() / 2).copied().unwrap_or(12.0).max(1.0);
    reading
        .paragraphs
        .iter()
        .enumerate()
        .map(|(order, (paragraph, rect, _))| pdfcraft_export::Block {
            text: paragraph.text.clone(),
            rect: [f64::from(rect.left), page_height - f64::from(rect.bottom), f64::from(rect.right), page_height - f64::from(rect.top)],
            size: body,
            bold: paragraph.bold,
            italic: false,
            font: String::new(),
            paragraph: None,
            color: [0.0, 0.0, 0.0],
            rotation: 0.0,
            space_around: [false, false],
            kind: paragraph.kind,
            order,
            metrics: pdfcraft_export::Metrics {
                indent_left: paragraph.indent_left,
                indent_first: paragraph.indent_first,
                centred: paragraph.centred,
                line_spacing: paragraph.line_spacing,
            },
        })
        .collect()
}

/// The box `r` (PDF user space) as the visible page shows it, in points, y up: raw coordinates
/// include CropBox offsets and precede /Rotate and /UserUnit.
fn visible_of(info: &pdfcraft_render::PageInfo, r: [f64; 4]) -> [f64; 4] {
    let a = info.user_to_view(r[0] as f32, r[1] as f32);
    let b = info.user_to_view(r[2] as f32, r[3] as f32);
    [a[0].min(b[0]) as f64, (info.height - a[1].max(b[1])) as f64, a[0].max(b[0]) as f64, (info.height - a[1].min(b[1])) as f64]
}

/// The right edges the document's pages share: each page's most shared row edge (three rows or
/// more), where two pages or more agree on it. A page's margin is that edge; a page whose body runs
/// past it, with a negative indent, still has the others' word for where it is. Text drawn visibly
/// only: a recognised layer's edges are its scan's, not this document's type.
fn document_edges(readings: &[pdfcraft_edit::ReadingBlocks], pages: &[pdfcraft_render::PageInfo]) -> Vec<f32> {
    let mut tolerance = 0.0;
    let mut per_page = Vec::new();
    for (reading, info) in readings.iter().zip(pages) {
        let rows: Vec<[f64; 4]> =
            reading.blocks.iter().filter(|b| !b.invisible && !b.text.trim().is_empty()).flat_map(ink_rows).map(|row| visible_of(info, row)).collect();
        let mut heights: Vec<f64> = rows.iter().map(|row| row[3] - row[1]).filter(|h| h.is_finite() && *h > 0.0).collect();
        heights.sort_by(f64::total_cmp);
        let half = heights.get(heights.len() / 2).map_or(0.0, |height| height / 2.0);
        if let Some(edge) = common_edge(rows.iter().map(|row| row[2]).filter(|x| x.is_finite()).collect(), half) {
            per_page.push(edge);
            tolerance = f64::max(tolerance, half);
        }
    }
    shared_by_pages(&per_page, tolerance)
}

/// The edge most of `rights` stand at within `tolerance`, when three or more do (the outermost of
/// those stands for them).
fn common_edge(mut rights: Vec<f64>, tolerance: f64) -> Option<f64> {
    rights.sort_by(|a, b| b.total_cmp(a));
    let mut best: Option<(usize, f64)> = None;
    for (at, &edge) in rights.iter().enumerate() {
        let shared = rights.iter().skip(at).take_while(|right| edge - **right <= tolerance).count();
        if shared >= 3 && best.is_none_or(|(most, _)| shared > most) {
            best = Some((shared, edge));
        }
    }
    best.map(|(_, edge)| edge)
}

/// The values of `edges` (one a page) that two of them or more agree on within `tolerance`.
fn shared_by_pages(edges: &[f64], tolerance: f64) -> Vec<f32> {
    let mut shared: Vec<f32> = Vec::new();
    for &edge in edges {
        let agreed = edges.iter().filter(|other| (**other - edge).abs() <= tolerance).count() >= 2;
        if agreed && !shared.iter().any(|kept| (f64::from(*kept) - edge).abs() <= tolerance) {
            shared.push(edge as f32);
        }
    }
    shared
}

/// Most rows of one visible-text page that are classified: the reading is quadratic in them, so a
/// page past it (a hostile file's glyph-per-row page) keeps its blocks as body text.
const MAX_CLASSIFIED_ROWS: usize = 4000;

/// How much larger than the page's text a line is set to be a heading by size (the synthesizer's
/// own test, `HEADING_SCALE`).
const HEADING_SCALE: f64 = 1.2;

/// The measured words of the first row of `b`.
fn first_words(b: &pdfcraft_edit::TextBlock) -> Option<pdfcraft_edit::RowWords> {
    b.row_words.first().copied().flatten()
}

/// The box of what each row of `b` draws (the row's own box where that is not known), or the
/// block's box where it does not know its rows'. Edges are measured to where the words end: a row's
/// box also spans trailing spaces and `TJ` adjustments, and a word to fit is measured without them.
fn ink_rows(b: &pdfcraft_edit::TextBlock) -> Vec<[f64; 4]> {
    if b.row_rects.is_empty() {
        return vec![b.rect];
    }
    b.row_rects.iter().enumerate().map(|(row, rect)| b.row_words.get(row).copied().flatten().map_or(*rect, |words| words.ink)).collect()
}

/// A text block's visual rows as (text, box): the block's own rows where it knows their boxes, and
/// the block as one row where it does not.
fn rows_of(b: &pdfcraft_edit::TextBlock) -> Vec<Piece> {
    let bold = b.bold || weight_and_slant(&b.base_font).0;
    let texts: Vec<&str> = b.editor_text.split('\n').collect();
    let inks = ink_rows(b);
    if b.row_rects.len() > 1 && texts.len() == b.row_rects.len() {
        texts
            .into_iter()
            .zip(b.row_rects.iter().zip(inks))
            .enumerate()
            .map(|(row, (text, (rect, ink)))| Piece {
                ink,
                words: b.row_words.get(row).copied().flatten(),
                text: text.trim().to_string(),
                rect: *rect,
                spaced: [text.starts_with(char::is_whitespace), text.ends_with(char::is_whitespace)],
                bold,
            })
            .collect()
    } else {
        let ink = inks.into_iter().reduce(|a, c| [a[0].min(c[0]), a[1].min(c[1]), a[2].max(c[2]), a[3].max(c[3])]).unwrap_or(b.rect);
        vec![Piece { text: b.text.clone(), rect: b.rect, ink, spaced: [false; 2], bold, words: first_words(b) }]
    }
}

/// A visible-text page's own blocks, kept as they are (their text, exact sizes, weights, colours
/// and spacing), each given what the synthesizer made of the paragraph it belongs to: its kind, its
/// place in the synthesizer's order and its measured geometry, the same structure an OCR page's
/// paragraphs carry.
///
/// A block is a run of one style, and may hold several rows, or several paragraphs, so the
/// synthesizer reads its rows ([`rows_of`]) and a block that holds rows of different paragraphs is
/// cut where one ends and the next begins; its pieces keep the block's style. A list item's or
/// point heading's kind goes to the piece that holds the paragraph's first line (its wrapped lines
/// are body text at its indent, not further items), and the first-line indent only there. A row
/// the synthesizer left out is body text with no geometry. `body` is the size a page's invisible
/// text takes (the median of its visible text).
fn native_blocks(
    text: Vec<pdfcraft_edit::TextBlock>,
    info: &pdfcraft_render::PageInfo,
    visible_rect: &dyn Fn([f64; 4]) -> [f64; 4],
    unit: f64,
    body: Option<f64>,
    document_edges: &[f32],
) -> Vec<pdfcraft_export::Block> {
    use pdfcraft_export::{Metrics, ParagraphKind};
    let rows: Vec<Vec<Piece>> = text.iter().map(rows_of).collect();
    let counts: Vec<usize> = rows.iter().map(Vec::len).collect();
    let pieces: Vec<Piece> = rows.into_iter().flatten().collect();
    let reading = (pieces.len() <= MAX_CLASSIFIED_ROWS).then(|| read_pieces(&pieces, info, visible_rect, document_edges));
    let placed = |at: usize| reading.as_ref().and_then(|r| r.placed.get(at).copied().flatten().map(|(p, first)| (p, first, r)));
    pdfcraft_ocr::trace_line(format_args!("native rows={} synthesized={}", pieces.len(), reading.is_some()));
    let mut out: Vec<Cut> = Vec::with_capacity(text.len());
    let mut at = 0usize;
    for (b, &count) in text.iter().zip(&counts) {
        let (bold, italic) = weight_and_slant(&b.base_font);
        // Cut the block's rows into groups, each of one paragraph's rows (a row that opens a
        // paragraph opens a group).
        let mut groups: Vec<(usize, usize)> = Vec::new();
        for row in 0..count {
            let here = placed(at + row);
            let prev = row.checked_sub(1).and_then(|r| placed(at + r));
            let opens = match (here, prev) {
                (Some((p, first, _)), Some((q, _, _))) => first || p != q,
                (None, None) => false,
                _ => true,
            };
            match groups.last_mut() {
                Some(group) if !opens => group.1 = row + 1,
                _ => groups.push((row, row + 1)),
            }
        }
        // A caption's lines are cells of a table, each a paragraph of the grouping's own: a title
        // that wraps in its cell is the one block the grouping made of it, cut only where the
        // synthesizer decided a row does not continue the one before it.
        if placed(at).is_some_and(|(p, _, r)| r.paragraphs.get(p).is_some_and(|(para, _, _)| para.kind == ParagraphKind::CaptionColumn)) {
            let ends = |row: usize| {
                placed(at + row).is_some_and(|(p, first, r)| first && r.paragraphs.get(p).is_some_and(|(para, _, _)| para.decided_break))
            };
            let mut cuts = vec![0];
            cuts.extend((1..count).filter(|row| ends(*row)));
            cuts.push(count);
            groups = cuts.windows(2).filter_map(|pair| Some((*pair.first()?, *pair.get(1)?))).collect();
        }
        trace_block(b, pieces.get(at..at + count).unwrap_or_default(), at, reading.as_ref(), visible_rect, &groups);
        let whole = groups.len() <= 1;
        for (from, to) in groups {
            let own = pieces.get(at + from..at + to).unwrap_or_default();
            let (text_of, rect, space_around) = if whole {
                // `text` is trimmed; the editor text keeps the source's own spaces.
                (b.text.clone(), b.rect, [b.editor_text.starts_with(char::is_whitespace), b.editor_text.ends_with(char::is_whitespace)])
            } else {
                let mut joined = String::new();
                for piece in own {
                    if !joined.is_empty() {
                        if joined.ends_with('-') {
                            joined.pop();
                        } else {
                            joined.push(' ');
                        }
                    }
                    joined.push_str(&piece.text);
                }
                let rect =
                    own.iter().map(|p| p.rect).reduce(|a, c| [a[0].min(c[0]), a[1].min(c[1]), a[2].max(c[2]), a[3].max(c[3])]).unwrap_or(b.rect);
                let space = [own.first().is_some_and(|p| p.spaced[0]), own.last().is_some_and(|p| p.spaced[1])];
                (joined, rect, space)
            };
            let size = body.filter(|_| b.invisible).unwrap_or(b.size * unit);
            let owner = placed(at + from);
            let (kind, order, metrics) = match owner {
                Some((order, first, r)) => match r.paragraphs.get(order) {
                    Some((paragraph, _, members)) => {
                        let item = matches!(paragraph.kind, ParagraphKind::Numbered(_) | ParagraphKind::PointHeading { .. });
                        // A heading found from capitals alone is the scan's evidence of emphasis,
                        // which a scan cannot show; a text page shows it: a line set in neither bold
                        // nor a larger size than the page's text is not a heading.
                        let unemphasised = matches!(paragraph.kind, ParagraphKind::SectionHeading { .. })
                            && !b.bold
                            && !bold
                            && !body.is_some_and(|body| size >= HEADING_SCALE * body);
                        // Where a paragraph's lines start is where its wrapped lines start; a
                        // paragraph of one line has none, so its offset is the first line's own
                        // (the margin is where a wrapped line would go back to). A centred
                        // paragraph is placed by its alignment, not by an indent.
                        let (indent_left, indent_first) = if paragraph.centred {
                            (0.0, 0.0)
                        } else if members.len() <= 1 {
                            (0.0, paragraph.indent_left + paragraph.indent_first)
                        } else {
                            (paragraph.indent_left, if first { paragraph.indent_first } else { 0.0 })
                        };
                        let metrics = Metrics { indent_left, indent_first, centred: paragraph.centred, line_spacing: paragraph.line_spacing };
                        let kind = if unemphasised {
                            ParagraphKind::Body
                        } else if first || !item {
                            paragraph.kind
                        } else {
                            ParagraphKind::Body
                        };
                        (kind, order, metrics)
                    }
                    None => (ParagraphKind::Body, 0, Metrics::default()),
                },
                None => (ParagraphKind::Body, 0, Metrics::default()),
            };
            let row = |piece: Option<&Piece>| piece.map_or_else(|| visible_rect(rect), |p| visible_rect(p.rect));
            out.push(Cut {
                block: pdfcraft_export::Block {
                    space_around,
                    text: text_of,
                    rect: visible_rect(rect),
                    size,
                    bold,
                    italic,
                    font: if b.invisible { String::new() } else { b.base_font.clone() },
                    // A block the grouping made a paragraph of by rule is its own, whatever
                    // the synthesizer made of the rows around it.
                    paragraph: owner.filter(|_| !b.standalone).map(|(paragraph, _, _)| paragraph),
                    color: b.color,
                    rotation: b.rotation - f64::from(info.rotation),
                    kind,
                    order,
                    metrics,
                },
                ends: [row(own.first()), row(own.last())],
            });
        }
        at += count;
    }
    link_runs(out)
}

/// TEMPORARY diagnostic: a block's rows, what the synthesizer made of each, and where it was cut.
/// Row boxes are given as the synthesizer reads them (top left, y down).
fn trace_block(
    b: &pdfcraft_edit::TextBlock,
    rows: &[Piece],
    at: usize,
    reading: Option<&Reading>,
    visible_rect: &dyn Fn([f64; 4]) -> [f64; 4],
    groups: &[(usize, usize)],
) {
    if !pdfcraft_ocr::trace_on() {
        return;
    }
    let outcome = if groups.len() > 1 { "CUT" } else { "JOINED" };
    pdfcraft_ocr::trace_line(format_args!("block rows={} standalone={} {outcome} groups={groups:?}", rows.len(), b.standalone));
    for (row, piece) in rows.iter().enumerate() {
        let r = visible_rect(piece.rect);
        let found = reading.and_then(|reading| {
            let (id, first) = reading.placed.get(at + row).copied().flatten()?;
            let (paragraph, _, members) = reading.paragraphs.get(id)?;
            let top = |y: f64| reading.page_height - y;
            Some((top(r[3]), top(r[1]), id, first, paragraph.kind, paragraph.decided_break, members.len()))
        });
        match found {
            Some((top, bottom, id, first, kind, after_line_end, lines)) => pdfcraft_ocr::trace_line(format_args!(
                "  row={row} box=({:.2},{top:.2},{:.2},{bottom:.2}) paragraph={id} first_line={first} kind={kind:?} \
                 decided_break={after_line_end} paragraph_lines={lines} text={:?}",
                r[0], r[2], piece.text
            )),
            None => pdfcraft_ocr::trace_line(format_args!("  row={row} user_rect={:?} paragraph=none text={:?}", piece.rect, piece.text)),
        }
    }
}

/// A block of a text page as `native_blocks` cut it, and the boxes of its first and last rows.
struct Cut {
    block: pdfcraft_export::Block,
    ends: [[f64; 4]; 2],
}

/// The blocks of one paragraph as the runs of it. The page's producer cuts text objects where it
/// likes (a list item's number is one, a style change is one, a line is two where a kerning mark
/// ends one) and each cut is a block; the writer makes one paragraph of the blocks that share a
/// paragraph ([`pdfcraft_export::Block::paragraph`]), in the order they were drawn. What the
/// reader's paragraph does not say is how two runs meet, since a block's box is all its rows: a
/// run that begins on a later line than the one before it is a wrapped word space (a hyphen at
/// the break joins the word), and on the same line a gap wider than a word space is one the text
/// left out. A typed marker stands for the numbering Word generates, so it is set in the style of
/// the text it leads.
fn link_runs(mut cuts: Vec<Cut>) -> Vec<pdfcraft_export::Block> {
    // Per paragraph: where its latest block is.
    let mut latest: HashMap<usize, usize> = HashMap::new();
    for at in 0..cuts.len() {
        let Some(paragraph) = cuts.get(at).and_then(|cut| cut.block.paragraph) else { continue };
        let Some(before) = latest.insert(paragraph, at) else { continue };
        let (earlier, later) = cuts.split_at_mut(at);
        let (Some(a), Some(b)) = (earlier.get_mut(before), later.first()) else { continue };
        if pdfcraft_export::on_one_line(a.ends[1], b.ends[0]) {
            if pdfcraft_ocr::is_item_marker(&a.block.text) {
                (a.block.size, a.block.bold, a.block.italic, a.block.color) = (b.block.size, b.block.bold, b.block.italic, b.block.color);
                a.block.font = b.block.font.clone();
            }
            if b.ends[0][0] - a.ends[1][2] > b.block.size * pdfcraft_export::WORD_GAP {
                a.block.space_around[1] = true;
            }
        } else if a.block.text.ends_with('-') {
            a.block.text.pop();
        } else {
            a.block.space_around[1] = true;
        }
    }
    cuts.into_iter().map(|cut| cut.block).collect()
}

fn line_rect(line: &Line) -> Rect {
    line.words.iter().map(|w| Rect::new(w.rect[0], w.rect[1], w.rect[2], w.rect[3])).reduce(Rect::union).unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0))
}

impl crate::Document {
    /// The pages as paragraphs and images (for Word, HTML and RTF export), including what
    /// form XObjects draw.
    pub fn export_pages(&self) -> Vec<pdfcraft_export::Page> {
        self.export_pages_checked(true, MAX_EXPORT_IMAGE_BYTES).0
    }

    /// [`Self::export_pages`], and the pages whose forms were left partly unread or whose
    /// pictures went past `image_budget` bytes ([`OfficeExport::truncated_pages`]). Without
    /// `images` no picture is prepared.
    pub(crate) fn export_pages_checked(&self, images: bool, image_budget: usize) -> (Vec<pdfcraft_export::Page>, Vec<usize>) {
        let Some(editor) = self.editor.as_ref() else { return (Vec::new(), Vec::new()) };
        self.export_pages_within(images, image_budget, &mut pdfcraft_cos::ImageBudget::new(&editor.cos))
    }

    /// [`Self::export_pages_checked`], its pictures decoded within `image_work`, which is shared
    /// by the whole export: a picture past it is left out like one past `image_budget`.
    pub(crate) fn export_pages_within(
        &self,
        images: bool,
        image_budget: usize,
        image_work: &mut pdfcraft_cos::ImageBudget,
    ) -> (Vec<pdfcraft_export::Page>, Vec<usize>) {
        let Some(cos) = self.editor.as_ref().map(|e| &e.cos) else { return (Vec::new(), Vec::new()) };
        let mut truncated = Vec::new();
        // Each image object is encoded once and shared by every place that draws it.
        let mut encoded: HashMap<ObjRef, PreparedImage> = HashMap::new();
        let mut image_bytes = image_budget;
        // Every page is read before any is synthesized: the right edges the pages share are a
        // measure each page's synthesis can use.
        let readings: Vec<pdfcraft_edit::ReadingBlocks> =
            (0..self.info.pages.len()).map(|i| pdfcraft_edit::reading_blocks_checked(cos, i).unwrap_or_default()).collect();
        let edges = document_edges(&readings, &self.info.pages);
        let pages = self
            .info
            .pages
            .iter()
            .zip(readings)
            .enumerate()
            .map(|(i, (info, reading))| {
                let visible_rect = |r: [f64; 4]| visible_of(info, r);
                let unit = display_unit(info);
                let forms_unread = reading.truncated;
                let text: Vec<pdfcraft_edit::TextBlock> = reading.blocks.into_iter().filter(|b| !b.text.trim().is_empty()).collect();
                let chars = |invisible: bool| text.iter().filter(|b| b.invisible == invisible).map(|b| b.text.chars().count()).sum::<usize>();
                let (invisible_chars, visible_chars) = (chars(true), chars(false));
                // A scan's OCR layer can sit beside a small visible stamp (a clerk's RECEIVED mark,
                // a bates number): the page is OCR when the invisible text carries most of its
                // characters, not only when it carries all of them. A wholly invisible page is
                // this rule's own special case.
                // A born-digital PDF that was later OCR'd keeps its exact native layer: only a
                // page with a page-covering scan (or no visible text at all) takes the OCR reading.
                let placed = if images { pdfcraft_edit::reading_images(cos, i).unwrap_or_default() } else { Vec::new() };
                let page_covering =
                    |r: [f64; 4]| r[0] <= 3.0 && r[1] <= 3.0 && r[2] >= f64::from(info.width) - 3.0 && r[3] >= f64::from(info.height) - 3.0;
                let scan_present = placed.iter().any(|im| page_covering(visible_rect(im.rect)));
                // The invisible layer carries the reading when it holds at least half of what the
                // visible layer holds (a slip sheet's stamp can outweigh its few OCR'd words).
                let ocr = !forms_unread && invisible_chars > 0 && (visible_chars == 0 || (scan_present && invisible_chars * 2 >= visible_chars));
                // On a page whose visible text carries the reading, an invisible block lying on one of
                // the page's pictures (not its page-sized scan) is that picture's own recognised text,
                // a letterhead's or a signature's words: exported, it would print them again over the
                // picture, and being drawn nowhere it must not decide how the page is laid out.
                let incidental = !forms_unread && invisible_chars * 2 < visible_chars;
                let reads_a_picture = |b: &pdfcraft_edit::TextBlock| {
                    let rect = visible_rect(b.rect).map(|v| v as f32);
                    placed
                        .iter()
                        .map(|im| visible_rect(im.rect))
                        .filter(|r| !page_covering(*r))
                        .any(|r| crate::ocr::covered(rect, &[r.map(|v| v as f32)]) >= crate::ocr::ALREADY_ON_PAGE)
                };
                // On an OCR page the paper is the recognised layer; its visible text is either the
                // scan's own words read again or a mark added after the scan (a clerk's filing stamp),
                // which is not part of the paper, so only the invisible blocks are exported.
                let text: Vec<pdfcraft_edit::TextBlock> =
                    text.into_iter().filter(|b| if ocr { b.invisible } else { !(incidental && b.invisible && reads_a_picture(b)) }).collect();
                pdfcraft_ocr::trace_page(i);
                pdfcraft_ocr::trace_line(format_args!("page ocr={ocr} blocks={} edges={edges:?}", text.len()));
                let blocks = if ocr {
                    synthesized_page(&text, info, &visible_rect, unit)
                } else {
                    // An invisible block's size is its recogniser's box height, not a type size
                    // (the OCR reading sets its paragraphs in the body size for the same reason): on a
                    // visible page it takes the page's body size, so a stray recognised mark cannot
                    // be taken for a watermark or a heading.
                    let mut visible: Vec<f64> =
                        text.iter().filter(|b| !b.invisible && b.size.is_finite() && b.size > 0.0).map(|b| b.size * unit).collect();
                    visible.sort_by(|a, b| a.total_cmp(b));
                    let body = visible.get(visible.len() / 2).copied();
                    // The page's own blocks keep their text and formatting; the synthesizer says
                    // what each one belongs to.
                    native_blocks(text, info, &visible_rect, unit, body, &edges)
                };
                let mut over_budget = false;
                let images = placed
                    .iter()
                    .filter_map(|im| {
                        let object = im.object?;
                        let prepared = encoded.entry(object).or_insert_with(|| {
                            let refused = image_work.refused();
                            let (ext, bytes) =
                                pdfcraft_create::image_file_within(cos, object, &mut *image_work).map_err(|_| image_work.refused() > refused)?;
                            image_bytes = image_bytes.checked_sub(bytes.len()).ok_or(true)?;
                            Ok((if ext == "jpg" { "jpg" } else { "png" }, Arc::from(bytes)))
                        });
                        over_budget |= matches!(prepared, Err(true));
                        let (ext, bytes) = prepared.clone().ok()?;
                        Some(pdfcraft_export::Image {
                            ext,
                            bytes,
                            rect: visible_rect(im.rect),
                            size: [im.matrix[0].hypot(im.matrix[1]) * unit, im.matrix[2].hypot(im.matrix[3]) * unit],
                            rotation: im.matrix[1].atan2(im.matrix[0]).to_degrees() - f64::from(info.rotation),
                        })
                    })
                    .collect();
                if forms_unread || over_budget {
                    truncated.push(i);
                }
                // The page colour (Edit a PDF ▸ Background, a producer's page fill) for formats that keep one.
                let background = pdfcraft_edit::page_background(cos, i).ok().flatten();
                // The ruled lines tell a drawn table from text that merely lines up (#5149).
                let rules = pdfcraft_edit::page_rules(cos, i).unwrap_or_default().into_iter().map(visible_rect).collect();
                pdfcraft_export::Page { width: info.width as f64, height: info.height as f64, blocks, images, ocr, background, rules }
            })
            .collect();
        (pages, truncated)
    }

    /// The document as a Word, PowerPoint, HTML or RTF file.
    pub fn export_office(&self, format: OfficeFormat) -> Vec<u8> {
        self.export_office_checked(format).bytes
    }

    /// [`Self::export_office`], and the pages whose text it had to leave out
    /// ([`OfficeExport::truncated_pages`]).
    pub fn export_office_checked(&self, format: OfficeFormat) -> OfficeExport {
        // Markdown leaves pictures out.
        let (pages, mut truncated_pages) = self.export_pages_checked(!matches!(format, OfficeFormat::Markdown), MAX_EXPORT_IMAGE_BYTES);
        let title = self.info.title.clone().unwrap_or_else(|| self.name.trim_end_matches(".pdf").to_string());
        // Word and HTML name the document's language (`/Lang`), so spelling is checked in it.
        let language = self.initial_view().language;
        let bytes = match format {
            OfficeFormat::Docx => pdfcraft_export::docx_with_language(&pages, &title, language.as_deref()),
            OfficeFormat::Pptx => pdfcraft_export::pptx(&pages, &title),
            OfficeFormat::Html => pdfcraft_export::html_with_language(&pages, &title, language.as_deref()).into_bytes(),
            OfficeFormat::HtmlSimple => pdfcraft_export::html_simple_with_language(&pages, &title, language.as_deref()).into_bytes(),
            OfficeFormat::Rtf => {
                let (rtf, omitted) = pdfcraft_export::rtf_with_title_checked(&pages, &title);
                truncated_pages.extend(omitted);
                truncated_pages.sort_unstable();
                truncated_pages.dedup();
                rtf.into_bytes()
            }
            OfficeFormat::Markdown => pdfcraft_export::markdown(&pages).into_bytes(),
        };
        OfficeExport { bytes, truncated_pages }
    }
}

#[cfg(test)]
mod tests {
    use super::{common_edge, shared_by_pages};

    /// A page's margin is the edge most of its rows share, though a few run past it; the document's
    /// edges are those two pages or more agree on.
    #[test]
    fn a_documents_margin_is_the_edge_its_pages_share() {
        assert_eq!(common_edge(vec![540.0, 539.0, 541.0, 558.0, 300.0], 6.0), Some(541.0));
        assert_eq!(common_edge(vec![540.0, 540.0], 6.0), None);
        assert_eq!(shared_by_pages(&[540.0, 558.0, 541.0], 6.0), vec![540.0]);
        assert!(shared_by_pages(&[540.0], 6.0).is_empty());
    }
}
