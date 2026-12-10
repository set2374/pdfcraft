//! Page layout analysis: a page's recognised words clustered into lines, the lines grouped into
//! typed regions, and the regions numbered in reading order.
//!
//! The input is what a recogniser reports — [`Word`]s with boxes in image pixels, top-left
//! origin — plus the page's size in those pixels. The output is a list of [`Region`]s: a
//! [`Rect`], the [`Line`]s inside it, a [`RegionKind`] and a reading-order index. A repeated
//! header or footer can only be told from a first-page heading by looking at the pages before,
//! so `previous` takes the preceding page's regions; it is `None` for a first page, where
//! position alone has to stand for repetition.
//!
//! Regions are typed from their text and position: an `Exhibit` label, a `Dated:`/`Sworn to`/
//! `By:` line, a running header or footer, a numbered or lettered list item, the party/caption
//! block at the top of a legal page, and plain body text for the rest. [`RegionKind::Table`],
//! [`RegionKind::Picture`] and [`RegionKind::Other`] are defined for the callers that add those
//! regions from page content (rules, images, unreadable graphics); this pass recognises words
//! and cannot see them.

use crate::{Line, Word};

/// What a region of a page holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RegionKind {
    /// Body text: the default, and everything no other rule claims.
    Text,
    /// A table (not inferred by this pass: see the module documentation).
    Table,
    /// A picture (not inferred by this pass: see the module documentation).
    Picture,
    /// A running header: a line in the top margin that the previous page repeats.
    Header,
    /// A running footer: a line in the bottom margin that the previous page repeats.
    Footer,
    /// One item of a numbered or lettered list.
    ListItem,
    /// The party/caption block at the top of a legal page.
    Caption,
    /// A line of a caption set in two columns, the parties at the left and the index number and
    /// title of the paper at the right ([`caption_columns`] says which lines).
    CaptionColumn,
    /// A signature block: a `Dated:`, `Sworn to` or `By:` line.
    Signature,
    /// An exhibit label or the region an exhibit label heads.
    Exhibit,
    /// Anything else (not inferred by this pass: see the module documentation).
    Other,
}

/// An axis-aligned box in the space of [`Word::rect`]: image pixels, top-left origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub fn new(left: f32, top: f32, right: f32, bottom: f32) -> Rect {
        Rect { left, top, right, bottom }
    }

    /// The box around `self` and `other`.
    pub fn union(self, other: Rect) -> Rect {
        Rect {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn width(self) -> f32 {
        self.right - self.left
    }

    pub fn height(self) -> f32 {
        self.bottom - self.top
    }
}

/// One typed region of a page: its box, the lines it holds in reading order, and where it comes
/// in the page's reading order (0 is first).
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub kind: RegionKind,
    pub rect: Rect,
    pub lines: Vec<Line>,
    pub order: usize,
}

/// Split `words` into typed regions in reading order, for a page `page_size` (width, height)
/// pixels, given the previous page's regions (`None` for a first page) so a header or footer
/// can be told from a heading.
pub fn analyze_page(words: &[Word], page_size: (f32, f32), previous: Option<&[Region]>) -> Vec<Region> {
    let mut blocks: Vec<(Vec<Line>, Rect)> = Vec::new();
    for line in cluster_lines(words) {
        let rect = line_rect(&line);
        // Newest block first: on a page in columns the line above may be the other one's, and
        // the block it continues is further back.
        let hit = blocks.iter().enumerate().rev().find_map(|(i, (_, block))| same_block(*block, rect).then_some(i));
        match hit {
            Some(i) => {
                if let Some((lines, block)) = blocks.get_mut(i) {
                    *block = block.union(rect);
                    lines.push(line);
                }
            }
            None => blocks.push((vec![line], rect)),
        }
    }
    // Reading order: down the page, and left to right between blocks that start on one row.
    blocks.sort_by(|a, b| a.1.top.total_cmp(&b.1.top).then(a.1.left.total_cmp(&b.1.left)));
    let height = page_height(page_size);
    blocks
        .into_iter()
        .flat_map(split_at_signature)
        .enumerate()
        .map(|(order, (lines, rect))| Region { kind: classify(&lines, rect, height, previous), rect, lines, order })
        .collect()
}

/// A block cut where its signature starts: a signature block begins at its `Dated:`, `Sworn to` or
/// `By:` line, and the lines above it in the same block (the paragraph a verification ends with)
/// are body text, not part of the signature. A block that starts with the marker is left whole.
fn split_at_signature(block: (Vec<Line>, Rect)) -> Vec<(Vec<Line>, Rect)> {
    let (mut head, rect) = block;
    let Some(at) = head.iter().position(|line| is_signature_line(&line.text())).filter(|at| *at > 0) else { return vec![(head, rect)] };
    let tail = head.split_off(at);
    let bounds = |lines: &[Line]| lines.iter().map(line_rect).reduce(Rect::union).unwrap_or(rect);
    let (head_rect, tail_rect) = (bounds(&head), bounds(&tail));
    vec![(head, head_rect), (tail, tail_rect)]
}

/// The lines of a caption set in two columns: the parties on the left and the index number and
/// the paper's title on the right, which court papers set as the two cells of a table.
///
/// `lines` are a page's lines in reading order, a two-column block's left column read to its end
/// and then its right one (see `reading_order`), and `kinds` what each was found to be. The right
/// column starts where a line stands higher than the one before it, in the top of the page, after
/// lines classified as caption. It runs on while the lines start at its left edge. The left column
/// is the lines before it that end before the gutter (the right column's left edge) and start no
/// higher than the right column does: a court's name above them runs across the gutter or stands
/// higher. Returns the indices of the left column and then the right one; none when the page has
/// no such pair of columns.
pub fn caption_columns(lines: &[Line], kinds: &[RegionKind], page_height: f32) -> Vec<usize> {
    let rects: Vec<Rect> = lines.iter().map(line_rect).collect();
    let Some(limit) = page_height_limit(page_height) else { return Vec::new() };
    // The right column starts at the first line that stands higher than the one before it AFTER a
    // caption line: a producer may draw lines of the page's margins first (a word processor writes
    // the page number before the body), and the step up from those to the top of the page is not a
    // column.
    let mut seen_caption = false;
    let jump = (1..rects.len()).find(|&i| {
        seen_caption |= kinds.get(i - 1) == Some(&RegionKind::Caption);
        seen_caption
            && match (rects.get(i), rects.get(i - 1)) {
                (Some(line), Some(before)) => line.top < before.top - 0.5 * line.height(),
                _ => false,
            }
    });
    let Some(start) = jump else { return Vec::new() };
    let (Some(first), Some(before)) = (rects.get(start), rects.get(start - 1)) else { return Vec::new() };
    let after_caption = kinds.iter().take(start).any(|kind| *kind == RegionKind::Caption);
    if !after_caption || first.top > limit || first.left <= before.left {
        return Vec::new();
    }
    let slack = 0.5 * first.height();
    let mut right = vec![start];
    for index in start + 1..rects.len() {
        let Some((line, previous)) = rects.get(index).zip(rects.get(index - 1)) else { break };
        if line.left < first.left - slack || line.top < previous.top - 0.5 * line.height() {
            break;
        }
        right.push(index);
    }
    // A title column holds text, not a mark: one line may be all it has (an index number), but a speck
    // at the page margin that stands higher than the line before it is not the caption's right half.
    if !right.iter().filter_map(|&i| rects.get(i)).any(|line| line.width() >= crate::reading_order::NARROW * line.height()) {
        return Vec::new();
    }
    let gutter = right.iter().filter_map(|&i| rects.get(i)).map(|line| line.left).fold(first.left, f32::min);
    let mut left = Vec::new();
    for index in (0..start).rev() {
        let Some(line) = rects.get(index) else { break };
        if line.right > gutter + slack || line.top < first.top - slack {
            break;
        }
        left.push(index);
    }
    left.reverse();
    if left.is_empty() { Vec::new() } else { left.into_iter().chain(right).collect() }
}

/// The lowest `top` a caption starts at: [`CAPTION_TOP`] of the page's height, `None` for a height
/// that cannot say.
fn page_height_limit(page_height: f32) -> Option<f32> {
    (page_height.is_finite() && page_height > 0.0).then_some(CAPTION_TOP * page_height)
}

/// The page's height when it is a usable measurement (`None` for a zero, negative or non-finite
/// height: no margin or caption band can be computed from it).
fn page_height(page_size: (f32, f32)) -> Option<f32> {
    (page_size.1.is_finite() && page_size.1 > 0.0).then_some(page_size.1)
}

/// The words clustered into lines in reading order (down the page, and left to right along a
/// row), each word sorted along its line. Words whose box is not a box are left out.
fn cluster_lines(words: &[Word]) -> Vec<Line> {
    let mut boxes: Vec<&Word> = words.iter().filter(|w| usable(w)).collect();
    boxes.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]).then(a.rect[0].total_cmp(&b.rect[0])));
    let mut lines: Vec<(Line, Rect)> = Vec::new();
    for word in boxes {
        let rect = word_rect(word);
        let hits: Vec<usize> = lines.iter().enumerate().filter(|(_, (_, line))| joins_row(*line, rect)).map(|(i, _)| i).collect();
        let Some((&first, others)) = hits.split_first() else {
            lines.push((Line { words: vec![word.clone()] }, rect));
            continue;
        };
        // Words come in by their tops, which jitter by a point or two along a row, so a row's words can
        // start two lines far apart; a word between them is one row's, and joins them.
        for &other in others.iter().rev() {
            let (gone, extent) = lines.remove(other);
            if let Some((line, joined)) = lines.get_mut(first) {
                *joined = joined.union(extent);
                line.words.extend(gone.words);
            }
        }
        if let Some((line, extent)) = lines.get_mut(first) {
            *extent = extent.union(rect);
            line.words.push(word.clone());
        }
    }
    for (line, _) in &mut lines {
        line.words.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
    }
    lines.sort_by(|a, b| a.1.top.total_cmp(&b.1.top).then(a.1.left.total_cmp(&b.1.left)));
    lines.into_iter().map(|(line, _)| line).collect()
}

/// An axis-aligned box with a positive, finite extent: what a word or line can be measured from.
fn usable(word: &Word) -> bool {
    let [l, t, r, b] = word.rect;
    [l, t, r, b].iter().all(|v| v.is_finite()) && r > l && b > t && !word.text.trim().is_empty()
}

fn word_rect(word: &Word) -> Rect {
    Rect::new(word.rect[0], word.rect[1], word.rect[2], word.rect[3])
}

/// The box around every word of `line`.
fn line_rect(line: &Line) -> Rect {
    line.words.iter().map(word_rect).reduce(Rect::union).unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0))
}

/// Whether `word` lies on the line `line` covers: their boxes overlap vertically by at least
/// half the shorter one's height, and the word is no more than [`WORD_GAP`] line heights away
/// across. A wider gap across (a gutter, a right-aligned column) makes it another line.
fn joins_row(line: Rect, word: Rect) -> bool {
    let height = line.height().min(word.height());
    if !(height.is_finite() && height > 0.0) {
        return false;
    }
    // Baselines must agree as well as boxes: two printed lines with tight leading overlap
    // vertically, and overlap alone interleaves their words into one garbled line.
    let centre = |r: Rect| (r.top + r.bottom) / 2.0;
    if (centre(line) - centre(word)).abs() > 0.5 * height {
        return false;
    }
    let overlap = line.bottom.min(word.bottom) - line.top.max(word.top);
    if overlap < 0.5 * height {
        return false;
    }
    within_row_gap(line, word)
}

/// Whether `word` is no more than [`WORD_GAP`] line heights from the line `line` covers across
/// (the shorter of the two heights): a wider gap is a gutter or a right-aligned column, which is
/// another line even where the baseline is the same.
pub fn within_row_gap(line: Rect, word: Rect) -> bool {
    let height = line.height().min(word.height());
    let gap = (word.left - line.right).max(line.left - word.right);
    height.is_finite() && gap <= WORD_GAP * height
}

/// Whether `next` continues the block `prev` covers: it starts below it by no more than
/// [`BLOCK_GAP`] line heights, or overlaps it by no more than [`LINE_OVERLAP`] of its own, and the
/// two share at least [`COLUMN_OVERLAP`] of the narrower one's width, so they are one column and not
/// two blocks side by side.
fn same_block(prev: Rect, next: Rect) -> bool {
    // The gap is measured in the height of the line joining, not the block it joins: a block
    // several lines tall would otherwise reach across the space that separates it from the next.
    let gap = next.top - prev.bottom;
    let height = next.height();
    if !(gap.is_finite() && height > 0.0) || gap < -LINE_OVERLAP * height || gap > BLOCK_GAP * height {
        return false;
    }
    let overlap = prev.right.min(next.right) - prev.left.max(next.left);
    overlap >= COLUMN_OVERLAP * prev.width().min(next.width())
}

/// What a region is: its text first (an exhibit label or a signature line says what it is
/// wherever it sits), then its position (a running header, a list item, a caption block).
fn classify(lines: &[Line], rect: Rect, page_height: Option<f32>, previous: Option<&[Region]>) -> RegionKind {
    let first = lines.first().map(Line::text).unwrap_or_default();
    let start = first.trim_start();
    if is_exhibit_label(start) {
        return RegionKind::Exhibit;
    }
    if lines.iter().any(|l| is_signature_line(&l.text())) {
        return RegionKind::Signature;
    }
    if let Some(kind) = running_kind(rect, page_height, lines, previous) {
        return kind;
    }
    if is_list_item(start) {
        return RegionKind::ListItem;
    }
    if is_caption(lines, rect, page_height) {
        return RegionKind::Caption;
    }
    RegionKind::Text
}

/// The header or footer kind of a region in a page's top or bottom margin, when the page before
/// repeats it. With no page before (`previous` is `None`) the position stands for the repetition
/// it cannot check.
fn running_kind(rect: Rect, page_height: Option<f32>, lines: &[Line], previous: Option<&[Region]>) -> Option<RegionKind> {
    let height = page_height?;
    let kind = if rect.bottom <= MARGIN * height {
        RegionKind::Header
    } else if rect.top >= (1.0 - MARGIN) * height {
        RegionKind::Footer
    } else {
        return None;
    };
    let repeats = match previous {
        None => true,
        Some(regions) => {
            let text = running_text(lines);
            regions.iter().any(|r| r.kind == kind && running_text(&r.lines) == text)
        }
    };
    repeats.then_some(kind)
}

/// A region's first line, lowercased, with every run of digits collapsed to `#`: a running
/// header or footer repeats from page to page except for the page number in it.
fn running_text(lines: &[Line]) -> String {
    let text = lines.first().map(Line::text).unwrap_or_default().to_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut spaced = false;
    for c in text.chars() {
        if c.is_whitespace() {
            spaced = true;
            continue;
        }
        if spaced && !out.is_empty() {
            out.push(' ');
        }
        spaced = false;
        if c.is_ascii_digit() {
            if !out.ends_with('#') {
                out.push('#');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether the line is an exhibit label — `Exhibit A`, `EXHIBIT 12`, `Exhibit C – Lease` — and not
/// a sentence that happens to start with the word. A label is the line: the word and its number or
/// letter, then nothing, or a dash or colon and a title. A line where more of a sentence follows the
/// letter (`Exhibit B. The ...`) is prose that wrapped there, however it begins.
pub(crate) fn is_exhibit_label(text: &str) -> bool {
    let Some(head) = text.get(..7) else { return false };
    if !head.eq_ignore_ascii_case("exhibit") {
        return false;
    }
    let rest = text.get(7..).unwrap_or_default().trim_start();
    let mut chars = rest.chars();
    let token = match chars.next() {
        Some(c) if c.is_ascii_digit() => rest.chars().take_while(|c| c.is_alphanumeric()).count(),
        Some(c) if c.is_ascii_uppercase() => {
            if chars.next().is_some_and(char::is_alphanumeric) {
                return false;
            }
            1
        }
        _ => return false,
    };
    let after = rest.get(token..).unwrap_or_default().trim_start();
    after.starts_with(['-', '\u{2013}', '\u{2014}', ':']) || !after.chars().any(char::is_alphanumeric)
}

/// Whether the line holds a signature marker: what a signature block, an affidavit or a
/// verification opens or closes with.
pub(crate) fn is_signature_line(text: &str) -> bool {
    text.contains("Dated:") || text.contains("Sworn to") || text.contains("By:")
}

/// Whether the line starts with a numbering marker — `1.`, `12)`, `(a)`, `A.` — and so opens a
/// list item.
pub(crate) fn is_list_item(text: &str) -> bool {
    let rest = text.strip_prefix('(').unwrap_or(text);
    let mut chars = rest.chars();
    let marker = match chars.next() {
        Some(c) if c.is_ascii_digit() => rest.chars().take_while(|c| c.is_ascii_digit()).count(),
        Some(c) if c.is_ascii_uppercase() => 1,
        _ => return false,
    };
    let Some(after) = rest.get(marker..).and_then(|t| t.strip_prefix('.').or_else(|| t.strip_prefix(')'))) else {
        return false;
    };
    after.is_empty() || after.starts_with(char::is_whitespace)
}

/// Whether a region is the party/caption block: lines within the top [`CAPTION_TOP`] of the page
/// that name a court, a party or the `against` between them.
fn is_caption(lines: &[Line], rect: Rect, page_height: Option<f32>) -> bool {
    let Some(height) = page_height else { return false };
    // The whole block sits in the band, not only its first line: lines that chain down the page (body
    // paragraphs a line apart are one block) are no caption for ending in a party word.
    lines.len() >= 2 && rect.bottom <= CAPTION_TOP * height && lines.iter().any(|l| is_caption_line(&l.text()))
}

/// Whether the line is one a caption block is made of.
fn is_caption_line(text: &str) -> bool {
    let plain: String = text.trim().trim_end_matches([',', '.']).trim().to_lowercase();
    if plain.is_empty() {
        return false;
    }
    if COURT_NAMES.iter().any(|court| plain.contains(court)) {
        return true;
    }
    if PARTY_ROLES.iter().any(|role| plain.ends_with(role)) {
        return true;
    }
    matches!(plain.as_str(), "- against -" | "against" | "v." | "v" | "vs.")
}

/// Fraction of the page height at the top and at the bottom that a running header or footer
/// occupies: the margins a page sets them in.
const MARGIN: f32 = 0.06;

/// A line starting at most this many line heights below the block above it continues that block;
/// a bigger gap starts a new one.
const BLOCK_GAP: f32 = 0.75;

/// Two words sit on one line when the gap between them is at most this many line heights across;
/// a wider gap (a gutter, a right-aligned column) starts another line.
const WORD_GAP: f32 = 4.0;

/// A line's box is the font's ascent and descent (about 1.15 of its size), which is taller than the
/// leading of a single-spaced page: neighbouring lines of one block overlap by up to this share of the
/// lower line's height. A line that starts further up than that is not below the one before it.
const LINE_OVERLAP: f32 = 0.35;

/// Lines of one block share at least this much of the narrower one's width; blocks side by side
/// (columns, a name against its role) do not, and stay apart.
pub(crate) const COLUMN_OVERLAP: f32 = 0.25;

/// The top fraction of the page a party/caption block sits in.
const CAPTION_TOP: f32 = 0.40;

/// The courts a caption block names, lowercased.
const COURT_NAMES: [&str; 5] = ["supreme court", "superior court", "civil court", "district court", "surrogate's court"];

/// The parties a caption block names, lowercased.
const PARTY_ROLES: [&str; 10] =
    ["plaintiff", "plaintiffs", "defendant", "defendants", "petitioner", "petitioners", "respondent", "respondents", "appellant", "appellee"];

#[cfg(test)]
mod tests {
    use super::*;

    /// A page built for the tests: the words a recogniser would report, and the page's size in
    /// the same pixels.
    struct FixturePage {
        words: Vec<Word>,
        size: (f32, f32),
    }

    /// `text` as one line of words starting at (`left`, `top`), `height` pixels tall, each word
    /// about as wide as its letters (roughly 0.55 em) with a third of an em between words.
    fn words_at(text: &str, left: f32, top: f32, height: f32) -> Vec<Word> {
        let mut out = Vec::new();
        let mut x = left;
        for word in text.split_whitespace() {
            let width = word.chars().count() as f32 * height * 0.55;
            out.push(Word::new(word, [x, top, x + width, top + height], "ocrs"));
            x += width + height * 0.3;
        }
        out
    }

    /// A page shaped like a first page of a New York filing: a court stamp at the top, the party
    /// block, a numbered paragraph and a signature block, each where a filing puts it. No client
    /// document: every word is written here.
    fn synthetic_legal_page() -> FixturePage {
        let mut words = Vec::new();
        words.extend(words_at("RECEIVED NYSCEF: 07/22/2026", 100.0, 16.0, 12.0));
        words.extend(words_at("SUPREME COURT OF THE STATE OF NEW YORK", 100.0, 72.0, 12.0));
        words.extend(words_at("COUNTY OF NEW YORK", 100.0, 90.0, 12.0));
        words.extend(words_at("JOHN DOE,", 100.0, 108.0, 12.0));
        words.extend(words_at("Plaintiff,", 144.0, 126.0, 12.0));
        words.extend(words_at("- against -", 100.0, 144.0, 12.0));
        words.extend(words_at("JANE ROE,", 100.0, 162.0, 12.0));
        words.extend(words_at("Defendant.", 144.0, 180.0, 12.0));
        words.extend(words_at("1. First point", 100.0, 240.0, 12.0));
        words.extend(words_at("Dated: July 22, 2026", 100.0, 300.0, 12.0));
        FixturePage { words, size: (612.0, 792.0) }
    }

    fn kinds(regions: &[Region]) -> Vec<RegionKind> {
        regions.iter().map(|r| r.kind).collect()
    }

    #[test]
    fn page_is_split_into_typed_regions() {
        let page = synthetic_legal_page();
        let regions = analyze_page(&page.words, page.size, None);
        assert!(regions.iter().any(|r| r.kind == RegionKind::Header));
        assert!(regions.iter().any(|r| r.kind == RegionKind::Caption));
        assert!(regions.iter().any(|r| r.kind == RegionKind::ListItem));
        assert!(regions.iter().any(|r| r.kind == RegionKind::Signature));
    }

    /// A heading at the top of a first page and a running header sit in the same place; only the
    /// pages after tell them apart.
    #[test]
    fn a_top_line_is_a_header_only_when_the_previous_page_repeats_it() {
        let page = synthetic_legal_page();
        let first = analyze_page(&page.words, page.size, None);
        let again = analyze_page(&page.words, page.size, Some(&first));
        assert!(again.iter().any(|r| r.kind == RegionKind::Header), "the stamp repeats: {:?}", kinds(&again));

        let mut other = FixturePage { words: words_at("FILED: NEW YORK COUNTY CLERK", 100.0, 16.0, 12.0), size: page.size };
        other.words.extend(words_at("Some body text.", 100.0, 300.0, 12.0));
        let different = analyze_page(&other.words, other.size, None);
        let regions = analyze_page(&page.words, page.size, Some(&different));
        assert!(!regions.iter().any(|r| r.kind == RegionKind::Header), "nothing above matches: {:?}", kinds(&regions));
    }

    /// Every word the recogniser reported lands in exactly one region, and the regions are
    /// numbered top to bottom.
    #[test]
    fn regions_cover_every_word_in_reading_order() {
        let page = synthetic_legal_page();
        let regions = analyze_page(&page.words, page.size, None);
        let placed: usize = regions.iter().flat_map(|r| &r.lines).map(|l| l.words.len()).sum();
        assert_eq!(placed, page.words.iter().filter(|w| w.text.split_whitespace().count() > 0).count());
        let tops: Vec<f32> = regions.iter().map(|r| r.rect.top).collect();
        assert!(tops.windows(2).all(|w| w[0] <= w[1]), "reading order runs down the page: {tops:?}");
        assert_eq!(regions.iter().map(|r| r.order).collect::<Vec<_>>(), (0..regions.len()).collect::<Vec<_>>());
    }

    /// Two blocks side by side are two regions, not one wide line.
    #[test]
    fn side_by_side_blocks_are_separate_regions() {
        let mut page = FixturePage { words: Vec::new(), size: (612.0, 792.0) };
        page.words.extend(words_at("LEFT COLUMN FIRST", 60.0, 200.0, 12.0));
        page.words.extend(words_at("LEFT COLUMN SECOND", 60.0, 216.0, 12.0));
        page.words.extend(words_at("RIGHT COLUMN FIRST", 400.0, 200.0, 12.0));
        page.words.extend(words_at("RIGHT COLUMN SECOND", 400.0, 216.0, 12.0));
        let regions = analyze_page(&page.words, page.size, None);
        assert_eq!(regions.len(), 2, "{:?}", kinds(&regions));
        let lefts: Vec<f32> = regions.iter().map(|r| r.rect.left).collect();
        assert_eq!(lefts, vec![60.0, 400.0]);
    }

    /// An exhibit label and a footer are recognised where the page puts them.
    #[test]
    fn an_exhibit_label_and_a_footer_are_typed() {
        let mut page = FixturePage { words: Vec::new(), size: (612.0, 792.0) };
        page.words.extend(words_at("Exhibit A", 100.0, 300.0, 12.0));
        page.words.extend(words_at("Page 4 of 12", 100.0, 770.0, 10.0));
        let first = analyze_page(&page.words, page.size, None);
        assert_eq!(kinds(&first), vec![RegionKind::Exhibit, RegionKind::Footer]);
    }

    /// An exhibit label is the whole line: a cover or tab says the word and its number or letter,
    /// alone or before a dash or colon and a title. A sentence that wrapped so its line opens with
    /// the word, whatever follows the letter, is prose.
    #[test]
    fn an_exhibit_label_is_the_line_and_a_sentence_opening_with_the_word_is_not() {
        for label in [
            "EXHIBIT A",
            "Exhibit 3",
            "Exhibit 12",
            "Exhibit C \u{2013} Lease",
            "Exhibit D - Schedule",
            "EXHIBIT E: Notice",
            "Exhibit 7A",
            "Exhibit A.",
        ] {
            assert!(is_exhibit_label(label), "{label}");
        }
        for prose in [
            "Exhibit B. The party pleads it",
            "Exhibit 4 shows the amount",
            "Exhibit A, which is annexed",
            "Exhibit",
            "Exhibits A and B",
            "Exhibit Ab",
        ] {
            assert!(!is_exhibit_label(prose), "{prose}");
        }
    }

    /// A plain heading at the top of the page is body text: a caption block names a court or a
    /// party.
    #[test]
    fn prose_at_the_top_is_not_a_caption() {
        let mut page = FixturePage { words: Vec::new(), size: (612.0, 792.0) };
        page.words.extend(words_at("MEMORANDUM OF LAW", 100.0, 80.0, 12.0));
        page.words.extend(words_at("IN SUPPORT OF THE MOTION", 100.0, 96.0, 12.0));
        assert_eq!(kinds(&analyze_page(&page.words, page.size, None)), vec![RegionKind::Text]);
    }

    /// A text layer's line box is the font's ascent and descent, taller than the leading of a
    /// single-spaced page, so the lines of a court's caption overlap by a few points. They are one
    /// block whatever the overlap, up to a third of a line: a court name over a county is a caption,
    /// not two headings.
    #[test]
    fn tightly_leaded_caption_lines_are_one_block() {
        for pitch in [16.0, 14.0, 12.0, 11.0] {
            let mut page = FixturePage { words: Vec::new(), size: (612.0, 792.0) };
            page.words.extend(words_at("SUPREME COURT OF THE STATE OF NEW YORK", 72.0, 72.0, 16.0));
            page.words.extend(words_at("COUNTY OF NEW YORK", 72.0, 72.0 + pitch, 16.0));
            let regions = analyze_page(&page.words, page.size, None);
            assert_eq!(kinds(&regions), vec![RegionKind::Caption], "lines {pitch} apart, boxes 16 tall");
            assert_eq!(regions.first().map(|r| r.lines.len()), Some(2), "lines {pitch} apart, boxes 16 tall");
        }
    }

    /// Lines that overlap by more than that are not stacked lines of one block (they are a row's
    /// words or a garbled box), so they stay apart.
    #[test]
    fn lines_overlapping_by_nearly_half_a_line_are_not_one_block() {
        let mut page = FixturePage { words: Vec::new(), size: (612.0, 792.0) };
        page.words.extend(words_at("SUPREME COURT OF THE STATE OF NEW YORK", 72.0, 72.0, 16.0));
        page.words.extend(words_at("COUNTY OF NEW YORK", 72.0, 72.0 + 9.6, 16.0));
        let regions = analyze_page(&page.words, page.size, None);
        assert_eq!(regions.iter().map(|r| r.lines.len()).collect::<Vec<_>>(), vec![1, 1]);
    }

    /// A signature block starts at its marker. The paragraph above it, in the same block of lines a
    /// line apart, is body text: a verification's last paragraph is not a signature.
    #[test]
    fn the_lines_above_a_signature_marker_are_not_the_signature() {
        let mut words = Vec::new();
        for n in 0..4 {
            words.extend(words_at("some words of the body of a paragraph here", 100.0, 300.0 + 14.0 * n as f32, 12.0));
        }
        words.extend(words_at("Dated: July 22, 2026", 100.0, 300.0 + 14.0 * 4.0, 12.0));
        words.extend(words_at("By: A. Lawyer", 100.0, 300.0 + 14.0 * 5.0, 12.0));
        let regions = analyze_page(&words, (612.0, 792.0), None);
        assert_eq!(kinds(&regions), vec![RegionKind::Text, RegionKind::Signature], "{regions:?}");
        assert_eq!(regions.iter().map(|r| r.lines.len()).collect::<Vec<_>>(), vec![4, 2]);
    }

    /// A row's words come in by their tops, which jitter along it: the first two can stand further
    /// apart than a gutter, and the words between them then belong to both. The row is one line.
    #[test]
    fn a_row_whose_first_words_start_far_apart_is_one_line() {
        let word = |left: f32, top: f32, right: f32| Word::new("w", [left, top, right, top + 12.0], "ocrs");
        let words =
            vec![word(0.0, 100.0, 40.0), word(230.0, 100.0, 270.0), word(45.0, 100.1, 100.0), word(105.0, 100.2, 160.0), word(165.0, 100.3, 225.0)];
        let regions = analyze_page(&words, (612.0, 792.0), None);
        let rows: Vec<usize> = regions.iter().flat_map(|r| &r.lines).map(|line| line.words.len()).collect();
        assert_eq!(rows, vec![5], "{regions:?}");
    }

    /// A caption block sits in the top of the page; body lines that chain from there down the page
    /// (a line apart, one block) are not a caption because one of them ends in a party word.
    #[test]
    fn a_block_that_runs_down_the_page_is_not_a_caption_for_a_party_word() {
        let page = |lines: usize| {
            let mut words = Vec::new();
            for n in 0..lines {
                let text = if n + 1 == lines { "the claim that was brought by the Plaintiff" } else { "some words of the body of a paragraph here" };
                words.extend(words_at(text, 72.0, 72.0 + 16.0 * n as f32, 12.0));
            }
            words
        };
        assert_eq!(kinds(&analyze_page(&page(6), (612.0, 792.0), None)), vec![RegionKind::Caption], "six lines, in the band");
        assert_eq!(kinds(&analyze_page(&page(24), (612.0, 792.0), None)), vec![RegionKind::Text], "twenty-four lines run down the page");
    }

    /// A recogniser can report boxes that are not boxes; they are left out rather than allowed
    /// to poison the page's regions.
    #[test]
    fn unusable_word_boxes_are_ignored() {
        let mut page = FixturePage { words: Vec::new(), size: (612.0, 792.0) };
        page.words.extend(words_at("REAL TEXT ON THE PAGE", 100.0, 300.0, 12.0));
        page.words.push(Word::new("nan", [f32::NAN, 10.0, 40.0, 20.0], "ocrs"));
        page.words.push(Word::new("backwards", [200.0, 20.0, 100.0, 10.0], "ocrs"));
        page.words.push(Word::new("empty", [100.0, 400.0, 100.0, 400.0], "ocrs"));
        let regions = analyze_page(&page.words, page.size, None);
        let placed: Vec<String> = regions.iter().flat_map(|r| &r.lines).map(|l| l.text()).collect();
        assert_eq!(placed, vec!["REAL TEXT ON THE PAGE".to_string()]);
    }

    #[test]
    fn an_empty_page_has_no_regions() {
        assert!(analyze_page(&[], (612.0, 792.0), None).is_empty());
        assert!(analyze_page(&[], (0.0, 0.0), None).is_empty());
    }

    /// The lines of a page, one per `(text, left, top)`.
    fn lines_of(rows: &[(&str, f32, f32)]) -> Vec<Line> {
        rows.iter().map(|&(text, left, top)| Line { words: words_at(text, left, top, 12.0) }).collect()
    }

    /// A caption's rows in reading order: the court across the page, the parties down the left,
    /// the index number and title down the right, the body.
    fn caption_rows(gutter: f32, shift: f32) -> Vec<(&'static str, f32, f32)> {
        vec![
            ("SUPREME COURT OF THE STATE OF NEW YORK", 72.0, 72.0 + shift),
            ("COUNTY OF NEW YORK", 72.0, 86.0 + shift),
            ("JOHN DOE,", 72.0, 113.0 + shift),
            ("Plaintiff,", 140.0, 128.0 + shift),
            ("- against -", 100.0, 156.0 + shift),
            ("JANE ROE,", 72.0, 170.0 + shift),
            ("Index No. 123456", gutter, 113.0 + shift),
            ("MOTION TO DISMISS", gutter, 153.0 + shift),
            ("Body text follows the caption here and runs across the page", 100.0, 314.0 + shift),
        ]
    }

    fn caption_kinds() -> Vec<RegionKind> {
        let mut kinds = vec![RegionKind::Caption; 6];
        kinds.extend([RegionKind::Text; 3]);
        kinds
    }

    /// A caption in two columns, wherever its gutter is: the parties and the title are the lines of
    /// its two cells, and the court above them, the county and the body are not.
    #[test]
    fn a_caption_in_two_columns_is_found_wherever_the_gutter_is() {
        for gutter in [250.0, 300.0, 338.0, 380.0] {
            let lines = lines_of(&caption_rows(gutter, 0.0));
            assert_eq!(caption_columns(&lines, &caption_kinds(), 792.0), vec![2, 3, 4, 5, 6, 7], "gutter {gutter}");
        }
    }

    /// A producer that draws a margin line first (a page number) and the body after it does not
    /// hide the caption: the step up from the margin to the top of the page is not a column, wherever
    /// the margin line stands or however many there are.
    #[test]
    fn a_margin_line_drawn_before_the_caption_does_not_hide_its_columns() {
        for margin in [vec![("12", 300.0, 740.0)], vec![("12", 300.0, 740.0), ("Page footer text", 200.0, 752.0)]] {
            let lead = margin.len();
            let mut rows = margin;
            rows.extend(caption_rows(338.0, 0.0));
            let mut kinds = vec![RegionKind::Text; lead];
            kinds.extend(caption_kinds());
            let expected: Vec<usize> = [2, 3, 4, 5, 6, 7].iter().map(|i| i + lead).collect();
            assert_eq!(caption_columns(&lines_of(&rows), &kinds, 792.0), expected, "{lead} margin lines first");
        }
    }

    /// A mark that stands higher than the line before it (a speck at the margin, a stray letter) is
    /// not a title column, so the lines above it do not become a caption's left half. A title column
    /// of one line of text (an index number) is one.
    #[test]
    fn a_mark_is_not_the_right_half_of_a_caption_but_one_title_line_is() {
        let rows = |title: &'static str, left: f32| {
            vec![
                ("SUPREME COURT OF THE STATE OF NEW YORK", 72.0, 72.0),
                ("JOHN DOE,", 72.0, 113.0),
                ("Plaintiff,", 140.0, 128.0),
                (title, left, 113.0),
                ("Body text of the page that follows the caption and runs across it", 72.0, 300.0),
            ]
        };
        let kinds = [vec![RegionKind::Caption; 3], vec![RegionKind::Text; 2]].concat();
        assert!(caption_columns(&lines_of(&rows("x", 330.0)), &kinds, 792.0).is_empty(), "one mark");
        assert_eq!(caption_columns(&lines_of(&rows("Index No. 123456", 330.0)), &kinds, 792.0), vec![1, 2, 3], "one line of text");
    }

    /// Without two columns there is no table: a caption in one column, a page with no caption, a
    /// caption lower than the top of the page, and a page of no known height.
    #[test]
    fn a_caption_not_in_two_columns_is_not_a_table() {
        let column: Vec<(&str, f32, f32)> = caption_rows(338.0, 0.0).into_iter().filter(|row| row.1 < 300.0).collect();
        assert!(caption_columns(&lines_of(&column), &caption_kinds(), 792.0).is_empty(), "one column");
        let lines = lines_of(&caption_rows(338.0, 0.0));
        assert!(caption_columns(&lines, &vec![RegionKind::Text; 9], 792.0).is_empty(), "no caption lines");
        assert!(caption_columns(&lines_of(&caption_rows(338.0, 400.0)), &caption_kinds(), 792.0).is_empty(), "too low on the page");
        assert!(caption_columns(&lines, &caption_kinds(), 0.0).is_empty(), "no page height");
        assert!(caption_columns(&[], &[], 792.0).is_empty());
    }
}
